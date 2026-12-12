//! The demolition manager: occupant queries for a lot or a rectangle, saved state, tunables read from the
//! shipped exemplars, and the cell region helpers.
use super::tests_support::*;
use super::*;
use av_testkit::{Dat, FakeOccupantManager, FakeValue, RamSegment, World};

const SAVE_TYPE: u32 = 0xe4fd_a3d4;

fn types(list: &[Rc<dyn OccupantInterface>]) -> Vec<u32> {
    list.iter().map(|o| o.get_type()).collect()
}

/// Behaviour: the demolishable occupants of a lot are the lot's occupants minus those the demolition filter refuses, in the lot's order.
/// Why: the original asks the lot for its occupants and erases each one the filter rejects.
#[test]
fn lot_occupants_keep_the_accepted_ones_in_order() {
    let d = demolition_with_filter();
    let lot = Lot(vec![
        Occ::new(K_TYPE_BUILDING).rc(),
        Occ::new(UNKNOWN_TYPE).rc(),
        Occ::new(K_TYPE_FLORA).rc(),
        Occ::new(K_TYPE_096E763C).rc(),
    ]);
    let mut out = Vec::new();
    d.get_demolishable_lot_occupants(&lot, &mut out);
    assert_eq!(types(&out), vec![K_TYPE_BUILDING, K_TYPE_FLORA, K_TYPE_096E763C]);
}

/// Behaviour: a lot with no occupants gives an empty list.
/// Why: nothing is asked of the filter and nothing is added.
#[test]
fn an_empty_lot_gives_an_empty_list() {
    let d = demolition_with_filter();
    let mut out = Vec::new();
    d.get_demolishable_lot_occupants(&Lot(Vec::new()), &mut out);
    assert!(out.is_empty());
}

/// Behaviour: when every occupant of the lot is refused the list ends up empty.
/// Why: each refused occupant is erased from the list the lot filled.
#[test]
fn a_lot_of_refused_occupants_gives_an_empty_list() {
    let d = demolition_with_filter();
    let lot = Lot(vec![Occ::new(UNKNOWN_TYPE).rc(), Occ::new(0x497f_6d9d).rc()]);
    let mut out = Vec::new();
    d.get_demolishable_lot_occupants(&lot, &mut out);
    assert!(out.is_empty());
}

/// Behaviour: occupants from a lot are appended after what the list already held, and the earlier entries are filtered too.
/// Why: the original runs its erase loop over the whole list the caller passed in.
#[test]
fn lot_occupants_are_filtered_over_the_whole_list() {
    let d = demolition_with_filter();
    let mut out: Vec<Rc<dyn OccupantInterface>> = vec![Occ::new(UNKNOWN_TYPE).rc(), Occ::new(K_TYPE_PROP).rc()];
    d.get_demolishable_lot_occupants(&Lot(vec![Occ::new(K_TYPE_BUILDING).rc()]), &mut out);
    assert_eq!(types(&out), vec![K_TYPE_PROP, K_TYPE_BUILDING]);
}

fn rect_setup(occupants: Vec<Rc<Occ>>) -> Rc<Demolition> {
    let d = demolition_with_filter();
    *d.city.borrow_mut() = Some(Rc::new(City));
    let om = FakeOccupantManager::new();
    for o in occupants {
        om.seed(dynocc(&o));
    }
    *d.occupant_manager.borrow_mut() = Some(om.rc());
    d
}

/// Behaviour: a rectangle query returns the demolishable occupants standing in its cells and leaves out those in other cells.
/// Why: the original hands the cell range to the occupant manager together with its demolition filter.
#[test]
fn a_rectangle_query_returns_the_occupants_in_its_cells() {
    let inside = Occ::at_cell(K_TYPE_BUILDING, 2, 3).rc();
    let outside = Occ::at_cell(K_TYPE_BUILDING, 9, 9).rc();
    let d = rect_setup(vec![inside.clone(), outside]);
    let mut out = Vec::new();
    d.get_demolishable_rect_occupants(&GridRect { x1: 1, y1: 1, x2: 4, y2: 4 }, &mut out);
    assert_eq!(out.len(), 1);
    assert!(Rc::ptr_eq(&out[0], &dynocc(&inside)));
}

/// Behaviour: a refused type inside the rectangle is left out.
/// Why: the demolition filter runs on every occupant the manager finds.
#[test]
fn a_rectangle_query_applies_the_type_rules() {
    let d = rect_setup(vec![Occ::at_cell(UNKNOWN_TYPE, 2, 2).rc(), Occ::at_cell(K_TYPE_PROP, 2, 2).rc()]);
    let mut out = Vec::new();
    d.get_demolishable_rect_occupants(&GridRect { x1: 0, y1: 0, x2: 5, y2: 5 }, &mut out);
    assert_eq!(types(&out), vec![K_TYPE_PROP]);
}

/// Behaviour: an occupant whose cells touch the rectangle but whose position lies outside the rectangle's world bounds is left out.
/// Why: the original turns on the filter's bounds, from the first cell's corner to the corner past the last cell, while it queries.
#[test]
fn a_rectangle_query_also_tests_the_world_position() {
    let big = Occ::at_cell(K_TYPE_BUILDING, 2, 2).rc();
    big.cells.set(GridRect { x1: 2, y1: 2, x2: 8, y2: 8 });
    big.position.set([200.0, 0.0, 200.0]);
    let d = rect_setup(vec![big]);
    let mut out = Vec::new();
    d.get_demolishable_rect_occupants(&GridRect { x1: 0, y1: 0, x2: 4, y2: 4 }, &mut out);
    assert!(out.is_empty());
}

/// Behaviour: the world bounds reach the far edge of the last cell, so an occupant on that edge is included.
/// Why: the original converts the corner of cell (x2 + 1, y2 + 1), which is the far edge of cell (x2, y2).
#[test]
fn a_rectangle_query_includes_the_far_edge_of_the_last_cell() {
    let o = Occ::at_cell(K_TYPE_BUILDING, 4, 4).rc();
    o.position.set([80.0, 0.0, 80.0]);
    let d = rect_setup(vec![o]);
    let mut out = Vec::new();
    d.get_demolishable_rect_occupants(&GridRect { x1: 0, y1: 0, x2: 4, y2: 4 }, &mut out);
    assert_eq!(out.len(), 1);
}

/// Behaviour: after the query the filter's bounds switch is off again and the bounds are the rectangle's corners in metres.
/// Why: the original switches the bounds on only for the duration of the query.
#[test]
fn a_rectangle_query_switches_the_bounds_off_afterwards() {
    let d = rect_setup(Vec::new());
    let mut out = Vec::new();
    d.get_demolishable_rect_occupants(&GridRect { x1: 1, y1: 2, x2: 3, y2: 4 }, &mut out);
    let f = d.filter();
    let inner = f.inner.borrow();
    assert!(!inner.use_bounds);
    assert_eq!(inner.bounds, [16.0, 32.0, 64.0, 80.0]);
}

/// Behaviour: an empty city gives an empty list.
/// Why: no occupant means nothing to demolish.
#[test]
fn a_rectangle_query_on_an_empty_city_is_empty() {
    let d = rect_setup(Vec::new());
    let mut out = Vec::new();
    d.get_demolishable_rect_occupants(&GridRect { x1: 0, y1: 0, x2: 0, y2: 0 }, &mut out);
    assert!(out.is_empty());
}

/// Behaviour: saving the demolition manager writes a record and loading it back succeeds.
/// Why: the original saves a single 16-bit version number, 1, and accepts it on load.
#[test]
fn the_state_round_trips() {
    let seg = RamSegment::new();
    let d = Demolition::new();
    assert!(seg.write(&*d, SAVE_TYPE, 0, 0));
    assert_eq!(seg.record(SAVE_TYPE, 0, 0).map(|b| b.len()), Some(2));
    assert!(seg.read(&*d, SAVE_TYPE, 0, 0));
}

/// Behaviour: the saved record holds the version 1 as a 16-bit value.
/// Why: the original writes the constant 1 with the stream's 16-bit setter.
#[test]
fn the_saved_version_is_one() {
    let seg = RamSegment::new();
    let d = Demolition::new();
    assert!(seg.write(&*d, SAVE_TYPE, 0, 0));
    let bytes = seg.record(SAVE_TYPE, 0, 0).unwrap();
    assert_eq!(u16::from_le_bytes([bytes[0], bytes[1]]), 1);
}

/// Behaviour: loading a record with a version other than 1 fails.
/// Why: the original returns false unless the version it reads is exactly 1.
#[test]
fn another_version_is_refused() {
    let seg = RamSegment::new();
    let d = Demolition::new();
    for v in [0u16, 2, 0x100] {
        seg.set_record(SAVE_TYPE, 0, 0, v.to_le_bytes().to_vec());
        assert!(!seg.read(&*d, SAVE_TYPE, 0, 0), "version {v}");
    }
}

/// Behaviour: loading a record that is empty or cut short fails.
/// Why: the stream reports an error and the version never reads as 1.
#[test]
fn a_truncated_record_is_refused() {
    let seg = RamSegment::new();
    let d = Demolition::new();
    seg.set_record(SAVE_TYPE, 0, 0, Vec::new());
    assert!(!seg.read(&*d, SAVE_TYPE, 0, 0));
    seg.set_record(SAVE_TYPE, 0, 0, vec![1]);
    assert!(!seg.read(&*d, SAVE_TYPE, 0, 0));
}

/// Behaviour: loading a record that does not exist fails.
/// Why: there is no stream to read the version from.
#[test]
fn a_missing_record_is_refused() {
    let seg = RamSegment::new();
    let d = Demolition::new();
    assert!(!seg.read(&*d, SAVE_TYPE, 0, 0));
}

/// A resource exemplar double that serves one property holder.
struct Ex(Rc<av_testkit::FakePropertyHolder>);
impl Object for Ex {
    framework::interfaces! { Ex { dyn ResExemplarInterface, dyn Object } }
}
impl FakeResExemplarInterface for Ex {
    fn as_isc_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.0.clone())
    }
}

fn exemplar(values: &[(u32, u32)]) -> Rc<dyn Object> {
    let holder = Rc::new(av_testkit::FakePropertyHolder::default());
    for (id, v) in values {
        holder.set(*id, FakeValue::Uint32(*v));
    }
    Rc::new(Ex(holder))
}

fn set_tunables(cost: u32, mm_model: u32, sm_model: u32, mm_group: u32, sm_group: u32) {
    K_COST_TO_DEMOLISH_DESTROYED_LOT_TILE.with(|c| c.set(cost));
    K_MEDIUM_LARGE_MODEL_THRESHOLD.with(|c| c.set(mm_model));
    K_SMALL_MEDIUM_MODEL_THRESHOLD.with(|c| c.set(sm_model));
    K_MEDIUM_LARGE_GROUP_THRESHOLD.with(|c| c.set(mm_group));
    K_SMALL_MEDIUM_GROUP_THRESHOLD.with(|c| c.set(sm_group));
}

fn tunables() -> [u32; 5] {
    [
        K_COST_TO_DEMOLISH_DESTROYED_LOT_TILE.with(Cell::get),
        K_MEDIUM_LARGE_MODEL_THRESHOLD.with(Cell::get),
        K_SMALL_MEDIUM_MODEL_THRESHOLD.with(Cell::get),
        K_MEDIUM_LARGE_GROUP_THRESHOLD.with(Cell::get),
        K_SMALL_MEDIUM_GROUP_THRESHOLD.with(Cell::get),
    ]
}

/// Builds a World whose exemplar resources are doubles: the thresholds exemplar holds `thresholds`, the cost exemplar holds `costs`.
/// None when the shipped data is not installed (the test then skips, like every real-data test).
fn world_with(thresholds: Vec<(u32, u32)>, costs: Vec<(u32, u32)>) -> Option<World> {
    if !Dat::Game.installed() {
        return None;
    }
    let w = World::builder()
        .resources(Dat::Game)
        .resource_factory(KEY_MODEL_THRESHOLDS.0, move |key, _| {
            if key.instance_id == KEY_MODEL_THRESHOLDS.2 {
                Some(exemplar(&thresholds))
            } else if key.instance_id == KEY_DEMOLISH_COSTS.2 {
                Some(exemplar(&costs))
            } else {
                None
            }
        })
        .build();
    let have = |k: (u32, u32, u32)| w.resource(k.0, k.1, k.2).is_some();
    assert!(
        have(KEY_MODEL_THRESHOLDS) && have(KEY_DEMOLISH_COSTS),
        "needs the game data: the demolition exemplars are not in the shipped data"
    );
    Some(w)
}

/// Behaviour: reading the properties loads the four size thresholds and the cost per destroyed lot tile from the two exemplars.
/// Why: the original reads properties 0x6a8a09d2 to 0x6a8a09d5 from the thresholds exemplar and 0x2ab845e7 from the cost exemplar into its tunables.
#[test]
fn read_properties_loads_every_tunable() {
    let thresholds = vec![
        (PROP_SMALL_MEDIUM_MODEL_THRESHOLD, 11),
        (PROP_MEDIUM_LARGE_MODEL_THRESHOLD, 22),
        (PROP_SMALL_MEDIUM_GROUP_THRESHOLD, 33),
        (PROP_MEDIUM_LARGE_GROUP_THRESHOLD, 44),
    ];
    let Some(_w) = world_with(thresholds, vec![(PROP_COST_TO_DEMOLISH_DESTROYED_LOT_TILE, 9)]) else { return };
    set_tunables(0, 0, 0, 0, 0);
    Demolition::new().read_properties();
    assert_eq!(tunables(), [9, 22, 11, 44, 33]);
}

/// Behaviour: a property missing from its exemplar leaves that tunable as it was.
/// Why: the original's property read only overwrites the tunable when it finds the property.
#[test]
fn a_missing_property_keeps_the_old_value() {
    let thresholds = vec![(PROP_SMALL_MEDIUM_MODEL_THRESHOLD, 11)];
    let Some(_w) = world_with(thresholds, Vec::new()) else { return };
    set_tunables(3, 128, 64, 100, 20);
    Demolition::new().read_properties();
    assert_eq!(tunables(), [3, 128, 11, 100, 20]);
}

/// Behaviour: with no resources at all the tunables keep their values.
/// Why: the original skips each exemplar it cannot get.
#[test]
fn read_properties_without_resources_changes_nothing() {
    let _w = World::builder().no_resources().build();
    set_tunables(5, 6, 7, 8, 9);
    Demolition::new().read_properties();
    assert_eq!(tunables(), [5, 6, 7, 8, 9]);
}

/// Behaviour: a cell region over an area has one row per column and enough 32-bit words per row for one bit per cell row, all filled with the requested value.
/// Why: the lot demolition marks cells as bits, 32 rows to a word.
#[test]
fn a_cell_region_sizes_itself_from_its_rectangle() {
    let r = new_cell_region(GridRect { x1: 3, y1: 5, x2: 6, y2: 5 }, 0xffff_ffff);
    assert_eq!((r.width, r.height, r.row_word_count), (4, 1, 1));
    assert_eq!(r.rows.len(), 4);
    assert!(r.rows.iter().all(|row| row == &vec![0xffff_ffff]));
}

/// Behaviour: the words per row round up: 32 rows need one word, 33 need two, 64 need two, 65 need three.
/// Why: each word holds 32 bits.
#[test]
fn a_cell_region_rounds_its_words_up() {
    for (rows, words) in [(1, 1), (31, 1), (32, 1), (33, 2), (64, 2), (65, 3)] {
        let r = new_cell_region(GridRect { x1: 0, y1: 0, x2: 0, y2: rows - 1 }, 0);
        assert_eq!(r.row_word_count, words, "{rows} rows");
        assert_eq!(r.rows[0].len(), usize::try_from(words).unwrap());
    }
}

/// Behaviour: a cell region keeps the rectangle it covers.
/// Why: the cells are addressed relative to its first corner.
#[test]
fn a_cell_region_keeps_its_bounds() {
    let r = new_cell_region(GridRect { x1: -2, y1: 4, x2: 1, y2: 9 }, 0);
    assert_eq!((r.bounds.x1, r.bounds.y1, r.bounds.x2, r.bounds.y2), (-2, 4, 1, 9));
    assert_eq!((r.width, r.height), (4, 6));
}

/// Behaviour: the union of two rectangles covers both.
/// Why: the lot demolition builds one region around every lot it clears.
#[test]
fn the_union_covers_both_rectangles() {
    let u = union_rect(&GridRect { x1: 0, y1: 2, x2: 3, y2: 4 }, &GridRect { x1: -1, y1: 3, x2: 2, y2: 8 });
    assert_eq!((u.x1, u.y1, u.x2, u.y2), (-1, 2, 3, 8));
}

/// Behaviour: the union with a rectangle inside the first one is the first one, and the union is the same in either order.
/// Why: it takes the smaller minimums and the larger maximums.
#[test]
fn the_union_with_an_inner_rectangle_is_the_outer_one() {
    let outer = GridRect { x1: 0, y1: 0, x2: 10, y2: 10 };
    let inner = GridRect { x1: 2, y1: 3, x2: 4, y2: 5 };
    for u in [union_rect(&outer, &inner), union_rect(&inner, &outer)] {
        assert_eq!((u.x1, u.y1, u.x2, u.y2), (0, 0, 10, 10));
    }
}
