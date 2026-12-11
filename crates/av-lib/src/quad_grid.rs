//! A square grid of quadrants. Each element keeps the rectangle of quadrants it covers (inclusive) and sits in every quadrant of it. Each quadrant holds one reference to the element, tracked by the element's reference count; when that count reaches 0 the element is destroyed. Here the element is an `Rc<dyn GridElement>`: the count is kept the same way and the Rc frees the memory.

use std::cell::Cell;
use std::rc::Rc;

use av_iface::GridRect;

/// Element flag: the element is drawn from the backing store (the static scene), not every frame.
pub const ELEMENT_STATIC: u16 = 8;
/// Element flag: the element is also drawn as an overlay after the dynamic lists, even from the backing store.
pub const ELEMENT_OVERLAY: u16 = 0x80;

/// Whether the dynamic view visits an element with these flags: every element outside the backing store, and every
/// overlay.
#[must_use]
pub const fn is_dynamic_listed(flags: u16) -> bool {
    flags & ELEMENT_STATIC == 0 || flags & ELEMENT_OVERLAY != 0
}

/// The quadrant rectangles of the elements whose dynamic-view class (`is_dynamic_listed`) changed, kept so that every
/// grid can drop the cached dynamic lists of just those quadrants. A ring of the latest changes: a grid that fell
/// further behind than the ring holds drops all its lists instead.
mod reclass_log {
    use std::cell::RefCell;

    const CAPACITY: usize = 256;

    struct Log {
        /// Changes recorded so far; the next one goes to `rects[next % CAPACITY]`.
        next: u64,
        rects: [[i32; 4]; CAPACITY],
    }

    thread_local! {
        static LOG: RefCell<Log> = const { RefCell::new(Log { next: 0, rects: [[0; 4]; CAPACITY] }) };
    }

    /// Records a class change of an element covering the quadrant rectangle `rect` (x1, y1, x2, y2, inclusive).
    pub(super) fn record(rect: [i32; 4]) {
        LOG.with_borrow_mut(|l| {
            l.rects[(l.next % CAPACITY as u64) as usize] = rect;
            l.next += 1;
        });
    }

    /// The number of changes recorded so far.
    pub(super) fn position() -> u64 {
        LOG.with_borrow(|l| l.next)
    }

    /// Calls `f` with every rectangle recorded from `seen` on and returns the new position, or `None` when some of
    /// those were already overwritten.
    pub(super) fn since(seen: u64, mut f: impl FnMut([i32; 4])) -> Option<u64> {
        LOG.with_borrow(|l| {
            if l.next - seen > CAPACITY as u64 {
                return None;
            }
            for k in seen..l.next {
                f(l.rects[(k % CAPACITY as u64) as usize]);
            }
            Some(l.next)
        })
    }
}

/// The part of a grid element that the quad grid reads. It is 0x28 (40) bytes in size.
#[derive(Debug, Default)]
pub struct GridElementBase {
    /// Number of references to the element (u16).
    /// The original deletes the element when it reaches 0.
    pub ref_count: Cell<u16>,
    /// Bit 0x4000 marks the element as already collected in `GetAllElements`; bits 8 (`ELEMENT_STATIC`) and 0x80
    /// (`ELEMENT_OVERLAY`) decide whether the dynamic view visits it. Written only through `set_flags`, which tells the
    /// quad grids when that decision changes.
    flags: Cell<u16>,
    /// First quadrant x.
    pub x1: Cell<i32>,
    /// First quadrant y.
    pub y1: Cell<i32>,
    /// Last quadrant x (inclusive).
    pub x2: Cell<i32>,
    /// Last quadrant y (inclusive).
    pub y2: Cell<i32>,
}

impl GridElementBase {
    /// The element's flags.
    #[must_use]
    pub fn flags(&self) -> u16 {
        self.flags.get()
    }

    /// Stores the element's flags. When that changes whether the dynamic view visits the element, the change is
    /// recorded with the element's quadrant rectangle, so the grid holding it refreshes those quadrants' dynamic lists.
    pub fn set_flags(&self, flags: u16) {
        let old = self.flags.replace(flags);
        if is_dynamic_listed(old) != is_dynamic_listed(flags) {
            reclass_log::record([self.x1.get(), self.y1.get(), self.x2.get(), self.y2.get()]);
        }
    }
}

/// A grid element: the subclasses of `GridElementBase` embed one and give it back here.
pub trait GridElement {
    fn grid_element(&self) -> &GridElementBase;
    /// The element as the GridElement3DInterface the `Render3D` keeps in its grid (`GridElement3D`
    /// derives `GridElementBase`); `None` for any other element.
    fn as_3d_grid_element(&self) -> Option<&dyn av_iface::GridElement3DInterface> {
        None
    }
}

impl GridElement for GridElementBase {
    fn grid_element(&self) -> &GridElementBase {
        self
    }
}

/// `GridElementBase*` held by the quadrants.
pub type GridElementRef = Rc<dyn GridElement>;

fn same_element(a: &GridElementRef, b: &GridElementRef) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

/// `if (--e->f8 == 0) delete e;` of the original (vtable slot 1): the Rc does the delete.
fn release_element(e: &dyn GridElement) {
    let g = e.grid_element();
    g.ref_count.set(g.ref_count.get().wrapping_sub(1));
}

/// The coordinate conversion of the original: `v * inv - 0.5` rounded to nearest, ties to
/// even, by adding 12582912.0f (1.5 * 2^23) and reading the float's bits back (minus
/// 0x4b400000). Two `addss` after the `mulss`, in that order.
fn grid_coord(v: f32, inv: f32) -> i32 {
    let t = v * inv + -0.5f32;
    let t = t + 12_582_912.0f32;
    (t.to_bits().cast_signed()).wrapping_sub(0x4b40_0000)
}

use framework::cast::*;
use framework::x86::cvttsd2si;

/// `QuadGridQuadrant` (0x20 bytes in the grid's vectors).
#[derive(Default)]
pub struct QuadGridQuadrant {
    /// A list of pointers to grid elements.
    elements: Vec<GridElementRef>,
    /// Flags OR-ed in by `AddElement` and `SetQuadrantFlagsForElement` (16-bit store).
    pub flags: u16,
    /// The positions in `elements`, ascending, of the elements the dynamic view visits (`is_dynamic_listed`). Built
    /// on demand and then kept up to date by every change to `elements`; it is current while `dynamic_epoch` equals
    /// the grid's epoch. An epoch of 0 means it was never built (or was dropped) and is not maintained.
    dynamic: Vec<u32>,
    dynamic_epoch: u64,
}

impl QuadGridQuadrant {
    /// The elements of this quadrant, in list order.
    #[must_use]
    pub fn elements(&self) -> &[GridElementRef] {
        &self.elements
    }

    /// Appends the element to this quadrant's list, then increments the element's reference count.
    pub fn add_element(&mut self, e: &GridElementRef) {
        let g = e.grid_element();
        if self.dynamic_epoch != 0 && is_dynamic_listed(g.flags()) {
            self.dynamic.push(self.elements.len().trunc::<u32>());
        }
        self.elements.push(e.clone());
        g.ref_count.set(g.ref_count.get().wrapping_add(1));
    }

    /// Removes the first matching entry and drops one reference to the element, freeing it when the count reaches zero. The last entry moves into the vacated slot, and the list shrinks by one (`pop_back`).
    pub fn remove_element(&mut self, e: &GridElementRef) {
        let Some(i) = self.elements.iter().position(|x| same_element(x, e)) else { return };
        release_element(&**e);
        self.elements.swap_remove(i);
        self.note_swap_remove(i.trunc::<u32>(), self.elements.len().trunc::<u32>());
    }

    /// Drops one reference for each element in order, then empties the list.
    pub fn remove_all_elements(&mut self) {
        for e in &self.elements {
            release_element(&**e);
        }
        self.elements.clear();
        self.dynamic.clear();
    }

    /// Keeps the dynamic list in step with a `swap_remove(i)` of a list whose last position was `last`: position `i`
    /// leaves, and the element at `last` (when it is another one) takes position `i`.
    fn note_swap_remove(&mut self, i: u32, last: u32) {
        if self.dynamic_epoch == 0 {
            return;
        }
        if let Ok(k) = self.dynamic.binary_search(&i) {
            self.dynamic.remove(k);
        }
        // `last` is the greatest position, so when it is listed it is the final entry.
        if i != last && self.dynamic.last() == Some(&last) {
            self.dynamic.pop();
            let k = self.dynamic.binary_search(&i).unwrap_or_else(|k| k);
            self.dynamic.insert(k, i);
        }
    }

    /// Rebuilds the dynamic list from the elements' flags unless it is current for `epoch`.
    fn refresh_dynamic(&mut self, epoch: u64) {
        if self.dynamic_epoch == epoch {
            return;
        }
        self.dynamic.clear();
        for (i, e) in self.elements.iter().enumerate() {
            if is_dynamic_listed(e.grid_element().flags()) {
                self.dynamic.push(i.trunc::<u32>());
            }
        }
        self.dynamic_epoch = epoch;
    }
}

/// `QuadGrid` (0x30 bytes).
pub struct QuadGrid {
    /// Elements in the grid (`AddElement` +1, `RemoveElement` -1).
    pub element_count: i32,
    /// Grid width (`SetSize`'s first argument).
    pub width: f32,
    /// Quadrant width.
    pub quadrant_size: f32,
    /// 1 / quadrant width.
    pub inv_quadrant_size: f32,
    /// Quadrants per side.
    pub quadrants_per_side: i32,
    /// Vec<Vec<QuadGridQuadrant>>, indexed `[x][y]`.
    pub quadrants: Vec<Vec<QuadGridQuadrant>>,
    /// The epoch of the quadrants' dynamic lists (never 0): a list built at another epoch is rebuilt before use.
    dynamic_epoch: u64,
    /// How far into the class-change log this grid has dropped the affected dynamic lists.
    reclass_seen: u64,
}

impl QuadGrid {
    /// Starts empty: element count 0, the two float fields set to 0.0 and 1.0, one quadrant per side and no quadrant lists. Then sizes the grid with `set_size`.
    pub fn new(width: f32, quadrant_size: f32) -> Self {
        let mut g = Self {
            element_count: 0,
            width,
            quadrant_size: 0.0,
            inv_quadrant_size: 1.0,
            quadrants_per_side: 1,
            quadrants: Vec::new(),
            dynamic_epoch: 1,
            reclass_seen: reclass_log::position(),
        };
        g.set_size(width, quadrant_size);
        g
    }

    /// Computes the quadrants per side as `n = (int)((double)(width / quadrant_size) + 0.1)`: the division is done in f32, then the result is widened to f64, nudged by 0.1 and truncated. Resizes the grid to n x n quadrants, keeping or cutting existing rows as `Vec::resize` does. A negative n becomes a huge size and fails with a length error.
    pub fn set_size(&mut self, width: f32, quadrant_size: f32) -> bool {
        let n = cvttsd2si(f64::from(width / quadrant_size) + 0.1);
        self.quadrants_per_side = n;
        self.width = width;
        self.quadrant_size = quadrant_size;
        self.inv_quadrant_size = 1.0f32 / quadrant_size;
        self.quadrants.resize_with(i64::from(n).wrap::<usize>(), Vec::new);
        let n = self.quadrants_per_side;
        if n <= 0 {
            return true;
        }
        for row in self.quadrants.iter_mut().take(n.wrap::<usize>()) {
            row.resize_with(n.wrap::<usize>(), Default::default);
        }
        true
    }

    /// Clears the elements from every quadrant, row by row. The element count is left unchanged.
    pub fn remove_all_elements(&mut self) {
        let n = self.quadrants_per_side;
        for x in 0..n {
            for y in 0..n {
                self.quadrants[x.wrap::<usize>()][y.wrap::<usize>()].remove_all_elements();
            }
        }
    }

    /// The clamp of `AddElement`, `RemoveElement` and `SetQuadrantFlagsForElement`: x1/y1 at least 0,
    /// x2/y2 at most n - 1.
    fn clamped(&self, g: &GridElementBase) -> (i32, i32, i32, i32) {
        let n = self.quadrants_per_side;
        let x1 = g.x1.get().max(0);
        let y1 = g.y1.get().max(0);
        let x2 = if g.x2.get() >= n { n - 1 } else { g.x2.get() };
        let y2 = if g.y2.get() < n { g.y2.get() } else { n - 1 };
        (x1, y1, x2, y2)
    }

    /// Adds the element to every quadrant of its clamped rectangle, `ORing` `flags` into each quadrant as a 16-bit value. Returns true and increments the element's count when at least one quadrant took it.
    pub fn add_element(&mut self, e: &GridElementRef, flags: u32) -> bool {
        let (mut x, y1, x2, y2) = self.clamped(e.grid_element());
        let mut added = false;
        if x <= x2 {
            loop {
                if y1 <= y2 {
                    for y in y1..=y2 {
                        let q = &mut self.quadrants[x.wrap::<usize>()][y.wrap::<usize>()];
                        q.add_element(e);
                        q.flags |= flags.trunc::<u16>();
                    }
                    added = true;
                }
                let more = x < x2;
                x += 1;
                if !more {
                    break;
                }
            }
        }
        if !added {
            return false;
        }
        self.element_count += 1;
        true
    }

    /// Calls `remove_element` on every quadrant of the clamped rectangle. Returns true and decrements the element's count when the rectangle contained a quadrant.
    pub fn remove_element(&mut self, e: &GridElementRef) -> bool {
        let (mut x, y1, x2, y2) = self.clamped(e.grid_element());
        let mut removed = false;
        if x <= x2 {
            loop {
                if y1 <= y2 {
                    for y in y1..=y2 {
                        self.quadrants[x.wrap::<usize>()][y.wrap::<usize>()].remove_element(e);
                    }
                    removed = true;
                }
                let more = x < x2;
                x += 1;
                if !more {
                    break;
                }
            }
        }
        if !removed {
            return false;
        }
        self.element_count -= 1;
        true
    }

    /// Returns true straight away when the quadrant rectangle does not change. Otherwise, while holding a reference, removes the element from its old quadrants; if that succeeds, stores the new rectangle and adds the element to the new quadrants. Then releases the held reference, freeing the element at zero.
    pub fn move_element(&mut self, e: &GridElementRef, rect: &GridRect<f32>, flags: u32) -> bool {
        let inv = self.inv_quadrant_size;
        let (x1, y1) = (grid_coord(rect.x1, inv), grid_coord(rect.y1, inv));
        let (x2, y2) = (grid_coord(rect.x2, inv), grid_coord(rect.y2, inv));
        let g = e.grid_element();
        if x1 == g.x1.get() && y1 == g.y1.get() && x2 == g.x2.get() && y2 == g.y2.get() {
            return true;
        }
        g.ref_count.set(g.ref_count.get().wrapping_add(1));
        let result = if self.remove_element(e) {
            g.x1.set(x1);
            g.y1.set(y1);
            g.x2.set(x2);
            g.y2.set(y2);
            self.add_element(e, flags)
        } else {
            false
        };
        release_element(&**e);
        result
    }

    /// Collects the elements of all quadrants (x, then y, then list order), each only once: a flag bit on the element marks it while collecting. Stops once `count` elements are found. Writes them to `out`, clears the marks, and sets `count` to the number found.
    pub fn get_all_elements(&mut self, out: &mut [Option<GridElementRef>], count: &mut i32) {
        let mut found: Vec<GridElementRef> = Vec::new();
        let mut total = 0i32;
        let n = self.quadrants_per_side;
        'all: for x in 0..n.max(0) {
            for y in 0..n {
                for e in &self.quadrants[x.wrap::<usize>()][y.wrap::<usize>()].elements {
                    let g = e.grid_element();
                    if g.flags() & 0x4000 == 0 {
                        g.set_flags(g.flags() | 0x4000);
                        found.push(e.clone());
                        total += 1;
                        if total >= *count {
                            break 'all;
                        }
                    }
                }
            }
        }
        *count = found.len().trunc::<i32>();
        for (k, e) in found.into_iter().enumerate() {
            let g = e.grid_element();
            g.set_flags(g.flags() & !0x4000);
            out[k] = Some(e);
        }
    }

    /// Computes the quadrant rectangle of `rect`: x1 and y1 are raised to 0, x2 and y2 are lowered to n - 1.
    pub fn get_quadrant_bounds_of_screen_rect(
        &self,
        rect: &GridRect<f32>,
        x1: &mut i32,
        y1: &mut i32,
        x2: &mut i32,
        y2: &mut i32,
    ) {
        let inv = self.inv_quadrant_size;
        *x1 = grid_coord(rect.x1, inv);
        *y1 = grid_coord(rect.y1, inv);
        *x2 = grid_coord(rect.x2, inv);
        *y2 = grid_coord(rect.y2, inv);
        if *x1 < 0 {
            *x1 = 0;
        }
        if *y1 < 0 {
            *y1 = 0;
        }
        if *x2 >= self.quadrants_per_side {
            *x2 = self.quadrants_per_side - 1;
        }
        if *y2 < self.quadrants_per_side {
            return;
        }
        *y2 = self.quadrants_per_side - 1;
    }

    /// Writes the quadrants of that rectangle (x, then y) into `out`, at most `count` of them, and sets `count` to how many were written.
    pub fn get_quadrants_of_screen_rect<'a>(
        &'a self,
        rect: &GridRect<f32>,
        out: &mut [Option<&'a QuadGridQuadrant>],
        count: &mut i32,
    ) {
        let (mut x1, mut y1, mut x2, mut y2) = (0, 0, 0, 0);
        self.get_quadrant_bounds_of_screen_rect(rect, &mut x1, &mut y1, &mut x2, &mut y2);
        let mut k = 0i32;
        if x1 <= x2 {
            let mut x = x1;
            loop {
                let mut y = y1;
                while y <= y2 {
                    if k >= *count {
                        *count = k;
                        return;
                    }
                    out[k.wrap::<usize>()] = Some(&self.quadrants[x.wrap::<usize>()][y.wrap::<usize>()]);
                    k += 1;
                    y += 1;
                }
                let more = x < x2;
                x += 1;
                if !more {
                    break;
                }
            }
        }
        *count = k;
    }

    /// Sets the element's quadrant rectangle from `rect`, without clamping.
    pub fn set_grid_rect_for_element(&self, rect: &GridRect<f32>, e: &GridElementBase) {
        let inv = self.inv_quadrant_size;
        e.x1.set(grid_coord(rect.x1, inv));
        e.y1.set(grid_coord(rect.y1, inv));
        e.x2.set(grid_coord(rect.x2, inv));
        e.y2.set(grid_coord(rect.y2, inv));
    }

    /// Calls `f` on every element of quadrant (x, y) that the dynamic view visits (`is_dynamic_listed`), in list
    /// order, and returns how many there were. This is the same walk as scanning the quadrant's whole list and keeping
    /// those elements, but the other elements (the static scene, usually almost all of them) are not read at all: the
    /// quadrant keeps the positions of the listed ones, refreshed after flag changes.
    pub fn for_each_dynamic_element(&mut self, x: usize, y: usize, mut f: impl FnMut(&GridElementRef)) -> usize {
        self.drop_reclassified_lists();
        let epoch = self.dynamic_epoch;
        let q = &mut self.quadrants[x][y];
        q.refresh_dynamic(epoch);
        for &i in &q.dynamic {
            let e = &q.elements[i.wrap::<usize>()];
            debug_assert!(is_dynamic_listed(e.grid_element().flags()), "stale dynamic list in quadrant ({x}, {y})");
            f(e);
        }
        q.dynamic.len()
    }

    /// Drops the dynamic lists of the quadrants covered by elements whose class changed since the last call (all of
    /// them when the log no longer holds every change).
    fn drop_reclassified_lists(&mut self) {
        let n = self.quadrants_per_side;
        let quadrants = &mut self.quadrants;
        let seen = reclass_log::since(self.reclass_seen, |[x1, y1, x2, y2]| {
            for x in x1.max(0)..=x2.min(n - 1) {
                for y in y1.max(0)..=y2.min(n - 1) {
                    quadrants[x.wrap::<usize>()][y.wrap::<usize>()].dynamic_epoch = 0;
                }
            }
        });
        self.reclass_seen = seen.unwrap_or_else(|| {
            self.dynamic_epoch += 1;
            reclass_log::position()
        });
    }

    /// ORs `flags` into the quadrants of the element's clamped rectangle.
    pub fn set_quadrant_flags_for_element(&mut self, e: &GridElementBase, flags: u32) {
        let (x1, y1, x2, y2) = self.clamped(e);
        for x in x1..=x2 {
            for y in y1..=y2 {
                self.quadrants[x.wrap::<usize>()][y.wrap::<usize>()].flags |= flags.trunc::<u16>();
            }
        }
    }
}

impl Drop for QuadGrid {
    /// Removes all elements from the grid, then the quadrant storage is freed.
    fn drop(&mut self) {
        self.remove_all_elements();
    }
}

#[cfg(test)]
mod tests;
