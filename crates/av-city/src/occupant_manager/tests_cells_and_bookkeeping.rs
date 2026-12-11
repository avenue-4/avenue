//! Cell conversions, city size, and insert/remove/move bookkeeping of the occupant manager.
use super::*;
use av_testkit::FakePropertyHolder;
use std::cell::Cell;

/// An occupant fake: a bounding box that tests can change, the manager box and flags the manager stores, and a log of the messages and calls it received.
struct FOcc {
    ty: u32,
    bounds: Cell<([f32; 3], [f32; 3])>,
    flags: Cell<u32>,
    manager_box: Cell<Option<[u8; 4]>>,
    holder: Option<Rc<FakePropertyHolder>>,
    messages: RefCell<Vec<(u32, u32)>>,
    inits: Cell<u32>,
    shutdowns: Cell<u32>,
}

impl Object for FOcc {
    framework::interfaces! { FOcc { dyn av_api::OccupantInterface, dyn Object } }
}

impl FakeOccupantInterface for FOcc {
    fn init(&self) -> bool {
        self.inits.set(self.inits.get() + 1);
        true
    }
    fn shutdown(&self) -> bool {
        self.shutdowns.set(self.shutdowns.get() + 1);
        true
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        self.holder.clone().map(|h| h as Rc<dyn PropertyHolderInterface>)
    }
    fn get_type(&self) -> u32 {
        self.ty
    }
    fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
        let (lo, hi) = self.bounds.get();
        *out_min = lo;
        *out_max = hi;
    }
    fn get_occupant_manager_b_box(&self, out: &mut [u8; 4]) -> bool {
        match self.manager_box.get() {
            Some(b) => {
                *out = b;
                true
            }
            None => false,
        }
    }
    fn set_occupant_manager_b_box(&self, b: &[u8; 4]) {
        self.manager_box.set(Some(*b));
    }
    fn post_occupant_message(&self, message: u32, value: u32) {
        self.messages.borrow_mut().push((message, value));
    }
    fn set_flag(&self, bits: u32) {
        self.flags.set(self.flags.get() | bits);
    }
    fn clear_flag(&self, bits: u32) {
        self.flags.set(self.flags.get() & !bits);
    }
    fn is_flag_set(&self, bit: u32) -> bool {
        self.flags.get() & bit != 0
    }
}

fn occupant_with(ty: u32, mn: [f32; 3], mx: [f32; 3], holder: bool) -> Rc<FOcc> {
    Rc::new(FOcc {
        ty,
        bounds: Cell::new((mn, mx)),
        flags: Cell::new(0),
        manager_box: Cell::new(None),
        holder: holder.then(|| Rc::new(FakePropertyHolder::default())),
        messages: RefCell::new(Vec::new()),
        inits: Cell::new(0),
        shutdowns: Cell::new(0),
    })
}

/// An occupant of type `ty` inside world cell 64 (the cell that holds the world origin), 10 m wide.
fn in_cell_64(ty: u32) -> Rc<FOcc> {
    occupant_with(ty, [10.0, 0.0, 10.0], [20.0, 5.0, 20.0], true)
}

fn dynocc(o: &Rc<FOcc>) -> Rc<dyn OccupantInterface> {
    o.clone()
}

/// A manager for a 4096 m city, initialized, with an empty 192 x 192 grid.
fn manager() -> Rc<OccupantManager> {
    let m = OccupantManager::new();
    assert!(m.set_city_size(4096.0, 4096.0));
    assert!(m.init());
    m
}

fn insert(m: &OccupantManager, o: &Rc<FOcc>) -> bool {
    m.insert_occupant(Some(&dynocc(o)), 0x77)
}

fn world_cell(m: &OccupantManager, x: f32, z: f32) -> (i32, i32) {
    let (mut cx, mut cz) = (0, 0);
    m.position_to_world_cell(x, z, &mut cx, &mut cz);
    (cx, cz)
}

/// Behaviour: a cell is 64 m by 64 m. Why: the original returns the float 64.0 for both axes.
#[test]
fn cell_size_is_64_metres() {
    let m = manager();
    let (mut x, mut z) = (0.0f32, 0.0f32);
    m.get_occupant_manager_cell_sizes(&mut x, &mut z);
    assert_eq!((x, z), (64.0, 64.0));
}

/// Behaviour: the world grid is always 192 by 192 cells. Why: the original returns the constants whatever the city size.
#[test]
fn world_cell_count_is_192_whatever_the_city_size() {
    let m = OccupantManager::new();
    m.set_city_size(1024.0, 1024.0);
    let (mut x, mut z) = (0, 0);
    m.get_world_cell_count(&mut x, &mut z);
    assert_eq!((x, z), (192, 192));
}

/// Behaviour: a large city of 4096 m has 64 by 64 manager cells and the manager cell bounds run from 64 to 127. Why: the original divides the size by 64 and the bounds are the 64-cell margin plus the count minus one.
#[test]
fn large_city_has_64_manager_cells_and_bounds_64_to_127() {
    let m = manager();
    let (mut x, mut z) = (0, 0);
    m.get_occupant_manager_cell_count(&mut x, &mut z);
    assert_eq!((x, z), (64, 64));
    let (mut a, mut b, mut c, mut d) = (0, 0, 0, 0);
    m.get_occupant_manager_cell_bounds(&mut a, &mut b, &mut c, &mut d);
    assert_eq!((a, b, c, d), (64, 64, 127, 127));
}

/// Behaviour: a rectangular city of 2048 by 1024 m gets 32 by 16 manager cells and per-axis bounds. Why: each axis is divided on its own.
#[test]
fn rectangular_city_counts_each_axis_on_its_own() {
    let m = OccupantManager::new();
    assert!(m.set_city_size(2048.0, 1024.0));
    let (mut x, mut z) = (0, 0);
    m.get_occupant_manager_cell_count(&mut x, &mut z);
    assert_eq!((x, z), (32, 16));
    let (mut a, mut b, mut c, mut d) = (0, 0, 0, 0);
    m.get_occupant_manager_cell_bounds(&mut a, &mut b, &mut c, &mut d);
    assert_eq!((a, b, c, d), (64, 64, 95, 79));
}

/// Behaviour: the city size can no longer change once the manager is initialized. Why: the original refuses and keeps the old counts after Init.
#[test]
fn city_size_is_refused_after_init() {
    let m = manager();
    assert!(!m.set_city_size(1024.0, 1024.0));
    let (mut x, mut z) = (0, 0);
    m.get_occupant_manager_cell_count(&mut x, &mut z);
    assert_eq!((x, z), (64, 64));
}

/// Behaviour: world and manager cells differ by a fixed margin of 64, in both directions. Why: the original subtracts or adds 64 on each axis.
#[test]
fn manager_and_world_cells_differ_by_64() {
    let m = manager();
    let (mut x, mut z) = (0, 0);
    m.world_cell_to_occupant_manager_cell(70, 64, &mut x, &mut z);
    assert_eq!((x, z), (6, 0));
    m.world_cell_to_occupant_manager_cell(0, 10, &mut x, &mut z);
    assert_eq!((x, z), (-64, -54));
    m.occupant_manager_cell_to_world_cell(6, 0, &mut x, &mut z);
    assert_eq!((x, z), (70, 64));
}

/// Behaviour: a standard city cell maps to the world cell a quarter of its index (rounding toward zero) plus 64. Why: the original divides by 4 with signed division, so -3 stays in cell 64 and -4 falls to 63.
#[test]
fn standard_cell_to_world_cell_divides_toward_zero() {
    let m = manager();
    let (mut x, mut z) = (0, 0);
    m.standard_city_cell_to_world_cell(256, -3, &mut x, &mut z);
    assert_eq!((x, z), (128, 64));
    m.standard_city_cell_to_world_cell(3, -4, &mut x, &mut z);
    assert_eq!((x, z), (64, 63));
    m.standard_city_cell_to_world_cell(-8, 9, &mut x, &mut z);
    assert_eq!((x, z), (62, 66));
}

/// Behaviour: the world-to-standard conversion keeps the original's quirk: the x output is the second input times 4 minus 256 and the z output is its own old value times 4. Why: the original reads the first input never and shifts the z output in place.
#[test]
fn world_cell_to_standard_cell_keeps_the_original_quirk() {
    let m = manager();
    let (mut x, mut z) = (0, 5);
    m.world_cell_to_standard_city_cell(999, 100, &mut x, &mut z);
    assert_eq!((x, z), (144, 20));
}

/// Behaviour: a world cell's position is its index times 64 minus 4096. Why: the world is centred on the origin, cell 64 starting at 0.
#[test]
fn world_cell_to_position_is_cell_times_64_minus_4096() {
    let m = manager();
    let (mut x, mut z) = (0.0f32, 0.0f32);
    m.world_cell_to_position(64, 0, &mut x, &mut z);
    assert_eq!((x, z), (0.0, -4096.0));
    m.world_cell_to_position(192, 65, &mut x, &mut z);
    assert_eq!((x, z), (8192.0, 64.0));
}

/// Behaviour: positions map to the world cell that holds them, with a point just below a cell edge still counted in the cell above it. Why: the original rounds (p + 4096) / 64 - 0.499, so the edge moves to 0.064 m before the multiple of 64.
#[test]
fn position_to_world_cell_rounds_with_a_small_bias() {
    let m = manager();
    assert_eq!(world_cell(&m, 0.0, 0.0), (64, 64));
    assert_eq!(world_cell(&m, -0.05, 63.9), (64, 64));
    assert_eq!(world_cell(&m, -0.1, 64.0), (63, 65));
    assert_eq!(world_cell(&m, -4096.0, 4000.0), (0, 126));
}

/// Behaviour: a point past the city corners gives cells outside 0..191 instead of being clamped. Why: the original does
/// no clamping in the conversion, callers clamp: (-5000 + 4096) / 64 - 0.499 rounds to -15, (9000 + 4096) / 64 - 0.499
/// rounds to 204.
#[test]
fn position_to_world_cell_does_not_clamp() {
    let m = manager();
    assert_eq!(world_cell(&m, -5000.0, 9000.0), (-15, 204));
}

/// Behaviour: manager cells convert to a position as index times 64 and positions back with the same small bias, rounding to the nearest cell. Why: the original uses no 4096 offset for manager cells.
#[test]
fn manager_cell_and_position_conversions() {
    let m = manager();
    let (mut x, mut z) = (0.0f32, 0.0f32);
    m.occupant_manager_cell_to_position(3, -1, &mut x, &mut z);
    assert_eq!((x, z), (192.0, -64.0));
    let (mut cx, mut cz) = (0, 0);
    m.position_to_occupant_manager_cell(0.0, 64.0, &mut cx, &mut cz);
    assert_eq!((cx, cz), (0, 1));
    m.position_to_occupant_manager_cell(32.0, 31.0, &mut cx, &mut cz);
    assert_eq!((cx, cz), (0, 0));
    m.position_to_occupant_manager_cell(-64.0, 200.0, &mut cx, &mut cz);
    assert_eq!((cx, cz), (-1, 3));
}

/// Behaviour: a standard city cell is 16 m wide and starts at index times 16. Why: the original shifts the cell left by 4.
#[test]
fn standard_cell_to_position_is_cell_times_16() {
    let m = manager();
    let (mut x, mut z) = (0.0f32, 0.0f32);
    m.standard_city_cell_to_position(5, -2, &mut x, &mut z);
    assert_eq!((x, z), (80.0, -32.0));
}

/// Behaviour: a position maps to the standard cell that starts at or below it, with cell edges (multiples of 16) belonging to the cell they start. Why: the original rounds (p / 16 - 0.5) and takes the next cell when the position sits exactly on its edge.
#[test]
fn position_to_standard_cell_edges_belong_to_the_cell_they_start() {
    let m = manager();
    let cell = |p: f32| {
        let (mut x, mut z) = (0, 0);
        m.position_to_standard_city_cell(p, p, &mut x, &mut z);
        assert_eq!(x, z);
        x
    };
    assert_eq!(cell(0.0), 0);
    assert_eq!(cell(15.0), 0);
    assert_eq!(cell(16.0), 1);
    assert_eq!(cell(17.0), 1);
    assert_eq!(cell(24.0), 1);
    assert_eq!(cell(31.9), 1);
    assert_eq!(cell(32.0), 2);
    assert_eq!(cell(48.0), 3);
    assert_eq!(cell(-16.0), -1);
}

/// Behaviour: cells outside the grid, including negative ones, are empty; so is a fresh grid. Why: the original returns true for coordinates outside 0..191 and for a missing list.
#[test]
fn cell_is_empty_outside_the_grid_and_on_a_fresh_grid() {
    let m = manager();
    assert!(m.is_cell_empty(0, 0));
    assert!(m.is_cell_empty(64, 64));
    assert!(m.is_cell_empty(-1, 5));
    assert!(m.is_cell_empty(5, -1));
    assert!(m.is_cell_empty(192, 0));
    assert!(m.is_cell_empty(0, 5000));
}

/// Behaviour: init is idempotent and builds the 192 x 192 grid once. Why: the original does nothing the second time and always returns true.
#[test]
fn init_twice_keeps_the_grid() {
    let m = manager();
    let o = in_cell_64(1);
    assert!(insert(&m, &o));
    assert!(m.init());
    assert!(!m.is_cell_empty(64, 64));
    let st = m.st.borrow();
    assert_eq!(st.grid.len(), WORLD_CELLS);
    assert!(st.grid.iter().all(|c| c.len() == WORLD_CELLS));
}

/// Behaviour: inserting an occupant that fits one cell puts it in that cell only, stores the cell box, flags it in the manager and posts the insert message with the caller's value. Why: the original saves the box through the occupant, sets flag 1 and posts the message.
#[test]
fn insert_single_cell_occupant() {
    let m = manager();
    let o = in_cell_64(1);
    assert!(insert(&m, &o));
    assert_eq!(o.manager_box.get(), Some([64, 64, 64, 64]));
    assert!(OccupantInterface::is_flag_set(&*o, 1));
    assert_eq!(*o.messages.borrow(), vec![(MSG_OCCUPANT_INSERTED, 0x77)]);
    assert!(!m.is_cell_empty(64, 64));
    assert!(m.is_cell_empty(65, 64));
    assert!(m.is_cell_empty(64, 63));
    let entries = m.st.borrow().cell_entries(64, 64);
    assert_eq!(entries.len(), 1);
    assert!(entries[0].single);
}

/// Behaviour: the occupant is initialized once on insert. Why: the original calls Init under the lock before computing the box.
#[test]
fn insert_initializes_the_occupant_once() {
    let m = manager();
    let o = in_cell_64(1);
    insert(&m, &o);
    assert_eq!(o.inits.get(), 1);
}

/// Behaviour: a wide occupant is listed in every cell its box covers and none of the entries is marked single. Why: the original shrinks a box wider than 1 m by 0.1 m on each side, converts both corners and pushes the occupant in each cell between them.
#[test]
fn insert_multi_cell_occupant_covers_the_box() {
    let m = manager();
    let o = occupant_with(2, [-50.0, 0.0, 10.0], [80.0, 5.0, 20.0], true);
    assert!(insert(&m, &o));
    assert_eq!(o.manager_box.get(), Some([63, 64, 65, 64]));
    for x in 63..=65 {
        assert!(!m.is_cell_empty(x, 64), "cell {x}");
        assert!(!m.st.borrow().cell_entries(x.wrap::<usize>(), 64)[0].single);
    }
    assert!(m.is_cell_empty(62, 64));
    assert!(m.is_cell_empty(66, 64));
}

/// Behaviour: the 0.1 m shrink keeps an occupant that barely crosses a cell edge out of the next cell. Why: the box shrinks before the corners are converted, so a far corner 0.03 m past 128 m is still counted in cell 65, not 66.
#[test]
fn insert_shrinks_the_box_before_converting() {
    let m = manager();
    let o = occupant_with(2, [0.0, 0.0, 10.0], [128.03, 5.0, 20.0], true);
    assert!(insert(&m, &o));
    assert_eq!(o.manager_box.get(), Some([64, 64, 65, 64]));
}

/// Behaviour: the most recently inserted occupant comes first in a cell's list. Why: the original pushes at the front.
#[test]
fn insert_pushes_at_the_front_of_the_cell() {
    let m = manager();
    let (a, b) = (in_cell_64(1), in_cell_64(2));
    insert(&m, &a);
    insert(&m, &b);
    let entries = m.st.borrow().cell_entries(64, 64);
    assert_eq!(entries.len(), 2);
    assert!(same(&entries[0].occ, &dynocc(&b)));
    assert!(same(&entries[1].occ, &dynocc(&a)));
}

/// Behaviour: inserting the same occupant twice is refused the second time, with no second message and one list entry. Why: the original refuses an occupant that already carries flag 1.
#[test]
fn insert_twice_is_refused() {
    let m = manager();
    let o = in_cell_64(1);
    assert!(insert(&m, &o));
    assert!(!insert(&m, &o));
    assert_eq!(o.messages.borrow().len(), 1);
    assert_eq!(m.st.borrow().cell_entries(64, 64).len(), 1);
}

/// Behaviour: a missing occupant cannot be inserted. Why: the original returns false for a null pointer.
#[test]
fn insert_null_occupant_is_refused() {
    let m = manager();
    assert!(!m.insert_occupant(None, 0));
}

/// Behaviour: an occupant without a property holder is not inserted, not flagged and not listed. Why: the original cannot store its manager box without a holder and gives up after initializing it.
#[test]
fn insert_without_property_holder_is_refused() {
    let m = manager();
    let o = occupant_with(1, [10.0, 0.0, 10.0], [20.0, 5.0, 20.0], false);
    assert!(!insert(&m, &o));
    assert!(!OccupantInterface::is_flag_set(&*o, 1));
    assert!(o.messages.borrow().is_empty());
    assert!(m.is_cell_empty(64, 64));
}

/// Behaviour: removing an occupant empties its cells (the list is freed), clears the flag and posts the remove message with the caller's value, without shutting it down unless asked. Why: the original removes it from each cell of its stored box, posts the message and clears flag 1.
#[test]
fn remove_occupant_frees_the_cell_and_posts_the_message() {
    let m = manager();
    let o = in_cell_64(1);
    insert(&m, &o);
    assert!(m.remove_occupant(Some(&dynocc(&o)), false, 0x55));
    assert!(m.is_cell_empty(64, 64));
    assert!(m.st.borrow().grid[64][64].is_none());
    assert!(!OccupantInterface::is_flag_set(&*o, 1));
    assert_eq!(o.messages.borrow()[1], (MSG_OCCUPANT_REMOVED, 0x55));
    assert_eq!(o.shutdowns.get(), 0);
}

/// Behaviour: removing with the destroy flag shuts the occupant down. Why: the original calls Shutdown when its third argument is set.
#[test]
fn remove_occupant_with_destroy_shuts_it_down() {
    let m = manager();
    let o = in_cell_64(1);
    insert(&m, &o);
    assert!(m.remove_occupant(Some(&dynocc(&o)), true, 0));
    assert_eq!(o.shutdowns.get(), 1);
}

/// Behaviour: removing a multi-cell occupant empties all its cells and leaves a neighbour in the shared cell. Why: the original removes the first entry of that occupant from each cell of the box and frees only lists that become empty.
#[test]
fn remove_multi_cell_keeps_other_occupants() {
    let m = manager();
    let wide = occupant_with(2, [-50.0, 0.0, 10.0], [80.0, 5.0, 20.0], true);
    let small = in_cell_64(1);
    insert(&m, &small);
    insert(&m, &wide);
    assert!(m.remove_occupant(Some(&dynocc(&wide)), false, 0));
    assert!(m.is_cell_empty(63, 64));
    assert!(m.is_cell_empty(65, 64));
    let entries = m.st.borrow().cell_entries(64, 64);
    assert_eq!(entries.len(), 1);
    assert!(same(&entries[0].occ, &dynocc(&small)));
}

/// Behaviour: removing a missing or never-inserted occupant reports false and posts nothing. Why: the original only removes occupants carrying flag 1.
#[test]
fn remove_unknown_occupant_reports_false() {
    let m = manager();
    assert!(!m.remove_occupant(None, false, 0));
    let o = in_cell_64(1);
    assert!(!m.remove_occupant(Some(&dynocc(&o)), false, 0));
    assert!(o.messages.borrow().is_empty());
}

/// Behaviour: removing every occupant (no filter) empties the grid, clears all flags and posts one remove message per occupant. Why: the original collects every entry, removes each from its cells and posts the message after unlocking.
#[test]
fn remove_all_occupants_empties_the_grid() {
    let m = manager();
    let wide = occupant_with(2, [-50.0, 0.0, 10.0], [80.0, 5.0, 20.0], true);
    let small = in_cell_64(1);
    insert(&m, &small);
    insert(&m, &wide);
    assert!(m.remove_occupants_filter(None, true, 9));
    for x in 60..70 {
        assert!(m.is_cell_empty(x, 64));
    }
    for o in [&small, &wide] {
        assert!(!OccupantInterface::is_flag_set(&**o, 1));
        assert_eq!(o.messages.borrow().iter().filter(|e| **e == (MSG_OCCUPANT_REMOVED, 9)).count(), 1);
        assert_eq!(o.shutdowns.get(), 1);
    }
}

/// Behaviour: removing by type leaves other types in place. Why: the original keeps only the entries the type filter includes.
#[test]
fn remove_occupants_by_type_leaves_other_types() {
    let m = manager();
    let (a, b) = (in_cell_64(7), in_cell_64(9));
    insert(&m, &a);
    insert(&m, &b);
    assert!(m.remove_occupants(7, false, 0));
    assert!(!OccupantInterface::is_flag_set(&*a, 1));
    assert!(OccupantInterface::is_flag_set(&*b, 1));
    let entries = m.st.borrow().cell_entries(64, 64);
    assert_eq!(entries.len(), 1);
    assert!(same(&entries[0].occ, &dynocc(&b)));
}

/// Behaviour: moving an occupant to another cell updates its stored box, leaves the old cell, enters the new one and posts the move message. Why: the original recomputes the box, takes the occupant out of cells outside the new box and pushes it in cells outside the old box.
#[test]
fn move_occupant_changes_cells() {
    let m = manager();
    let o = in_cell_64(1);
    insert(&m, &o);
    o.bounds.set(([100.0, 0.0, 10.0], [110.0, 5.0, 20.0]));
    assert!(m.move_occupant(Some(&dynocc(&o)), true));
    assert_eq!(o.manager_box.get(), Some([65, 64, 65, 64]));
    assert!(m.is_cell_empty(64, 64));
    assert!(!m.is_cell_empty(65, 64));
    assert_eq!(o.messages.borrow().last(), Some(&(MSG_OCCUPANT_MOVED, 0)));
}

/// Behaviour: moving without asking for the message posts nothing. Why: the original posts the move message only when its flag is set.
#[test]
fn move_occupant_without_message() {
    let m = manager();
    let o = in_cell_64(1);
    insert(&m, &o);
    o.bounds.set(([100.0, 0.0, 10.0], [110.0, 5.0, 20.0]));
    assert!(m.move_occupant(Some(&dynocc(&o)), false));
    assert_eq!(o.messages.borrow().len(), 1);
}

/// Behaviour: moving within the same cell changes nothing and still succeeds. Why: the original returns true as soon as the old and new boxes are equal.
#[test]
fn move_within_the_same_cell_is_a_no_op() {
    let m = manager();
    let o = in_cell_64(1);
    insert(&m, &o);
    o.bounds.set(([12.0, 0.0, 12.0], [22.0, 5.0, 22.0]));
    assert!(m.move_occupant(Some(&dynocc(&o)), false));
    assert_eq!(m.st.borrow().cell_entries(64, 64).len(), 1);
    assert!(m.is_cell_empty(65, 64));
}

/// Behaviour: growing from one cell to two keeps the old cell, adds the new one and clears the single-cell mark on both entries. Why: the original updates the mark on the overlap when it changes and gives new entries the new mark.
#[test]
fn move_growing_to_two_cells_updates_the_single_mark() {
    let m = manager();
    let o = in_cell_64(1);
    insert(&m, &o);
    o.bounds.set(([10.0, 0.0, 10.0], [100.0, 5.0, 20.0]));
    assert!(m.move_occupant(Some(&dynocc(&o)), false));
    assert_eq!(o.manager_box.get(), Some([64, 64, 65, 64]));
    for x in [64usize, 65] {
        let e = m.st.borrow().cell_entries(x, 64);
        assert_eq!(e.len(), 1, "cell {x}");
        assert!(!e[0].single, "cell {x}");
    }
}

/// Behaviour: moving an occupant that is not in the manager is refused. Why: the original checks flag 1 first.
#[test]
fn move_unregistered_occupant_is_refused() {
    let m = manager();
    let o = in_cell_64(1);
    assert!(!m.move_occupant(Some(&dynocc(&o)), true));
    assert!(!m.move_occupant(None, true));
    assert!(o.messages.borrow().is_empty());
}

/// Behaviour: shutting the manager down removes every occupant, shuts them down and lets the city size be set again. Why: the original removes all occupants with the shutdown flag, drops its filter and clears the initialized flag.
#[test]
fn shutdown_removes_everything_and_reopens_city_size() {
    let m = manager();
    let o = in_cell_64(1);
    insert(&m, &o);
    assert!(m.shutdown());
    assert!(!OccupantInterface::is_flag_set(&*o, 1));
    assert_eq!(o.shutdowns.get(), 1);
    assert!(m.is_cell_empty(64, 64));
    assert!(m.set_city_size(2048.0, 2048.0));
}

/// Behaviour: releasing an occupant list empties it. Why: the original drops the reference it took on each occupant.
#[test]
fn release_occupant_list_empties_the_list() {
    let m = manager();
    let o = in_cell_64(1);
    let mut list = vec![dynocc(&o)];
    m.release_occupant_list(&mut list);
    assert!(list.is_empty());
}

/// Behaviour: the pipe-burst disaster's first-occupant lookup with its clicked world position (3100 m) used as a
/// standard city cell index, or with a negative one, answers no occupant instead of panicking; a cell inside the map
/// still answers its occupant. Why: the original's pipe-burst `AttemptDisasterStart(int, int)` hands the world
/// position on as a cell index, so `GetFirstOccupantByStandardCityCell` reads past its 192 x 192 grid and the game
/// dies (SIGSEGV); the port reads such a cell as empty (B0398, an always-on crash guard: only the crash changes).
#[test]
fn b0398_a_cell_off_the_grid_has_no_first_occupant() {
    let m = manager();
    let o = occupant_with(0x77, [160.0, 0.0, 160.0], [176.0, 10.0, 176.0], true);
    assert!(insert(&m, &o));
    let first = |x: i32, z: i32| {
        let mut out = None;
        let found = m.get_first_occupant_by_standard_city_cell_filter(&mut out, x, z, None);
        (found, out.is_some())
    };
    assert_eq!(first(10, 10), (true, true));
    assert_eq!(first(3100, 3100), (false, false));
    assert_eq!(first(3100, 10), (false, false));
    assert_eq!(first(-5, 10), (false, false));
}

/// A manager for a giant 8192 m city, initialized.
fn giant_manager() -> Rc<OccupantManager> {
    let m = OccupantManager::new();
    assert!(m.set_city_size(8192.0, 8192.0));
    assert!(m.init());
    m
}

/// Behaviour: a city wider than 256 cells has a world grid of 256 by 256 cells, and 256 cells or fewer keep 192.
/// Why: 64 cells of margin on both sides of the 128 cells of an 8192 m city.
#[test]
fn large_city_has_a_256_cell_world_grid() {
    let m = giant_manager();
    let (mut x, mut z) = (0, 0);
    m.get_world_cell_count(&mut x, &mut z);
    assert_eq!((x, z), (256, 256));
    assert_eq!((m.st.borrow().grid.len(), m.st.borrow().grid[0].len()), (256, 256));
    let v = manager();
    v.get_world_cell_count(&mut x, &mut z);
    assert_eq!((x, z), (192, 192));
    assert_eq!(v.st.borrow().grid.len(), 192);
}

/// Behaviour: an occupant at x = 8190 m of a giant city is stored in its world cell and is found there again.
/// Why: in a 192-cell grid that cell would sit at the very end and anything past it be clamped away.
#[test]
fn occupant_at_8190_m_is_found_in_a_large_city() {
    let m = giant_manager();
    let o = occupant_with(0x10, [8180.0, 0.0, 8180.0], [8190.0, 5.0, 8190.0], true);
    assert!(insert(&m, &o));
    let (cx, cz) = world_cell(&m, 8185.0, 8185.0);
    assert_eq!((cx, cz), (191, 191));
    let mut found = Vec::new();
    assert!(m.get_occupants_by_b_box_filter(
        &mut found,
        Some(&[8170.0, 0.0, 8170.0]),
        Some(&[8192.0, 8.0, 8192.0]),
        None,
        u32::MAX
    ));
    assert_eq!(found.len(), 1);
    assert!(Rc::ptr_eq(&found[0], &dynocc(&o)));
    // A point past the city still maps inside the 256-cell grid.
    assert!(m.is_cell_empty(255, 255));
    assert!(m.st.borrow().grid[255][255].is_none());
}
