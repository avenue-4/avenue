//! Occupant manager: a 192x192 grid of per-cell lists, indexed `[x][z]`; each entry is the
//! occupant pointer with a flag set when it fits in one cell.
//! A cell is `Option<VecDeque<OccEntry>>` (`None` = no list); the entry keeps the `Rc` and the flag
//! apart. Lists keep order: `push_front` on insert/move, `push_back` on read.
//! The grid holds `Rc` clones instead of manual counts, so dropping the manager drops the cells.
//! Release below a count of 2 runs Shutdown; the `Rc` owns the memory, so nothing is freed here.
//! State sits in a `RefCell` behind `framework::threading::CriticalSection`, borrowed only around
//! grid work, never across a call that could re-enter.
//! Grid indexes are not bounds-checked; out-of-range access panics.
//! The type filter is an `OccupantTypeFilter` stand-in, as the real one is not yet ported to
//! `av_lib`; it has the same `IsOccupantIncluded`, matching the occupant's type.
//! The message target interface is answered as well; its `DoMessage` is the same handler as the
//! manager's own.

#![allow(clippy::too_many_arguments)]

use ::av_lib::load_save_help::{LoadError, read_bounded_count, read_i32_checked};
use av_iface::msg::{self, MessageId};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use av_iface::*;
use framework::threading::CriticalSection;

/// The ID of the message target interface that the manager answers.
pub const IID_IGZ_MESSAGE_TARGET2_OM: u32 = 0x452294aa;
/// Message type posted when an occupant is inserted.
pub const MSG_OCCUPANT_INSERTED: u32 = <msg::OccupantInserted as MessageId>::ID;
/// Message type posted when occupants are removed.
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
/// Message type posted when an occupant is moved.
pub const MSG_OCCUPANT_MOVED: u32 = <msg::OccupantMoved as MessageId>::ID;
/// The occupant flag "in the occupant manager" (IsFlagSet/SetFlag/ClearFlag(1)).
const FLAG_IN_MANAGER: u32 = 1;
/// Number of world cells per side of a city up to 256 cells wide.
pub const WORLD_CELLS: usize = 192;

/// Number of world cells per side of a giant city (wider than 256 cells): 64 cells of margin before the city (the
/// world starts 4096 m before it), 128 cells for its 8192 m, and 64 after, so every cell index still fits in a byte.
pub const GIANT_WORLD_CELLS: usize = 256;

/// Holds a critical section until dropped, so a panic inside the guarded code can never leave it locked.
struct CsGuard<'a>(&'a CriticalSection);

impl<'a> CsGuard<'a> {
    fn new(cs: &'a CriticalSection) -> Self {
        cs.lock();
        Self(cs)
    }
}

impl Drop for CsGuard<'_> {
    fn drop(&mut self) {
        self.0.unlock();
    }
}

fn same(a: &Rc<dyn OccupantInterface>, b: &Rc<dyn OccupantInterface>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

fn key_of(o: &Rc<dyn OccupantInterface>) -> usize {
    Rc::as_ptr(o).cast::<()>() as usize
}

/// `f2i(v + 12582912.0f) - 1262485504`: the bits of the float minus the bits of 1.5*2^23 (the
/// rounding trick the original compiles to `movd`).
fn magic_round(v: f32) -> i32 {
    ((v + 12582912.0f32).to_bits().cast_signed()).wrapping_sub(1262485504)
}

use framework::cast::*;
use framework::x86::cvttss2si as cvtt;

/// One list entry: the occupant and bit 0 of the original's tagged pointer (fits in one cell).
#[derive(Clone)]
pub struct OccEntry {
    pub occ: Rc<dyn OccupantInterface>,
    pub single: bool,
}

/// A cell list (`std::list<unsigned long>*`; `None` is the null pointer).
pub type CellList = Option<VecDeque<OccEntry>>;

// ---------------------------------------------------------------------------------------------
// InternalOccupantHashSet

/// Occupant key set: up to 16 keys live in a vector; beyond that, a chained hash table takes over, with nodes drawn from a pool that `clear` resets.
/// Here the pool is `nodes` + `used`, and a bucket head is the node index + 1 (0 = null).
#[derive(Default)]
pub struct InternalOccupantHashSet {
    /// Element count in vector mode, bucket count in hash mode.
    pub count: u32,
    /// Inserts since the last rehash (hash mode only).
    pub inserted: u32,
    /// The keys (vector mode) or the bucket heads (hash mode).
    table: Vec<usize>,
    /// The spare vector, swapped with `table` by the rehashes.
    scratch: Vec<usize>,
    /// A deque of (next node + 1, key) pairs.
    nodes: Vec<(usize, usize)>,
    /// Nodes handed out since the last clear.
    used: usize,
}

impl InternalOccupantHashSet {
    /// Creates an empty set; the node pool starts with nothing handed out.
    pub fn new() -> Self {
        Self::default()
    }

    /// Empties the set: the first two counters go to 0 together, the vector is cleared and the pool
    /// reset; the spare vector is kept.
    pub fn clear(&mut self) {
        self.count = 0;
        self.inserted = 0;
        self.table.clear();
        self.used = 0;
    }

    fn alloc_node(&mut self, next: usize, key: usize) -> usize {
        if self.used < self.nodes.len() {
            self.nodes[self.used] = (next, key);
        } else {
            self.nodes.push((next, key));
        }
        self.used += 1;
        self.used
    }

    /// Rehashes the vector into a hash table: swaps in a spare table, resizes the buckets to 17 and
    /// zeroes them, then chains every key of the old vector into bucket `key % count`. The counter
    /// `inserted` is not touched.
    pub fn rehash_vector_to_hash_table(&mut self) -> bool {
        std::mem::swap(&mut self.table, &mut self.scratch);
        self.table.resize(17, 0);
        self.table.iter_mut().for_each(|b| *b = 0);
        for i in 0..self.scratch.len() {
            let key = self.scratch[i];
            let b = key % self.count as usize;
            let head = self.table[b];
            let n = self.alloc_node(head, key);
            self.table[b] = n;
        }
        true
    }

    /// Rehashes the hash table: count becomes count*2+1; swaps in the spare table, resizes and
    /// zeroes the buckets, relinks every node of the old buckets into the new ones, and resets
    /// `inserted` to 0.
    pub fn rehash_hash_table(&mut self) -> bool {
        let n = (self.count << 1).wrapping_add(1);
        self.count = n;
        std::mem::swap(&mut self.table, &mut self.scratch);
        self.table.resize(n as usize, 0);
        self.table.iter_mut().for_each(|b| *b = 0);
        for i in 0..self.scratch.len() {
            let mut node = self.scratch[i];
            while node != 0 {
                let (next, key) = self.nodes[node - 1];
                let b = key % self.count as usize;
                self.nodes[node - 1].0 = self.table[b];
                self.table[b] = node;
                node = next;
            }
        }
        self.inserted = 0;
        true
    }

    /// Inserts by key. While count is 16 or less: linear search of the vector, `push_back`, increment count, and the vector becomes the table at 17. Beyond that: search bucket `key % count`, add a new node at the head, increment inserted, and call `rehash_hash_table` when inserted > count. Returns false if the key is already there.
    pub fn insert_key(&mut self, key: usize) -> bool {
        if self.count <= 16 {
            if self.table.contains(&key) {
                return false;
            }
            self.table.push(key);
            self.count += 1;
            if self.count >= 17 {
                self.rehash_vector_to_hash_table();
            }
            return true;
        }
        let b = key % self.count as usize;
        let mut node = self.table[b];
        while node != 0 {
            let (next, k) = self.nodes[node - 1];
            if k == key {
                return false;
            }
            node = next;
        }
        let head = self.table[b];
        let n = self.alloc_node(head, key);
        self.table[b] = n;
        self.inserted = self.inserted.wrapping_add(1);
        if self.inserted > self.count {
            self.rehash_hash_table();
        }
        true
    }

    /// Inserts the occupant, keyed by its pointer.
    pub fn insert(&mut self, occ: &Rc<dyn OccupantInterface>) -> bool {
        self.insert_key(key_of(occ))
    }
}

impl Drop for InternalOccupantHashSet {
    /// Frees the pool and both key vectors; the fields drop with the set.
    fn drop(&mut self) {}
}

// ---------------------------------------------------------------------------------------------
// The type filter.

/// Stand-in for the occupant type filter that Init builds (not ported in av_lib yet): only
/// the type and the refcount; see the module doc.
pub struct OccupantTypeFilter {
    /// The type the filter admits; an atomic so the filter is `Send + Sync` and needs no interior-mutability cell.
    pub occupant_type: AtomicU32,
}

impl OccupantTypeFilter {
    fn new() -> Rc<Self> {
        Rc::new(Self { occupant_type: AtomicU32::new(0) })
    }
}

impl Object for OccupantTypeFilter {
    // The interface lookup answers the occupant filter and object interfaces. Unlike the earlier
    // port, this type does not answer the serializable interface, since the class has no such face.
    // The typed query does not add a reference (the `Rc` is the reference).
    framework::interfaces! { OccupantTypeFilter {
        dyn OccupantFilterInterface,
        dyn Object,
    } }
}

impl OccupantFilterInterface for OccupantTypeFilter {
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("null cISC4Occupant* (the original crashes)");
        self.is_occupant_type_included(occ.get_type())
    }
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        self.occupant_type.load(Ordering::Relaxed) == occupant_type
    }
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

// ---------------------------------------------------------------------------------------------
// OccupantManager

/// The plain-data record at the head of a saved manager: the city size and both cell counts.
/// It holds no interior mutability, so it is `Send + Sync`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OccupantGridHeader {
    /// The city size, set by `set_city_size`.
    pub city_size: [f32; 2],
    /// Occupant manager cell count (size / 64).
    pub om_cell_count: [i32; 2],
    /// Standard city cell count (size / 16).
    pub std_cell_count: [i32; 2],
}

impl OccupantGridHeader {
    /// Writes the two size floats and the four counts, in stream order.
    pub fn write(&self, os: &dyn OStream) {
        os.set_float32(self.city_size[0]);
        os.set_float32(self.city_size[1]);
        os.set_sint32(self.om_cell_count[0]);
        os.set_sint32(self.om_cell_count[1]);
        os.set_sint32(self.std_cell_count[0]);
        os.set_sint32(self.std_cell_count[1]);
    }

    /// Reads what [`OccupantGridHeader::write`] wrote; a stream that cannot supply a field is a [`LoadError`].
    pub fn read_checked(is: &dyn IStream) -> Result<Self, LoadError> {
        let mut size = [0f32; 2];
        for v in &mut size {
            if !is.get_float32(v) {
                return Err(LoadError::StreamError);
            }
        }
        let om_x = read_i32_checked(is)?;
        let om_z = read_i32_checked(is)?;
        let std_x = read_i32_checked(is)?;
        let std_z = read_i32_checked(is)?;
        Ok(Self { city_size: size, om_cell_count: [om_x, om_z], std_cell_count: [std_x, std_z] })
    }
}

/// The mutable members of the occupant manager.
#[derive(Default)]
pub struct OccupantManagerState {
    /// Whether the manager has been initialized.
    pub initialized: bool,
    /// Set by Read.
    pub was_read: bool,
    /// The city size and cell counts, the plain-data record that heads the saved manager.
    pub header: OccupantGridHeader,
    /// The grid, indexed `[x][z]`.
    pub grid: Vec<Vec<CellList>>,
    pub hash_set: InternalOccupantHashSet,
}

impl OccupantManagerState {
    /// The world cells per side: [`WORLD_CELLS`], or [`GIANT_WORLD_CELLS`] once the city is wider than 256 cells
    /// (4096 m). A manager not yet given a size has the original's grid.
    pub fn world_cells(&self) -> i32 {
        if self.header.city_size[0] > 4096.0 || self.header.city_size[1] > 4096.0 {
            GIANT_WORLD_CELLS.trunc::<i32>()
        } else {
            WORLD_CELLS.trunc::<i32>()
        }
    }

    /// Returns the cell's list, creating an empty one if it is absent and `create` is set. Coordinates are used as given, without clamping.
    pub fn get_occupant_list_no_clip(&mut self, x: i32, z: i32, create: bool) -> Option<&mut VecDeque<OccEntry>> {
        let cell = self.grid.get_mut(usize::try_from(x).ok()?)?.get_mut(usize::try_from(z).ok()?)?;
        if cell.is_none() && create {
            *cell = Some(VecDeque::new());
        }
        cell.as_mut()
    }

    /// Same as the unclamped lookup, with x and z clamped to [0, 191].
    pub fn get_occupant_list(&mut self, x: i32, z: i32, create: bool) -> Option<&mut VecDeque<OccEntry>> {
        let last = self.world_cells() - 1;
        let x = x.clamp(0, last);
        let z = z.clamp(0, last);
        self.get_occupant_list_no_clip(x, z, create)
    }

    /// Shared removal for the single, batch and move paths: the first entry of `occ` leaves the list, and an emptied list is freed (set to None). With `null_ok` false, a missing list panics, as the move path does on a null list.
    fn remove_from_cell(&mut self, x: usize, z: usize, occ: &Rc<dyn OccupantInterface>, null_ok: bool) {
        let Some(cell) = self.grid.get_mut(x).and_then(|c| c.get_mut(z)) else { return };
        let Some(list) = cell.as_mut() else {
            assert!(null_ok, "null cell list (the original dereferences it)");
            return;
        };
        if let Some(i) = list.iter().position(|e| same(&e.occ, occ)) {
            list.remove(i);
            if list.is_empty() {
                *cell = None;
            }
        }
    }

    /// The entries of a cell, in list order (empty for a missing list). Cells outside the grid read as empty, since callers may pass unclamped coordinates derived from world positions. Cells inside the grid read the same.
    /// Crash guard B0398 (always on): the original reads past its grid there and crashes, as the pipe-burst disaster does when it passes a clicked world position as a cell.
    pub fn cell_entries(&self, x: usize, z: usize) -> Vec<OccEntry> {
        let mut out = Vec::new();
        self.extend_with_cell_entries(x, z, &mut out);
        out
    }

    /// [`Self::cell_entries`] appended to a buffer the caller keeps.
    fn extend_with_cell_entries(&self, x: usize, z: usize, out: &mut Vec<OccEntry>) {
        if let Some(l) = self.grid.get(x).and_then(|col| col.get(z)).and_then(Option::as_ref) {
            out.extend(l.iter().cloned());
        }
    }
}

/// A copy of one cell's list in a buffer borrowed from the manager's pool, so a query allocates
/// nothing once the pool is warm. The copy is what a query iterates: its callbacks may edit the
/// cell. Each live snapshot owns its buffer, so nested queries never share one; dropping it
/// releases the occupants and returns the buffer.
struct CellSnapshot<'a> {
    pool: &'a RefCell<Vec<Vec<OccEntry>>>,
    entries: Vec<OccEntry>,
}

impl std::ops::Deref for CellSnapshot<'_> {
    type Target = [OccEntry];

    fn deref(&self) -> &[OccEntry] {
        &self.entries
    }
}

impl Drop for CellSnapshot<'_> {
    fn drop(&mut self) {
        // Released before the pool is borrowed: dropping an occupant may run queries.
        self.entries.clear();
        self.pool.borrow_mut().push(std::mem::take(&mut self.entries));
    }
}

/// OccupantManager (sizeof 0x148 by the extent of the accesses).
pub struct OccupantManager {
    /// A counted class: its last Release runs Shutdown (`framework::refcount::COUNTED_CLASSES`).
    pub ref_count: framework::refcount::RefCount,
    pub cs: CriticalSection,
    pub type_filter: RefCell<Option<Rc<OccupantTypeFilter>>>,
    pub st: RefCell<OccupantManagerState>,
    /// Spare buffers of the cell queries ([`CellSnapshot`]).
    scratch: RefCell<Vec<Vec<OccEntry>>>,
}

/// Maps world x/z coordinates to world cell coordinates. Shared by all callers.
fn position_to_world_cell(x: f32, z: f32) -> (i32, i32) {
    let cx = magic_round((x + 4096.0f32) * 0.015625f32 + -0.499f32);
    let cz = magic_round((z + 4096.0f32) * 0.015625f32 + -0.499f32);
    (cx, cz)
}

/// The cell box for an occupant, from its bounding box: a span over 1 shrinks by 0.1 at each side, then `position_to_world_cell` of both corners, each truncated to a byte.
fn occupant_cell_box(occ: &dyn OccupantInterface) -> [u8; 4] {
    let (mut mn, mut mx) = ([0f32; 3], [0f32; 3]);
    occ.get_bounding_box(&mut mn, &mut mx);
    if mx[0] - mn[0] > 1.0f32 {
        mn[0] += 0.1f32;
        mx[0] += -0.1f32;
    }
    if mx[2] - mn[2] > 1.0f32 {
        mn[2] += 0.1f32;
        mx[2] += -0.1f32;
    }
    let (a, b) = position_to_world_cell(mn[0], mn[2]);
    let (c, d) = position_to_world_cell(mx[0], mx[2]);
    [a.trunc::<u8>(), b.trunc::<u8>(), c.trunc::<u8>(), d.trunc::<u8>()]
}

/// Bit 0 of the entries: the box is one cell (`!(b[2] > b[0]) && b[3] <= b[1]`).
fn single_cell(b: [u8; 4]) -> bool {
    if b[2] > b[0] { false } else { b[3] <= b[1] }
}

/// The class ID this manager reports.
pub const CLSID_OCCUPANT_MANAGER: u32 = 0x98f964d;

/// The world cell clamp of the range queries on a grid `cells` wide: below 0 is 0, then `cells` and over is the last.
fn clamp_cell(v: i32, cells: i32) -> i32 {
    let v = if v < 0 { 0 } else { v };
    if v >= cells { cells - 1 } else { v }
}

/// The standard cell clamp of the range queries: below 0 is 0, then `n` and over is `n - 1`.
fn clamp_count(v: i32, n: i32) -> i32 {
    let v = if v < 0 { 0 } else { v };
    if v >= n { n.wrapping_sub(1) } else { v }
}

/// Box test for the bounding-box queries: the occupant's bounding box against [min, max], checking `!(omin >= max) && !(min >= omax)` on x, y, z in that order. A NaN counts as overlapping.
fn bbox_overlaps(occ: &dyn OccupantInterface, min: &[f32; 3], max: &[f32; 3]) -> bool {
    let (mut mn, mut mx) = ([0f32; 3], [0f32; 3]);
    occ.get_bounding_box(&mut mn, &mut mx);
    !(mn[0] >= max[0])
        && !(min[0] >= mx[0])
        && !(mn[1] >= max[1])
        && !(min[1] >= mx[1])
        && !(mn[2] >= max[2])
        && !(min[2] >= mx[2])
}

/// Collect step of the iterate functions: in list order, an entry not tagged single first goes through `seen` (multi-cell scans only; already seen means skip), then `pick` (filter and box). A pick is cloned into the local list.
fn collect_entries(
    entries: &[OccEntry],
    mut seen: Option<&mut InternalOccupantHashSet>,
    pick: impl Fn(&OccEntry) -> bool,
) -> Vec<Rc<dyn OccupantInterface>> {
    let mut got = Vec::new();
    for e in entries {
        if let Some(h) = seen.as_deref_mut()
            && !e.single
            && !h.insert(&e.occ)
        {
            continue;
        }
        if pick(e) {
            got.push(e.occ.clone());
        }
    }
    got
}

/// The callback step of the Iterate* functions: the callback on each collected occupant until it
/// returns false, a Release on every one, then the list cleared. False once the callback said so.
#[allow(
    clippy::needless_pass_by_value,
    reason = "the list is consumed so its occupants are released when the step ends"
)]
fn run_callbacks(
    got: Vec<Rc<dyn OccupantInterface>>,
    cb: fn(&Rc<dyn OccupantInterface>, *mut c_void) -> bool,
    callback_data: *mut c_void,
) -> bool {
    let mut go = true;
    for o in &got {
        if go && !cb(o, callback_data) {
            go = false;
        }
    }
    go
}

/// Calls the occupant's `init` and returns true.
pub fn init_occupant(occ: &Rc<dyn OccupantInterface>, _data: *mut c_void) -> bool {
    occ.init();
    true
}

impl OccupantManager {
    /// The index of the last world cell on a side: 191, or 255 for a giant city.
    fn last_cell(&self) -> i32 {
        self.st.borrow().world_cells() - 1
    }

    /// The range-query clamp of a world cell coordinate to the grid of this city.
    fn clamp_cell(&self, v: i32) -> i32 {
        clamp_cell(v, self.last_cell() + 1)
    }

    /// Builds the manager with `initialized` and `ref_count` zeroed, the city size, cell counts and
    /// grid zeroed, the lock set up, and an empty hash set.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            ref_count: framework::refcount::RefCount::new(0),
            cs: CriticalSection::new(),
            type_filter: RefCell::new(None),
            st: RefCell::new(OccupantManagerState::default()),
            scratch: RefCell::new(Vec::new()),
        })
    }

    /// The entries of cell `(x, z)` as of now, see [`CellSnapshot`].
    fn cell_snapshot(&self, x: usize, z: usize) -> CellSnapshot<'_> {
        let mut entries = self.scratch.borrow_mut().pop().unwrap_or_default();
        self.st.borrow().extend_with_cell_entries(x, z, &mut entries);
        CellSnapshot { pool: &self.scratch, entries }
    }

    fn filter_rc(&self) -> Rc<OccupantTypeFilter> {
        self.type_filter.borrow().clone().expect("type filter (+0x48) before Init (the original crashes)")
    }

    /// Sets the filter's type and returns it as a filter.
    fn type_filter_for(&self, ty: u32) -> Rc<dyn OccupantFilterInterface> {
        let f = self.filter_rc();
        f.occupant_type.store(ty, Ordering::Relaxed);
        f
    }

    /// Finds an occupant's cell: when the occupant has a property holder, its manager box gives x and z; without a box, the bounding box min (x shrunk by 0.1 when its span is over 1) goes through `position_to_world_cell`. Returns the cell `get_occupant_list` reads with `create` false, with x and z clamped to [0, 191].
    pub fn get_occupant_list_of(&self, occ: &dyn OccupantInterface, x: &mut i32, z: &mut i32) -> (i32, i32) {
        if occ.as_property_holder().is_some() {
            let mut b = [0u8; 4];
            if occ.get_occupant_manager_b_box(&mut b) {
                *x = i32::from(b[0]);
                *z = i32::from(b[1]);
            } else {
                let (mut mn, mut mx) = ([0f32; 3], [0f32; 3]);
                occ.get_bounding_box(&mut mn, &mut mx);
                let mut min_x = mn[0];
                if mx[0] - min_x > 1.0f32 {
                    min_x += 0.1f32;
                }
                let (a, c) = position_to_world_cell(min_x, mn[2]);
                *x = a;
                *z = c;
            }
        }
        let last = self.last_cell();
        ((*x).clamp(0, last), (*z).clamp(0, last))
    }

    /// Builds the box for a range of standard city cells: cells are clamped to [0, count-1] (the
    /// standard cell counts in `std_cell_count`). A missing first corner means (0, 0) and a missing
    /// second means the counts. The positions of c0 and of c1 + 1 come from
    /// `standard_city_cell_to_position`, then min = (x + 0.1, -`FLT_MAX`, z + 0.1) and max = (x - 0.1,
    /// `FLT_MAX`, z - 0.1).
    fn std_cells_box(&self, first_cell: Option<&[i32; 2]>, second_cell: Option<&[i32; 2]>) -> ([f32; 3], [f32; 3]) {
        let cnt = self.st.borrow().header.std_cell_count;
        let (x0, z0) = match first_cell {
            None => (0, 0),
            Some(p) => (clamp_count(p[0], cnt[0]), clamp_count(p[1], cnt[1])),
        };
        let (x1, z1) = match second_cell {
            None => (cnt[0], cnt[1]),
            Some(p) => (clamp_count(p[0], cnt[0]), clamp_count(p[1], cnt[1])),
        };
        let (mut min, mut max) = ([0f32; 3], [0f32; 3]);
        let (mut a, mut b) = (0f32, 0f32);
        OccupantManagerInterface::standard_city_cell_to_position(self, x0, z0, &mut a, &mut b);
        min[0] = a;
        min[2] = b;
        OccupantManagerInterface::standard_city_cell_to_position(
            self,
            x1.wrapping_add(1),
            z1.wrapping_add(1),
            &mut a,
            &mut b,
        );
        max[0] = a;
        max[2] = b;
        min[0] += 0.1f32;
        min[2] += 0.1f32;
        max[0] += -0.1f32;
        max[2] += -0.1f32;
        min[1] = -f32::MAX;
        max[1] = f32::MAX;
        (min, max)
    }

    /// The removal loop over a manager box, shared by `RemoveOccupant` and `RemoveOccupants`.
    fn remove_in_box(&self, occ: &Rc<dyn OccupantInterface>, b: [u8; 4]) {
        let mut st = self.st.borrow_mut();
        let last = st.world_cells().wrap::<usize>().saturating_sub(1);
        for x in usize::from(b[0])..=usize::from(b[2]).min(last) {
            if b[1] > b[3] {
                break;
            }
            for z in usize::from(b[1])..=usize::from(b[3]).min(last) {
                st.remove_from_cell(x, z, occ, true);
            }
        }
    }
}

impl OccupantManager {
    /// The body of the stream read: the first bad version, corrupt count or stream failure is the error.
    pub fn read_checked(&self, istream: &dyn IStream) -> Result<(), LoadError> {
        self.st.borrow_mut().was_read = true;
        let mut ver = 0u16;
        istream.get_uint16(&mut ver);
        if ver != 1 {
            return Err(LoadError::UnsupportedVersion { expected: 1, got: u32::from(ver) });
        }
        let header = OccupantGridHeader::read_checked(istream)?;
        self.st.borrow_mut().header = header;
        let rows = read_bounded_count(istream, ::av_lib::load_save_help::MAX_VECTOR_COUNT)?;
        self.st.borrow_mut().grid.resize_with(rows as usize, Vec::new);
        let s = istream;
        for i in 0..rows as usize {
            let n = read_bounded_count(istream, ::av_lib::load_save_help::MAX_VECTOR_COUNT)?;
            self.st.borrow_mut().grid[i].resize_with(n as usize, || None);
            for j in 0..n as usize {
                let cnt = read_bounded_count(istream, ::av_lib::load_save_help::MAX_VECTOR_COUNT)?;
                if cnt == 0 {
                    continue;
                }
                self.st.borrow_mut().grid[i][j] = Some(VecDeque::new());
                for _ in 0..cnt {
                    let Ok(out) = ::av_lib::load_save::read_serializable::<dyn OccupantInterface>(s, false) else {
                        continue;
                    };
                    let occ = out.expect("read occupant");
                    let mut b = [0u8; 4];
                    let single =
                        if occ.get_occupant_manager_b_box(&mut b) && b[2] <= b[0] { b[3] <= b[1] } else { false };
                    {
                        let mut st = self.st.borrow_mut();
                        st.grid[i][j].as_mut().expect("new list").push_back(OccEntry { occ: occ.clone(), single });
                        // The original Releases a multi-cell occupant already seen (its extra reference
                        // is the entry's `Rc` clone here: nothing to drop), so only the set insert runs.
                        if !single {
                            st.hash_set.insert(&occ);
                        }
                    }
                }
            }
        }
        self.st.borrow_mut().hash_set.clear();
        if istream.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

impl Drop for OccupantManager {
    /// Drop: the hash set, the grid cells and the lock drop with their fields.
    fn drop(&mut self) {}
}

impl Object for OccupantManager {
    // Answers these interface IDs: `0xe4fda3d4`, `1` and `0xc6bb8334`, and `0x452294aa`, each adding a
    // reference and returning true. The typed query does not add a reference, since the `Rc` already
    // is one.
    // Reference counting has no separate lock here: only one thread takes it, and never across a
    // call. Release with a count of 2 or more decrements; otherwise it shuts down and returns 0.
    framework::interfaces! { OccupantManager [ref_count => OccupantManagerInterface::shutdown] {
        dyn OccupantManagerInterface,
        dyn Serializable,
        dyn framework::message2::MessageTarget2Interface,
        dyn Object,
    } }
}

impl framework::message2::MessageTarget2Interface for OccupantManager {
    /// Message handler for the message target face. Returns true, the same as the manager's own
    /// `OccupantManagerInterface` handler.
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        msg.get_type();
        true
    }
    // as_unknown: the default (no self handle to hand out the Object's `Rc` from `&self`)
}

impl Serializable for OccupantManager {
    fn write(&self, ostream: &dyn OStream) -> bool {
        OccupantManagerInterface::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        OccupantManagerInterface::read(self, istream)
    }
    framework::gzclsid! {
        /// Returns the class ID `0x98f964d`.
        return CLSID_OCCUPANT_MANAGER
    }
}

impl OccupantManagerInterface for OccupantManager {
    /// Initializes the manager once, under the lock: sets the initialized flag; if the type filter is absent, builds it (type 0) and keeps a reference. If a grid already exists (from Read), every occupant gets `init_occupant` through an unfiltered iteration; otherwise the grid is resized to 192x192 empty lists. Returns true.
    fn init(&self) -> bool {
        self.cs.lock();
        let first = {
            let mut st = self.st.borrow_mut();
            let first = !st.initialized;
            if first {
                st.initialized = true;
            }
            first
        };
        if first {
            if self.type_filter.borrow().is_none() {
                let f = OccupantTypeFilter::new();
                *self.type_filter.borrow_mut() = Some(f);
            }
            let has_grid = !self.st.borrow().grid.is_empty();
            if has_grid {
                let data = std::ptr::from_ref::<Self>(self) as *mut c_void;
                self.iterate_occupants_filter(init_occupant, data, None, None, None);
            } else {
                let mut st = self.st.borrow_mut();
                let cells = st.world_cells().wrap::<usize>();
                st.grid.resize_with(cells, Vec::new);
                for row in &mut st.grid {
                    row.resize_with(cells, || None);
                }
            }
        }
        self.cs.unlock();
        true
    }

    /// Shuts down under the lock, when initialized: removes all occupants with no filter, drops the type filter, and clears the initialized flag. Returns true.
    fn shutdown(&self) -> bool {
        self.cs.lock();
        if self.st.borrow().initialized {
            self.remove_occupants_filter(None, true, 0);
            drop(self.type_filter.borrow_mut().take());
            self.st.borrow_mut().initialized = false;
        }
        self.cs.unlock();
        true
    }

    /// Sets the city size, only before Init: stores it in `city_size` and derives the cell counts in
    /// `om_cell_count` and `std_cell_count` as the size times 1/64, 1/64, 1/16, 1/16, truncated to
    /// integers. Returns true; false once initialized.
    fn set_city_size(&self, size_x: f32, size_z: f32) -> bool {
        self.cs.lock();
        let r = {
            let mut st = self.st.borrow_mut();
            if st.initialized {
                false
            } else {
                st.header.city_size = [size_x, size_z];
                st.header.om_cell_count = [cvtt(size_x * 0.015625f32), cvtt(size_z * 0.015625f32)];
                st.header.std_cell_count = [cvtt(size_x * 0.0625f32), cvtt(size_z * 0.0625f32)];
                true
            }
        };
        self.cs.unlock();
        r
    }

    /// Returns the cell size, fixed at 64 by 64.
    fn get_occupant_manager_cell_sizes(&self, out_x: &mut f32, out_z: &mut f32) {
        *out_x = f32::from_bits(1115684864);
        *out_z = f32::from_bits(1115684864);
    }

    /// Returns the world cell count, fixed at 192 by 192.
    fn get_world_cell_count(&self, out_x: &mut i32, out_z: &mut i32) {
        let cells = self.st.borrow().world_cells();
        *out_x = cells;
        *out_z = cells;
    }

    /// Returns the manager cell count from `om_cell_count`.
    fn get_occupant_manager_cell_count(&self, out_x: &mut i32, out_z: &mut i32) {
        let st = self.st.borrow();
        *out_x = st.header.om_cell_count[0];
        *out_z = st.header.om_cell_count[1];
    }

    /// Returns the bounds: 64 and 64, then the `om_cell_count` values, each plus 63.
    fn get_occupant_manager_cell_bounds(
        &self,
        out_min_x: &mut i32,
        out_min_z: &mut i32,
        out_max_x: &mut i32,
        out_max_z: &mut i32,
    ) {
        let st = self.st.borrow();
        *out_min_x = 64;
        *out_min_z = 64;
        *out_max_x = st.header.om_cell_count[0].wrapping_add(63);
        *out_max_z = st.header.om_cell_count[1].wrapping_add(63);
    }

    /// Converts a world cell to an occupant-manager cell by subtracting 64 from each coordinate.
    fn world_cell_to_occupant_manager_cell(&self, x: i32, z: i32, out_x: &mut i32, out_z: &mut i32) {
        *out_x = x.wrapping_sub(64);
        *out_z = z.wrapping_sub(64);
    }

    /// Converts an occupant-manager cell to a world cell by adding 64 to each coordinate.
    fn occupant_manager_cell_to_world_cell(&self, x: i32, z: i32, out_x: &mut i32, out_z: &mut i32) {
        *out_x = x.wrapping_add(64);
        *out_z = z.wrapping_add(64);
    }

    /// Converts to a standard city cell. The x input is unused. The first output is `z * 4 - 256`, and the second output is then shifted left by 2. This quirk is kept deliberately.
    fn world_cell_to_standard_city_cell(&self, _a0: i32, z: i32, out_x: &mut i32, out_z: &mut i32) {
        *out_x = z.wrapping_mul(4).wrapping_sub(256);
        *out_z = out_z.wrapping_shl(2);
    }

    /// Converts a standard city cell to a world cell by dividing each coordinate by 4 (signed, rounding toward zero) and adding 64.
    fn standard_city_cell_to_world_cell(&self, x: i32, z: i32, out_x: &mut i32, out_z: &mut i32) {
        *out_x = (x / 4).wrapping_add(64);
        *out_z = (z / 4).wrapping_add(64);
    }

    /// Converts a world cell to a position: `(cell << 6) - 4096`, as a float.
    fn world_cell_to_position(&self, x: i32, z: i32, out_x: &mut f32, out_z: &mut f32) {
        *out_x = x.wrapping_shl(6).wrapping_sub(4096).to_f32_lossy();
        *out_z = z.wrapping_shl(6).wrapping_sub(4096).to_f32_lossy();
    }

    /// Converts a position to a world cell: `round((p + 4096) / 64 - 0.499)`, using the 1.5 * 2^23 rounding trick.
    fn position_to_world_cell(&self, world_x: f32, world_z: f32, out_x: &mut i32, out_z: &mut i32) {
        let (x, z) = position_to_world_cell(world_x, world_z);
        *out_x = x;
        *out_z = z;
    }

    /// Converts an occupant-manager cell to a position: `cell << 6`, as a float.
    fn occupant_manager_cell_to_position(&self, x: i32, z: i32, out_x: &mut f32, out_z: &mut f32) {
        *out_x = x.wrapping_shl(6).to_f32_lossy();
        *out_z = z.wrapping_shl(6).to_f32_lossy();
    }

    /// Converts a position to an occupant-manager cell: `round(p / 64 - 0.499)`, using the 1.5 * 2^23 rounding trick.
    fn position_to_occupant_manager_cell(&self, x: f32, z: f32, out_x: &mut i32, out_z: &mut i32) {
        *out_x = magic_round(x * 0.015625f32 + -0.499f32);
        *out_z = magic_round(z * 0.015625f32 + -0.499f32);
    }

    /// Converts a standard city cell to a position: `cell << 4`, as a float.
    fn standard_city_cell_to_position(&self, x: i32, z: i32, out_x: &mut f32, out_z: &mut f32) {
        *out_x = x.wrapping_shl(4).to_f32_lossy();
        *out_z = z.wrapping_shl(4).to_f32_lossy();
    }

    /// Converts a position to a standard city cell. Computes `v = p / 16` and `r = round(v - 0.5)` with the rounding trick, then uses `r + 1` when `(r + 1) as f32 == v`, otherwise `r`.
    fn position_to_standard_city_cell(&self, x: f32, z: f32, out_x: &mut i32, out_z: &mut i32) {
        let f = |p: f32| {
            let v = p * 0.0625f32;
            let r = magic_round(v + -0.5f32);
            let r1 = r.wrapping_add(1);
            if v == r1.to_f32_lossy() { r1 } else { r }
        };
        *out_x = f(x);
        *out_z = f(z);
    }

    /// Returns false if the occupant is null or already flagged (flag 1).
    /// Under the lock, takes a reference and initialises the occupant. With no property holder, releases the lock, drops the reference and returns false.
    /// Otherwise the cell box (the bounding box shrunk by 0.1, with each corner converted to world cells and stored as bytes) is saved via `SetOccupantManagerBBox`. The occupant is pushed to the front of every cell in the box, creating lists as needed, and tagged as single-cell when the box is one cell. If the occupant is already in the first cell, releases the lock, drops the reference and returns false.
    /// Then sets flag 1, posts the insert message `0x99ef1142` with p3, and returns true.
    fn insert_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>, msg_param: u32) -> bool {
        let Some(occ) = occupant else { return false };
        if occ.is_flag_set(FLAG_IN_MANAGER) {
            return false;
        }
        let cs = CsGuard::new(&self.cs);
        occ.init();
        if occ.as_property_holder().is_none() {
            return false;
        }
        let b = occupant_cell_box(&**occ);
        occ.set_occupant_manager_b_box(&b);
        let single = single_cell(b);
        let mut dup = false;
        {
            let mut st = self.st.borrow_mut();
            let last = st.world_cells() - 1;
            let mut first = true;
            'outer: for x in i32::from(b[0])..=i32::from(b[2]).min(last) {
                if b[1] > b[3] {
                    break;
                }
                for z in i32::from(b[1])..=i32::from(b[3]).min(last) {
                    if let Some(list) = st.get_occupant_list_no_clip(x, z, true) {
                        if first {
                            if list.iter().any(|e| same(&e.occ, occ)) {
                                dup = true;
                                break 'outer;
                            }
                            first = false;
                        }
                        list.push_front(OccEntry { occ: occ.clone(), single });
                    }
                }
            }
        }
        drop(cs);
        if dup {
            return false;
        }
        occ.set_flag(FLAG_IN_MANAGER);
        occ.post_occupant_message(MSG_OCCUPANT_INSERTED, msg_param);
        true
    }

    /// Returns false for a null occupant. Takes a reference.
    /// If flag 1 is set, under the lock and with a property holder and a manager box, the occupant leaves every cell of its box (emptied lists are freed). Then posts the remove message `0x99ef1143` with p4, clears flag 1 and drops the reference.
    /// Calls Shutdown when p3 is set, drops the reference, and returns true when the occupant was removed.
    fn remove_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>, destroy: bool, message_value: u32) -> bool {
        let Some(occ) = occupant else { return false };
        let mut removed = false;
        if occ.is_flag_set(FLAG_IN_MANAGER) {
            let cs = CsGuard::new(&self.cs);
            if occ.as_property_holder().is_some() {
                let mut b = [0u8; 4];
                if occ.get_occupant_manager_b_box(&mut b) {
                    self.remove_in_box(occ, b);
                    removed = true;
                }
            }
            drop(cs);
            if removed {
                occ.post_occupant_message(MSG_OCCUPANT_REMOVED, message_value);
                occ.clear_flag(FLAG_IN_MANAGER);
            }
        }
        if destroy {
            occ.shutdown();
        }
        removed
    }

    /// Sets the filter's type to p2, then calls the filter overload with that filter, p3 and p4.
    fn remove_occupants(&self, type_id: i32, shutdown: bool, message_value: u32) -> bool {
        let f = self.type_filter_for(type_id.cast_unsigned());
        self.remove_occupants_filter(Some(&f), shutdown, message_value)
    }

    /// Under the lock, scans cells x then z over 0..=191 and collects the entries the filter includes (all entries when the filter is null).
    /// Each collected entry that has a property holder and a manager box leaves every cell of its box, is appended to a list, and has flag 1 cleared.
    /// After unlocking, for each collected entry in order: posts the remove message `0x99ef1143` with p4, calls Shutdown when p3 is set, and drops the reference. Returns true.
    fn remove_occupants_filter(
        &self,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
        shutdown: bool,
        message_value: u32,
    ) -> bool {
        let mut removed: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let cs = CsGuard::new(&self.cs);
        let cells = self.st.borrow().world_cells().wrap::<usize>();
        let rows = self.st.borrow().grid.len().min(cells);
        for x in 0..rows {
            for z in 0..cells {
                let entries = self.cell_snapshot(x, z);
                if entries.is_empty() {
                    continue;
                }
                let mut picked: Vec<Rc<dyn OccupantInterface>> = Vec::new();
                for e in entries.iter() {
                    let inc = match occupant_filter {
                        None => true,
                        Some(f) => f.is_occupant_included(Some(&e.occ)),
                    };
                    if inc {
                        picked.push(e.occ.clone());
                    }
                }
                for occ in &picked {
                    if occ.as_property_holder().is_none() {
                        continue;
                    }
                    let mut b = [0u8; 4];
                    if !occ.get_occupant_manager_b_box(&mut b) {
                        continue;
                    }
                    self.remove_in_box(occ, b);
                    removed.push(occ.clone());
                    occ.clear_flag(FLAG_IN_MANAGER);
                }
            }
        }
        drop(cs);
        for occ in &removed {
            occ.post_occupant_message(MSG_OCCUPANT_REMOVED, message_value);
            if shutdown {
                occ.shutdown();
            }
        }
        true
    }

    /// Returns false if the occupant is null or flag 1 is not set.
    /// Under the lock, with a property holder and the old manager box: computes the new box as in `insert_occupant` and stores it via `SetOccupantManagerBBox`. If the boxes are equal, returns true.
    /// Otherwise the occupant leaves the old cells outside the new box. A missing list at that point is not handled and would crash. It is then pushed to the front of the new cells outside the old box, creating lists as needed. If the single-cell bit changed, the entries in the overlap get the new bit. Returns true.
    /// After unlocking, if the result is true and p3 is set, posts the move message `0x99ef1146` with 0.
    fn move_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>, post_message: bool) -> bool {
        let Some(occ) = occupant else { return false };
        if !occ.is_flag_set(FLAG_IN_MANAGER) {
            return false;
        }
        let cs = CsGuard::new(&self.cs);
        let mut old = [0u8; 4];
        let ok = occ.as_property_holder().is_some() && occ.get_occupant_manager_b_box(&mut old);
        if ok {
            let new = occupant_cell_box(&**occ);
            occ.set_occupant_manager_b_box(&new);
            if old != new {
                let old_single = single_cell(old);
                let new_single = single_cell(new);
                let mut st = self.st.borrow_mut();
                let last = st.world_cells().cast_unsigned() - 1;
                let inside = |b: &[u8; 4], x: u32, z: u32| {
                    !(x < u32::from(b[0]) || x > u32::from(b[2]) || z < u32::from(b[1]) || z > u32::from(b[3]))
                };
                for x in u32::from(old[0])..=u32::from(old[2]).min(last) {
                    if old[1] > old[3] {
                        break;
                    }
                    for z in u32::from(old[1])..=u32::from(old[3]).min(last) {
                        if !inside(&new, x, z) {
                            st.remove_from_cell(x as usize, z as usize, occ, false);
                        }
                    }
                }
                for x in u32::from(new[0])..=u32::from(new[2]).min(last) {
                    if new[1] > new[3] {
                        break;
                    }
                    for z in u32::from(new[1])..=u32::from(new[3]).min(last) {
                        if !inside(&old, x, z)
                            && let Some(list) = st.get_occupant_list(x.cast_signed(), z.cast_signed(), true)
                        {
                            list.push_front(OccEntry { occ: occ.clone(), single: new_single });
                        }
                    }
                }
                if old_single != new_single {
                    let x0 = i32::from(old[0].max(new[0]));
                    let z0 = i32::from(old[1].max(new[1]));
                    let x1 = i32::from(new[2].min(old[2])).min(last.cast_signed());
                    let z1 = i32::from(new[3].min(old[3])).min(last.cast_signed());
                    for x in x0..=x1 {
                        for z in z0..=z1 {
                            if let Some(list) = st.get_occupant_list(x, z, true)
                                && let Some(e) = list.iter_mut().find(|e| same(&e.occ, occ))
                            {
                                e.single = new_single;
                            }
                        }
                    }
                }
            }
        }
        drop(cs);
        if ok && post_message {
            occ.post_occupant_message(MSG_OCCUPANT_MOVED, 0);
        }
        ok
    }

    /// Returns true if the coordinates are outside [0, 191], or the list is null or empty. Otherwise returns false.
    fn is_cell_empty(&self, x: i32, z: i32) -> bool {
        let last = self.last_cell().cast_unsigned();
        if (x.cast_unsigned()) <= last && (z.cast_unsigned()) <= last {
            let st = self.st.borrow();
            if let Some(Some(l)) = st.grid.get(x.wrap::<usize>()).and_then(|c| c.get(z.wrap::<usize>()))
                && !l.is_empty()
            {
                return false;
            }
            return true;
        }
        true
    }

    /// Fills the 8 neighbours of the cell in the order (x-1: z-1, z, z+1), (x: z-1, z+1), (x+1: z-1, z, z+1). When x-1 and z-1 are both in [0, 189], all 8 are written. Otherwise only the neighbours inside [0, 191] are written, in the same order. The count is written to p5 and returned.
    fn get_bounding_cells(
        &self,
        center_x: i32,
        center_z: i32,
        out_neighbours: &mut [[i32; 2]; 8],
        out_count: &mut i32,
    ) -> i32 {
        let left_x = center_x.wrapping_sub(1);
        let low_z = center_z.wrapping_sub(1);
        let last = self.last_cell().cast_unsigned();
        if (left_x.cast_unsigned()) <= last - 2 && (low_z.cast_unsigned()) <= last - 2 {
            let high_z = center_z + 1;
            let right_x = center_x + 1;
            *out_neighbours = [
                [left_x, low_z],
                [left_x, center_z],
                [left_x, high_z],
                [center_x, low_z],
                [center_x, high_z],
                [right_x, low_z],
                [right_x, center_z],
                [right_x, high_z],
            ];
            *out_count = 8;
            return 8;
        }
        *out_count = 0;
        let mut count = 0;
        let mut x = left_x;
        while x <= center_x.wrapping_add(1) {
            let mut z = center_z.wrapping_sub(2);
            let mut parity = 1i32;
            while z <= center_z {
                z += 1;
                let center = ((x ^ center_x) | parity) == 0;
                if (z.cast_unsigned()) <= last && (x.cast_unsigned()) <= last && !center {
                    out_neighbours[(*out_count).wrap::<usize>()] = [x, z];
                    *out_count += 1;
                }
                parity -= 1;
            }
            count = *out_count;
            x += 1;
        }
        count
    }

    /// Under the lock, first searches the occupant's own cell, found through its list. If it is not there and p3 is set, searches the whole grid, x then z. The first cell holding the occupant is written to p4/p5 where those are non-null.
    /// The cell coordinates for the first lookup are initialised to 0 here.
    fn find_occupant(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        search_grid: bool,
        out_x: Option<&mut i32>,
        out_z: Option<&mut i32>,
    ) -> bool {
        let occ = occupant.expect("null cISC4Occupant* (the original crashes)");
        let _cs = CsGuard::new(&self.cs);
        let (mut x, mut z) = (0i32, 0i32);
        let (cx, cz) = self.get_occupant_list_of(&**occ, &mut x, &mut z);
        let mut found = {
            let st = self.st.borrow();
            match st.grid.get(cx.wrap::<usize>()).and_then(|c| c.get(cz.wrap::<usize>())) {
                Some(Some(l)) => l.iter().any(|e| same(&e.occ, occ)),
                _ => false,
            }
        };
        if !found && search_grid {
            let st = self.st.borrow();
            let cells = st.world_cells().wrap::<usize>().min(st.grid.len());
            'scan: for gx in 0..cells {
                for gz in 0..cells {
                    if let Some(Some(l)) = st.grid[gx].get(gz)
                        && l.iter().any(|e| same(&e.occ, occ))
                    {
                        if let Some(p) = out_x {
                            *p = gx.trunc::<i32>();
                        }
                        if let Some(p) = out_z {
                            *p = gz.trunc::<i32>();
                        }
                        found = true;
                        break 'scan;
                    }
                }
            }
        }
        found
    }

    /// Returns false if the manager is not initialised. Otherwise sets the filter's type to p5 and calls the filter overload.
    fn get_first_occupant_by_position(
        &self,
        out_occupant: &mut Option<Rc<dyn OccupantInterface>>,
        x: f32,
        z: f32,
        type_id: u32,
    ) -> bool {
        if !self.st.borrow().initialized {
            return false;
        }
        let f = self.type_filter_for(type_id);
        self.get_first_occupant_by_position_filter(out_occupant, x, z, Some(&f))
    }

    /// Under the lock, if initialised: finds the world cell containing the point. Returns false for a null, zero-size or empty list.
    /// The first entry the filter includes whose bounding box contains the point (max.z > z, max.x > x, x >= min.x, z >= min.z) is written to p2 with a new reference. Returns true.
    fn get_first_occupant_by_position_filter(
        &self,
        out_occupant: &mut Option<Rc<dyn OccupantInterface>>,
        x: f32,
        z: f32,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        self.cs.lock();
        if !self.st.borrow().initialized {
            self.cs.unlock();
            return false;
        }
        let (mut cx, mut cz) = (0, 0);
        OccupantManagerInterface::position_to_world_cell(self, x, z, &mut cx, &mut cz);
        let entries = self.cell_snapshot(cx.wrap::<usize>(), cz.wrap::<usize>());
        for e in entries.iter() {
            if let Some(f) = occupant_filter
                && !f.is_occupant_included(Some(&e.occ))
            {
                continue;
            }
            let (mut mn, mut mx) = ([0f32; 3], [0f32; 3]);
            e.occ.get_bounding_box(&mut mn, &mut mx);
            if mx[2] > z && mx[0] > x && x >= mn[0] && z >= mn[2] {
                *out_occupant = Some(e.occ.clone());
                self.cs.unlock();
                return true;
            }
        }
        self.cs.unlock();
        false
    }

    /// Returns false if the manager is not initialised. Otherwise sets the filter's type to p5 and calls the filter overload directly.
    fn get_first_occupant(
        &self,
        out_occupant: &mut Option<Rc<dyn OccupantInterface>>,
        x: i32,
        z: i32,
        type_id: u32,
    ) -> bool {
        if !self.st.borrow().initialized {
            return false;
        }
        let f = self.type_filter_for(type_id);
        self.get_first_occupant_filter(out_occupant, x, z, Some(&f))
    }

    /// Under the lock, if initialised and x and z are in [0, 191]: the first entry in that cell that the filter includes (any entry when the filter is null) is written to p2 with a new reference. Returns true.
    fn get_first_occupant_filter(
        &self,
        out_occupant: &mut Option<Rc<dyn OccupantInterface>>,
        x: i32,
        z: i32,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        self.cs.lock();
        let last = self.last_cell().cast_unsigned();
        let ok = self.st.borrow().initialized && (x.cast_unsigned()) <= last && (z.cast_unsigned()) <= last;
        if ok {
            let entries = self.cell_snapshot(x.wrap::<usize>(), z.wrap::<usize>());
            for e in entries.iter() {
                let inc = match occupant_filter {
                    None => true,
                    Some(f) => f.is_occupant_included(Some(&e.occ)),
                };
                if inc {
                    *out_occupant = Some(e.occ.clone());
                    self.cs.unlock();
                    return true;
                }
            }
        }
        self.cs.unlock();
        false
    }

    /// Returns false if the manager is not initialised. Otherwise sets the filter's type to p5 and calls the filter overload directly.
    fn get_first_occupant_by_standard_city_cell(
        &self,
        out_occupant: &mut Option<Rc<dyn OccupantInterface>>,
        x: i32,
        z: i32,
        occupant_type: u32,
    ) -> bool {
        if !self.st.borrow().initialized {
            return false;
        }
        let f = self.type_filter_for(occupant_type);
        self.get_first_occupant_by_standard_city_cell_filter(out_occupant, x, z, Some(&f))
    }

    /// Under the lock, if initialised: the standard cell's square spans [c * 16 + 0.1, (c * 16 + 16) - 0.1] on x and z, and its world cell is taken from the low corner. Returns false for a null, zero-size or empty list.
    /// The first entry the filter includes whose bounding box overlaps the square (not (min >= hi) and not (lo >= max) on x and z) is written to p2 with a new reference. Returns true.
    fn get_first_occupant_by_standard_city_cell_filter(
        &self,
        out_occupant: &mut Option<Rc<dyn OccupantInterface>>,
        x: i32,
        z: i32,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        self.cs.lock();
        if !self.st.borrow().initialized {
            self.cs.unlock();
            return false;
        }
        let base_x = x.wrapping_shl(4).to_f32_lossy();
        let base_z = z.wrapping_shl(4).to_f32_lossy();
        let lo_x = base_x + 0.1f32;
        let lo_z = 0.1f32 + base_z;
        let (mut cx, mut cz) = (0, 0);
        OccupantManagerInterface::position_to_world_cell(self, lo_x, lo_z, &mut cx, &mut cz);
        let entries = self.cell_snapshot(cx.wrap::<usize>(), cz.wrap::<usize>());
        let hi_x = (base_x + 16.0f32) + -0.1f32;
        let hi_z = (base_z + 16.0f32) + -0.1f32;
        for e in entries.iter() {
            if let Some(f) = occupant_filter
                && !f.is_occupant_included(Some(&e.occ))
            {
                continue;
            }
            let (mut mn, mut mx) = ([0f32; 3], [0f32; 3]);
            e.occ.get_bounding_box(&mut mn, &mut mx);
            if !(mn[0] >= hi_x) && !(lo_x >= mx[0]) && !(mn[2] >= hi_z) && !(lo_z >= mx[2]) {
                *out_occupant = Some(e.occ.clone());
                self.cs.unlock();
                return true;
            }
        }
        self.cs.unlock();
        false
    }

    /// Returns false if the manager is not initialised. Otherwise sets the filter's type to p5 and calls the filter overload directly.
    fn get_first_occupant_by_standard_city_cells(
        &self,
        out_occupant: &mut Option<Rc<dyn OccupantInterface>>,
        cell_min: Option<&[i32; 2]>,
        cell_max: Option<&[i32; 2]>,
        occupant_type: u32,
    ) -> bool {
        if !self.st.borrow().initialized {
            return false;
        }
        let f = self.type_filter_for(occupant_type);
        self.get_first_occupant_by_standard_city_cells_filter(out_occupant, cell_min, cell_max, Some(&f))
    }

    /// Under the lock, if initialised: the standard cell indices are clamped to [0, count - 1] on each axis, using the stored counts. A null p3 means (0, 0), and a null p4 means the counts; these defaults are not clamped.
    /// The box runs from [c0 * 16 + 0.1] to [(c1 * 16 + 16) - 0.1] on x and z. The +16 is integer arithmetic done before conversion to float. The world cell of each corner is found, and cells are scanned x then z without clamping.
    /// The first entry the filter includes whose bounding box overlaps the box on x and z is written to p2 with a new reference. Returns true.
    fn get_first_occupant_by_standard_city_cells_filter(
        &self,
        out_occupant: &mut Option<Rc<dyn OccupantInterface>>,
        cell_min: Option<&[i32; 2]>,
        cell_max: Option<&[i32; 2]>,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        self.cs.lock();
        let (init, cnt) = {
            let st = self.st.borrow();
            (st.initialized, st.header.std_cell_count)
        };
        if !init {
            self.cs.unlock();
            return false;
        }
        let (mut x0, mut z0) = match cell_min {
            None => (0, 0),
            Some(p) => (clamp_count(p[0], cnt[0]), clamp_count(p[1], cnt[1])),
        };
        let (mut x1, mut z1) = match cell_max {
            None => (cnt[0], cnt[1]),
            Some(p) => (clamp_count(p[0], cnt[0]), clamp_count(p[1], cnt[1])),
        };
        let lo_x = x0.wrapping_shl(4).to_f32_lossy() + 0.1f32;
        let lo_z = z0.wrapping_shl(4).to_f32_lossy() + 0.1f32;
        OccupantManagerInterface::position_to_world_cell(self, lo_x, lo_z, &mut x0, &mut z0);
        let hi_x = x1.wrapping_shl(4).wrapping_add(16).to_f32_lossy() + -0.1f32;
        let hi_z = z1.wrapping_shl(4).wrapping_add(16).to_f32_lossy() + -0.1f32;
        OccupantManagerInterface::position_to_world_cell(self, hi_x, hi_z, &mut x1, &mut z1);
        let mut x = x0;
        while x <= x1 {
            let mut z = z0;
            while z <= z1 {
                let entries = self.cell_snapshot(x.wrap::<usize>(), z.wrap::<usize>());
                for e in entries.iter() {
                    if let Some(f) = occupant_filter
                        && !f.is_occupant_included(Some(&e.occ))
                    {
                        continue;
                    }
                    let (mut mn, mut mx) = ([0f32; 3], [0f32; 3]);
                    e.occ.get_bounding_box(&mut mn, &mut mx);
                    if !(mn[0] >= hi_x) && !(lo_x >= mx[0]) && !(mn[2] >= hi_z) && !(lo_z >= mx[2]) {
                        *out_occupant = Some(e.occ.clone());
                        self.cs.unlock();
                        return true;
                    }
                }
                if z >= z1 {
                    break;
                }
                z += 1;
            }
            if x >= x1 {
                break;
            }
            x += 1;
        }
        self.cs.unlock();
        false
    }

    /// Returns false if the manager is not initialised. A filter type of 0 calls the filter-free overload with a null filter. Otherwise sets the filter's type to p4 and calls the overload with it. The count passes through.
    fn get_occupants_by_b_box(
        &self,
        out_occupants: &mut Vec<Rc<dyn OccupantInterface>>,
        min: Option<&[f32; 3]>,
        max: Option<&[f32; 3]>,
        occupant_type: u32,
        max_count: u32,
    ) -> bool {
        if !self.st.borrow().initialized {
            return false;
        }
        if occupant_type == 0 {
            return self.get_occupants_by_b_box_filter(out_occupants, min, max, None, max_count);
        }
        let f = self.type_filter_for(occupant_type);
        self.get_occupants_by_b_box_filter(out_occupants, min, max, Some(&f), max_count)
    }

    /// Under the lock. Returns false if not initialised or the count is zero.
    /// A null min defaults to (0, -`f32::MAX`, 0). A null max defaults to (the stored x extent, `f32::MAX`, the stored z extent). The world cells of both corners are clamped to [0, 191].
    /// With one cell, its entries are visited in order. With more, cells are visited x then z. An entry not tagged single-cell goes through the hash set first, and entries already seen are skipped; the set is cleared at the end.
    /// An entry the filter includes whose bounding box overlaps the box (not (omin >= max) and not (min >= omax) on x, y and z) gets a new reference and is appended to the output. The count stops all scanning. Returns true.
    fn get_occupants_by_b_box_filter(
        &self,
        out_occupants: &mut Vec<Rc<dyn OccupantInterface>>,
        min_corner: Option<&[f32; 3]>,
        max_corner: Option<&[f32; 3]>,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
        max_count: u32,
    ) -> bool {
        self.cs.lock();
        let (init, size) = {
            let st = self.st.borrow();
            (st.initialized, st.header.city_size)
        };
        if !init || max_count == 0 {
            self.cs.unlock();
            return false;
        }
        let min = match min_corner {
            None => [0.0f32, -f32::MAX, 0.0f32],
            Some(p) => *p,
        };
        let max = match max_corner {
            None => [size[0], f32::MAX, size[1]],
            Some(p) => *p,
        };
        let (mut x0, mut z0, mut x1, mut z1) = (0, 0, 0, 0);
        OccupantManagerInterface::position_to_world_cell(self, min[0], min[2], &mut x0, &mut z0);
        OccupantManagerInterface::position_to_world_cell(self, max[0], max[2], &mut x1, &mut z1);
        let (x0, z0, x1, z1) = (self.clamp_cell(x0), self.clamp_cell(z0), self.clamp_cell(x1), self.clamp_cell(z1));
        let mut n = 0u32;
        if x0 == x1 && z0 == z1 {
            let entries = self.cell_snapshot(x0.wrap::<usize>(), z0.wrap::<usize>());
            for e in entries.iter() {
                if let Some(f) = occupant_filter
                    && !f.is_occupant_included(Some(&e.occ))
                {
                    continue;
                }
                if bbox_overlaps(&*e.occ, &min, &max) {
                    out_occupants.push(e.occ.clone());
                    n += 1;
                    if n >= max_count {
                        break;
                    }
                }
            }
        } else {
            'scan: for x in x0..=x1 {
                for z in z0..=z1 {
                    let entries = self.cell_snapshot(x.wrap::<usize>(), z.wrap::<usize>());
                    for e in entries.iter() {
                        if !e.single && !self.st.borrow_mut().hash_set.insert(&e.occ) {
                            continue;
                        }
                        if let Some(f) = occupant_filter
                            && !f.is_occupant_included(Some(&e.occ))
                        {
                            continue;
                        }
                        if bbox_overlaps(&*e.occ, &min, &max) {
                            out_occupants.push(e.occ.clone());
                            n += 1;
                            if n >= max_count {
                                break 'scan;
                            }
                        }
                    }
                }
            }
            self.st.borrow_mut().hash_set.clear();
        }
        self.cs.unlock();
        true
    }

    /// Returns false if the manager is not initialised. A filter type of 0 calls the filter-free overload with a null filter. Otherwise sets the filter's type to p4 and calls the overload with it.
    fn get_occupants_by_occupant_manager_cells(
        &self,
        out_occupants: &mut Vec<Rc<dyn OccupantInterface>>,
        cell_min: Option<&[i32; 2]>,
        cell_max: Option<&[i32; 2]>,
        occupant_type: u32,
        max_count: u32,
    ) -> bool {
        if !self.st.borrow().initialized {
            return false;
        }
        if occupant_type == 0 {
            return self.get_occupants_by_occupant_manager_cells_filter(
                out_occupants,
                cell_min,
                cell_max,
                None,
                max_count,
            );
        }
        let f = self.type_filter_for(occupant_type);
        self.get_occupants_by_occupant_manager_cells_filter(out_occupants, cell_min, cell_max, Some(&f), max_count)
    }

    /// Under the lock. Returns false for a zero count or if not initialised.
    /// Cell indices address the world grid directly and are clamped to [0, 191]. Defaults are kept: a null p3 is (64, 64), and a null p4 is (the stored extents + 63). These defaults are not clamped.
    /// With one cell, every entry the filter includes is taken. With more, cells are visited x then z through the hash set, as in `get_occupants_by_b_box`, with no box test.
    /// Matches get a new reference and are appended to the output. The count stops all scanning. Returns true.
    fn get_occupants_by_occupant_manager_cells_filter(
        &self,
        out_occupants: &mut Vec<Rc<dyn OccupantInterface>>,
        cell: Option<&[i32; 2]>,
        cell2: Option<&[i32; 2]>,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
        max_count: u32,
    ) -> bool {
        self.cs.lock();
        let (init, om) = {
            let st = self.st.borrow();
            (st.initialized, st.header.om_cell_count)
        };
        if max_count == 0 || !init {
            self.cs.unlock();
            return false;
        }
        let (x0, z0) = match cell {
            None => (64, 64),
            Some(p) => (self.clamp_cell(p[0]), self.clamp_cell(p[1])),
        };
        let (x1, z1) = match cell2 {
            None => (om[0].wrapping_add(63), om[1].wrapping_add(63)),
            Some(p) => (self.clamp_cell(p[0]), self.clamp_cell(p[1])),
        };
        let mut n = 0u32;
        if z0 == z1 && x0 == x1 {
            let entries = self.cell_snapshot(x0.wrap::<usize>(), z0.wrap::<usize>());
            for e in entries.iter() {
                if let Some(f) = occupant_filter
                    && !f.is_occupant_included(Some(&e.occ))
                {
                    continue;
                }
                out_occupants.push(e.occ.clone());
                n += 1;
                if n >= max_count {
                    break;
                }
            }
        } else {
            'scan: for x in x0..=x1 {
                for z in z0..=z1 {
                    let entries = self.cell_snapshot(x.wrap::<usize>(), z.wrap::<usize>());
                    for e in entries.iter() {
                        if !e.single && !self.st.borrow_mut().hash_set.insert(&e.occ) {
                            continue;
                        }
                        if let Some(f) = occupant_filter
                            && !f.is_occupant_included(Some(&e.occ))
                        {
                            continue;
                        }
                        out_occupants.push(e.occ.clone());
                        n += 1;
                        if n >= max_count {
                            break 'scan;
                        }
                    }
                }
            }
            self.st.borrow_mut().hash_set.clear();
        }
        self.cs.unlock();
        true
    }

    /// Returns false if the manager is not initialised. A filter type of 0 calls the filter-free overload with a null filter. Otherwise sets the filter's type to p4 and calls the overload with it.
    fn get_occupants_by_standard_city_cells(
        &self,
        out_occupants: &mut Vec<Rc<dyn OccupantInterface>>,
        cell: Option<&[i32; 2]>,
        cell2: Option<&[i32; 2]>,
        filter_type: u32,
        max_count: u32,
    ) -> bool {
        if !self.st.borrow().initialized {
            return false;
        }
        if filter_type == 0 {
            return self.get_occupants_by_standard_city_cells_filter(out_occupants, cell, cell2, None, max_count);
        }
        let f = self.type_filter_for(filter_type);
        self.get_occupants_by_standard_city_cells_filter(out_occupants, cell, cell2, Some(&f), max_count)
    }

    /// Returns false if the manager is not initialised. Otherwise converts the standard cells to a box (`std_cells_box`) and returns the result of `get_occupants_by_b_box` with the filter.
    fn get_occupants_by_standard_city_cells_filter(
        &self,
        out_occupants: &mut Vec<Rc<dyn OccupantInterface>>,
        cell: Option<&[i32; 2]>,
        cell2: Option<&[i32; 2]>,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
        max_count: u32,
    ) -> bool {
        if !self.st.borrow().initialized {
            return false;
        }
        let (min, max) = self.std_cells_box(cell, cell2);
        self.get_occupants_by_b_box_filter(out_occupants, Some(&min), Some(&max), occupant_filter, max_count)
    }

    /// Returns false if the manager is not initialised. A filter type of 0 calls the iterate-by-box overload with a null filter. Otherwise sets the filter's type to p5 and calls the overload with it.
    fn iterate_occupants_by_b_box(
        &self,
        callback: fn(&Rc<dyn OccupantInterface>, *mut c_void) -> bool,
        callback_data: *mut c_void,
        min_vector: Option<&[f32; 3]>,
        max_vector: Option<&[f32; 3]>,
        filter_type: u32,
    ) -> bool {
        if !self.st.borrow().initialized {
            return false;
        }
        if filter_type == 0 {
            return self.iterate_occupants_by_b_box_filter(callback, callback_data, min_vector, max_vector, None);
        }
        let f = self.type_filter_for(filter_type);
        self.iterate_occupants_by_b_box_filter(callback, callback_data, min_vector, max_vector, Some(&f))
    }

    /// Returns true if the manager is not initialised. min and max are read without a null check. Their world cells are clamped to [0, 191].
    /// With one cell: under the lock, the matches (filter, then the box test as in `get_occupants_by_b_box`) get new references and go into a local list. After unlocking, the callback runs on each until it returns false, and every one is released.
    /// With more cells: a local hash set is used. For each cell (x then z), the same lock, collect, unlock, callback and release steps run. A false from the callback ends the scan after that cell. Returns true.
    fn iterate_occupants_by_b_box_filter(
        &self,
        callback: fn(&Rc<dyn OccupantInterface>, *mut c_void) -> bool,
        callback_data: *mut c_void,
        min_vector: Option<&[f32; 3]>,
        max_vector: Option<&[f32; 3]>,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        if !self.st.borrow().initialized {
            return true;
        }
        let min = *min_vector.expect("null min (the original reads it)");
        let max = *max_vector.expect("null max (the original reads it)");
        let (mut x0, mut z0, mut x1, mut z1) = (0, 0, 0, 0);
        OccupantManagerInterface::position_to_world_cell(self, min[0], min[2], &mut x0, &mut z0);
        OccupantManagerInterface::position_to_world_cell(self, max[0], max[2], &mut x1, &mut z1);
        let (x0, z0, x1, z1) = (self.clamp_cell(x0), self.clamp_cell(z0), self.clamp_cell(x1), self.clamp_cell(z1));
        let pick = |e: &OccEntry| -> bool {
            if let Some(f) = occupant_filter
                && !f.is_occupant_included(Some(&e.occ))
            {
                return false;
            }
            bbox_overlaps(&*e.occ, &min, &max)
        };
        if x0 == x1 && z0 == z1 {
            self.cs.lock();
            let entries = self.cell_snapshot(x0.wrap::<usize>(), z0.wrap::<usize>());
            let got = collect_entries(&entries, None, pick);
            self.cs.unlock();
            run_callbacks(got, callback, callback_data);
            return true;
        }
        let mut seen = InternalOccupantHashSet::new();
        'scan: for x in x0..=x1 {
            for z in z0..=z1 {
                self.cs.lock();
                let entries = self.cell_snapshot(x.wrap::<usize>(), z.wrap::<usize>());
                let got = collect_entries(&entries, Some(&mut seen), pick);
                self.cs.unlock();
                if !run_callbacks(got, callback, callback_data) {
                    break 'scan;
                }
            }
        }
        true
    }

    /// Returns false if the manager is not initialised. A filter type of 0 calls the iterate-over-cells overload with a null filter. Otherwise sets the filter's type to p5 and calls the overload with it.
    fn iterate_occupants(
        &self,
        callback: fn(&Rc<dyn OccupantInterface>, *mut c_void) -> bool,
        callback_data: *mut c_void,
        cell: Option<&[i32; 2]>,
        cell2: Option<&[i32; 2]>,
        filter_type: u32,
    ) -> bool {
        if !self.st.borrow().initialized {
            return false;
        }
        if filter_type == 0 {
            return self.iterate_occupants_filter(callback, callback_data, cell, cell2, None);
        }
        let f = self.type_filter_for(filter_type);
        self.iterate_occupants_filter(callback, callback_data, cell, cell2, Some(&f))
    }

    /// The whole call runs under the lock, including the callbacks, and each cell is also locked separately. Returns true if the manager is not initialised.
    /// World cells are clamped to [0, 191], with the defaults as in `get_occupants_by_occupant_manager_cells`: a null p3 is (64, 64), and a null p4 is (the stored extents + 63).
    /// The arrays are read as `[x, z]`, so index 0 is x and index 1 is z.
    /// With one cell: the entries the filter includes get new references, then the callbacks and releases run as in `iterate_occupants_by_b_box`. With more cells: a local hash set is used, and each cell is collected and called back in turn. A false from the callback ends the scan. Returns true.
    fn iterate_occupants_filter(
        &self,
        callback: fn(&Rc<dyn OccupantInterface>, *mut c_void) -> bool,
        callback_data: *mut c_void,
        cell: Option<&[i32; 2]>,
        cell2: Option<&[i32; 2]>,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        self.cs.lock();
        let (init, om) = {
            let st = self.st.borrow();
            (st.initialized, st.header.om_cell_count)
        };
        if init {
            let (x0, z0) = match cell {
                None => (64, 64),
                Some(p) => (self.clamp_cell(p[0]), self.clamp_cell(p[1])),
            };
            let (x1, z1) = match cell2 {
                None => (om[0].wrapping_add(63), om[1].wrapping_add(63)),
                Some(p) => (self.clamp_cell(p[0]), self.clamp_cell(p[1])),
            };
            let pick = |e: &OccEntry| -> bool {
                match occupant_filter {
                    None => true,
                    Some(f) => f.is_occupant_included(Some(&e.occ)),
                }
            };
            if z0 == z1 && x0 == x1 {
                self.cs.lock();
                let entries = self.cell_snapshot(x0.wrap::<usize>(), z0.wrap::<usize>());
                let got = collect_entries(&entries, None, pick);
                self.cs.unlock();
                run_callbacks(got, callback, callback_data);
            } else {
                let mut seen = InternalOccupantHashSet::new();
                'scan: for x in x0..=x1 {
                    for z in z0..=z1 {
                        self.cs.lock();
                        let entries = self.cell_snapshot(x.wrap::<usize>(), z.wrap::<usize>());
                        let got = collect_entries(&entries, Some(&mut seen), pick);
                        self.cs.unlock();
                        if !run_callbacks(got, callback, callback_data) {
                            break 'scan;
                        }
                    }
                }
            }
        }
        self.cs.unlock();
        true
    }

    /// Returns false if the manager is not initialised. Otherwise converts the standard cells to a box (`std_cells_box`) and returns the result of `iterate_occupants_by_b_box` with the filter.
    fn iterate_occupants_by_standard_city_cell_filter(
        &self,
        callback: fn(&Rc<dyn OccupantInterface>, *mut c_void) -> bool,
        callback_data: *mut c_void,
        cell: Option<&[i32; 2]>,
        cell2: Option<&[i32; 2]>,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        if !self.st.borrow().initialized {
            return false;
        }
        let (min, max) = self.std_cells_box(cell, cell2);
        self.iterate_occupants_by_b_box_filter(callback, callback_data, Some(&min), Some(&max), occupant_filter)
    }

    /// Returns false if the manager is not initialised. A filter type of 0 calls the iterate-by-standard-cell overload with a null filter. Otherwise sets the filter's type to p5 and calls the overload with it.
    fn iterate_occupants_by_standard_city_cell(
        &self,
        callback: fn(&Rc<dyn OccupantInterface>, *mut c_void) -> bool,
        callback_data: *mut c_void,
        cell_min: Option<&[i32; 2]>,
        cell_max: Option<&[i32; 2]>,
        filter_type: u32,
    ) -> bool {
        if !self.st.borrow().initialized {
            return false;
        }
        if filter_type == 0 {
            return self.iterate_occupants_by_standard_city_cell_filter(
                callback,
                callback_data,
                cell_min,
                cell_max,
                None,
            );
        }
        let f = self.type_filter_for(filter_type);
        self.iterate_occupants_by_standard_city_cell_filter(callback, callback_data, cell_min, cell_max, Some(&f))
    }

    /// Releases a reference on each entry in order, then clears the list.
    fn release_occupant_list(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) {
        out_occupants.clear();
    }

    /// Writes version 1 as a u16, the two size floats, the four counts, and the row count. For each row, writes its length, then for each cell writes the list size and each occupant through the serializable write helper (size 0 for a null or empty list).
    /// Returns true only if the stream reports no error.
    fn write(&self, ostream: &dyn OStream) -> bool {
        ostream.set_uint16(1);
        let st = self.st.borrow();
        st.header.write(ostream);
        ostream.set_uint32(st.grid.len().trunc::<u32>());
        let s = ostream;
        for row in &st.grid {
            ostream.set_uint32(row.len().trunc::<u32>());
            for cell in row {
                match cell {
                    Some(l) if !l.is_empty() => {
                        ostream.set_uint32(l.len().trunc::<u32>());
                        for e in l {
                            ::av_lib::load_save::write_serializable_rc(s, Some(&e.occ));
                        }
                    }
                    _ => {
                        ostream.set_uint32(0);
                    }
                }
            }
        }
        !ostream.get_error()
    }

    /// Reads the manager from a stream. The stream's version must be 1, otherwise the read fails.
    /// Reads the sizes and counts, then resizes the rows and each row's cells to match.
    /// A cell with entries gets a new list, replacing any old one. Each occupant read from the stream is appended to the back of that list, and is tagged when its manager box covers exactly one cell.
    /// An occupant that spans several cells and is already in the hash set is released.
    /// Clears the hash set. Returns false if the stream reports an error.
    fn read(&self, istream: &dyn IStream) -> bool {
        self.read_checked(istream).is_ok()
    }

    /// Returns the class ID 0x98f964d.
    fn get_gzclsid(&self) -> i32 {
        CLSID_OCCUPANT_MANAGER.cast_signed()
    }

    /// Accepts any message: reads its type, then returns true.
    fn do_message(&self, message: Option<&Rc<dyn Message2>>) -> bool {
        message.expect("null cIGZMessage2* (the original crashes)").get_type();
        true
    }
}

/// Range queries match a recorded reference output on the same grid, fakes and cases.
#[cfg(test)]
mod tests_range_queries;

#[cfg(test)]
mod tests_corrupt_counts {
    use super::*;
    use av_testkit::RamSegment;

    fn load(bytes: Vec<u8>) -> bool {
        let seg = RamSegment::new();
        seg.set_record(1, 2, 3, bytes);
        seg.read(&*OccupantManager::new(), 1, 2, 3)
    }

    fn header() -> Vec<u8> {
        let mut b = 1u16.to_le_bytes().to_vec();
        for _ in 0..2 {
            b.extend(1.0f32.to_le_bytes());
        }
        for _ in 0..4 {
            b.extend(1i32.to_le_bytes());
        }
        b
    }

    /// Behaviour: a row count of 0xFFFFFFFF fails the read without allocating the rows. Why: the count is read from the file and must be bounded.
    #[test]
    fn huge_row_count_is_rejected() {
        let mut b = header();
        b.extend(u32::MAX.to_le_bytes());
        assert!(!load(b));
    }

    /// Behaviour: a cell count of 0xFFFFFFFF fails the read. Why: it sizes each row and is read from the file.
    #[test]
    fn huge_cell_count_is_rejected() {
        let mut b = header();
        b.extend(1u32.to_le_bytes());
        b.extend(u32::MAX.to_le_bytes());
        assert!(!load(b));
    }

    /// Behaviour: a per-cell occupant count of 0xFFFFFFFF fails the read. Why: the loop would otherwise run billions of times on an exhausted stream.
    #[test]
    fn huge_occupant_count_is_rejected() {
        let mut b = header();
        b.extend(1u32.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(u32::MAX.to_le_bytes());
        assert!(!load(b));
    }
}

#[cfg(test)]
mod tests_cell_entries {
    use super::*;

    /// `position_to_world_cell` for a point past the city edge returns a cell index past the end of the grid (for example, cell 194 in a 192-cell grid). `cell_entries` returns an empty list for such a cell instead of reading past the end of the column storage. Cells inside the grid still return their lists.
    #[test]
    fn cell_entries_out_of_grid_is_empty() {
        let mut st = OccupantManagerState { grid: vec![vec![None; 192]; 192], ..OccupantManagerState::default() };
        st.grid[3][4] = Some(std::collections::VecDeque::new());
        assert!(st.cell_entries(194, 194).is_empty());
        assert!(st.cell_entries(0, 194).is_empty());
        assert!(st.cell_entries(194, 0).is_empty());
        assert!(st.cell_entries(usize::MAX, 5).is_empty());
        assert!(st.cell_entries(3, 4).is_empty());
        assert!(st.cell_entries(191, 191).is_empty());
        let (cx, cz) = position_to_world_cell(4096.0 * 2.0 + 200.0, 4096.0 * 2.0 + 200.0);
        assert!(cx >= 192 && cz >= 192);
        assert!(st.cell_entries(cx.wrap::<usize>(), cz.wrap::<usize>()).is_empty());
    }
}

#[cfg(test)]
mod tests_query_scratch {
    use super::*;
    use std::collections::BTreeSet;

    /// A one-metre box at `x`.
    struct BoxOccupant {
        x: f32,
    }
    impl Object for BoxOccupant {}

    impl OccupantInterface for BoxOccupant {
        fn get_type(&self) -> u32 {
            0
        }
        fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
            *out_min = [self.x, 0.0, 1.0];
            *out_max = [self.x + 1.0, 1.0, 2.0];
        }
        fn init(&self) -> bool {
            unreachable!("init")
        }
        fn shutdown(&self) -> bool {
            unreachable!("shutdown")
        }
        fn is_initialized(&self) -> bool {
            unreachable!("is_initialized")
        }
        fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
            None
        }
        fn get_position(&self, _a0: &mut [f32; 3]) {
            unreachable!("get_position")
        }
        fn set_position(&self, _a0: &[f32; 3]) {
            unreachable!("set_position")
        }
        fn get_bounding_city_cells(&self, _a0: &mut GridRect<i32>) {
            unreachable!("get_bounding_city_cells")
        }
        fn set_removal_flags(&self, _a0: i32) {
            unreachable!("set_removal_flags")
        }
        fn unset_removal_flags(&self, _a0: i32) {
            unreachable!("unset_removal_flags")
        }
        fn can_remove(&self, _a0: i32) -> bool {
            unreachable!("can_remove")
        }
        fn post_occupant_message(&self, _a0: u32, _a1: u32) {
            unreachable!("post_occupant_message")
        }
        fn get_highlight(&self) -> i32 {
            unreachable!("get_highlight")
        }
        fn set_highlight(&self, _a0: i32, _a1: bool) {
            unreachable!("set_highlight")
        }
        fn set_visibility(&self, _a0: bool, _a1: bool) {
            unreachable!("set_visibility")
        }
        fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
            unreachable!("get_placeable_object")
        }
        fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
            unreachable!("get_or_create_placeable_object")
        }
        fn set_placeable_object(&self, _a0: Option<&Rc<dyn PlaceableObject3DInterface>>) {
            unreachable!("set_placeable_object")
        }
        fn is_occupant_group(&self, _a0: u32) -> bool {
            unreachable!("is_occupant_group")
        }
        fn add_occupant_group(&self, _a0: u32) {
            unreachable!("add_occupant_group")
        }
        fn get_occupant_groups(&self, _a0: &mut BTreeSet<u32>) -> bool {
            unreachable!("get_occupant_groups")
        }
        fn get_occupant_manager_b_box(&self, _a0: &mut [u8; 4]) -> bool {
            unreachable!("get_occupant_manager_b_box")
        }
        fn set_occupant_manager_b_box(&self, _a0: &[u8; 4]) {
            unreachable!("set_occupant_manager_b_box")
        }
        fn get_lot_tag(&self, _a0: &mut u32) -> bool {
            unreachable!("get_lot_tag")
        }
        fn set_lot_tag(&self, _a0: u32) {
            unreachable!("set_lot_tag")
        }
        fn set_flag(&self, _a0: u32) {
            unreachable!("set_flag")
        }
        fn set_all_flags(&self, _a0: u32) {
            unreachable!("set_all_flags")
        }
        fn clear_flag(&self, _a0: u32) {
            unreachable!("clear_flag")
        }
        fn is_flag_set(&self, _a0: u32) -> bool {
            unreachable!("is_flag_set")
        }
        fn get_flags(&self) -> u32 {
            unreachable!("get_flags")
        }
    }

    /// A filter that queries the same cell again from inside each call, and records what that
    /// nested query found.
    struct Reentrant {
        manager: Rc<OccupantManager>,
        nested: RefCell<Vec<usize>>,
    }
    impl Object for Reentrant {}
    impl OccupantFilterInterface for Reentrant {
        fn is_occupant_included(&self, _: Option<&Rc<dyn OccupantInterface>>) -> bool {
            let mut found = Vec::new();
            assert!(OccupantManagerInterface::get_occupants_by_b_box_filter(
                &*self.manager,
                &mut found,
                Some(&[0.0, 0.0, 0.0]),
                Some(&[32.0, 8.0, 8.0]),
                None,
                u32::MAX,
            ));
            self.nested.borrow_mut().push(found.len());
            true
        }
        fn is_occupant_type_included(&self, _: u32) -> bool {
            true
        }
        fn is_property_holder_included(&self, _: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
            true
        }
    }

    /// Behaviour: a filter that runs another query of the same cell while the outer query iterates
    /// sees the whole cell, the outer query keeps its own copy in order, and the buffers go back
    /// to the pool empty and are reused.
    #[test]
    fn a_reentrant_filter_query_gets_its_own_buffer() {
        let manager = OccupantManager::new();
        let occupants: Vec<Rc<dyn OccupantInterface>> =
            [1.0, 5.0, 9.0].map(|x| Rc::new(BoxOccupant { x }) as Rc<dyn OccupantInterface>).into();
        let (cx, cz) = position_to_world_cell(1.0, 1.0);
        {
            let mut st = manager.st.borrow_mut();
            st.initialized = true;
            st.header.city_size = [1024.0, 1024.0];
            st.grid = vec![vec![None; 192]; 192];
            st.grid[cx.wrap::<usize>()][cz.wrap::<usize>()] =
                Some(occupants.iter().map(|o| OccEntry { occ: o.clone(), single: true }).collect());
        }
        let filter = Rc::new(Reentrant { manager: manager.clone(), nested: RefCell::new(Vec::new()) });
        let as_filter: Rc<dyn OccupantFilterInterface> = filter.clone();
        for round in 0..2 {
            let mut found = Vec::new();
            assert!(OccupantManagerInterface::get_occupants_by_b_box_filter(
                &*manager,
                &mut found,
                Some(&[0.0, 0.0, 0.0]),
                Some(&[32.0, 8.0, 8.0]),
                Some(&as_filter),
                u32::MAX,
            ));
            assert!(found.iter().zip(&occupants).all(|(a, b)| Rc::ptr_eq(a, b)) && found.len() == 3);
            assert_eq!(*filter.nested.borrow(), vec![3; 3 * (round + 1)]);
            let pool = manager.scratch.borrow();
            assert_eq!(pool.len(), 2, "one buffer per nesting depth, reused");
            assert!(pool.iter().all(Vec::is_empty), "no occupant is kept alive by the pool");
        }
        manager.st.borrow_mut().initialized = false;
    }

    /// Behaviour: a cell box reaching past the grid, or a grid that is empty or smaller than the world,
    /// is clamped or answered as empty instead of panicking, and the critical section ends up unlocked.
    #[test]
    fn out_of_range_cell_box_and_empty_grid_do_not_panic() {
        let manager = OccupantManager::new();
        let occ: Rc<dyn OccupantInterface> = Rc::new(BoxOccupant { x: 1.0 });
        assert!(manager.is_cell_empty(3, 4));
        assert!(!OccupantManagerInterface::find_occupant(&*manager, Some(&occ), true, None, None));
        manager.remove_in_box(&occ, [0, 0, 255, 255]);
        {
            let mut st = manager.st.borrow_mut();
            st.header.city_size = [1024.0, 1024.0];
            assert!(st.get_occupant_list_no_clip(300, 300, true).is_none());
            st.remove_from_cell(300, 300, &occ, false);
            st.grid = vec![vec![None; 8]; 8];
            assert!(st.get_occupant_list_no_clip(100, 100, true).is_none());
        }
        manager.remove_in_box(&occ, [0, 0, 255, 255]);
        assert!(!OccupantManagerInterface::find_occupant(&*manager, Some(&occ), true, None, None));
        assert_eq!(manager.cs.try_lock(), Some(1), "no guard left the section locked");
        manager.cs.unlock();
    }
}

/// Cell conversions, city size and insert/remove/move bookkeeping.
#[cfg(test)]
mod tests_cells_and_bookkeeping;

#[cfg(test)]
mod tests_plain_state;
