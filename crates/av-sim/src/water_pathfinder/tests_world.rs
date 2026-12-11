//! The depth map kept up to date by the game messages, and the boat path search over it.
use super::*;
use av_testkit::api::{FakeSurfaceWaterInterface, FakeTerrainInterface, FakeTerrainMapInterface};
use av_testkit::{FakeCity, FakeOccupant, Msg, World};
use std::collections::HashMap;

/// Side of the test city in cells.
const SIDE: i32 = 32;

/// Surface water: depth per cell (navigable where listed) and a body-of-water map.
struct Water {
    depth: RefCell<HashMap<(i32, i32), f32>>,
    blocked: RefCell<Vec<(i32, i32)>>,
    bodies: Rc<dyn SimGridInterface<u16>>,
}
impl Object for Water {}
impl FakeSurfaceWaterInterface for Water {
    fn is_navigable(&self, x: i32, z: i32, _n: i32, _lot: Option<&Rc<dyn LotInterface>>) -> bool {
        !self.blocked.borrow().contains(&(x, z))
    }
    fn get_water_depth_for_cell(&self, x: i32, z: i32) -> f32 {
        self.depth.borrow().get(&(x, z)).copied().unwrap_or(0.0)
    }
    fn get_body_of_water_map(&self) -> Option<Rc<dyn SimGridInterface<u16>>> {
        Some(self.bodies.clone())
    }
}

/// Terrain that has water on the listed cells.
struct Terrain(Vec<(u32, u32)>);
impl Object for Terrain {}
impl FakeTerrainInterface for Terrain {}
impl FakeTerrainMapInterface for Terrain {
    fn cell_has_water(&self, x: u32, z: u32) -> bool {
        self.0.contains(&(x, z))
    }
}

struct Rig {
    p: Rc<WaterPathFinder>,
    water: Rc<Water>,
    w: World,
}

fn rig() -> Rig {
    let city: Rc<dyn CityInterface> = FakeCity::new().with_size(512.0, 512.0).rc();
    let bodies = SimGrid::<u16>::new();
    bodies.set_tract_size_on(1, &*city);
    bodies.set_tract_values(1);
    let water = Rc::new(Water { depth: RefCell::default(), blocked: RefCell::default(), bodies });
    let w =
        World::builder().bus().city(city).surface_water(water.clone()).terrain(Rc::new(Terrain(vec![(4, 5)]))).build();
    let p = WaterPathFinder::new();
    assert!(p.init());
    Rig { p, water, w }
}

impl Rig {
    fn depth(&self, x: i32, z: i32) -> u8 {
        self.p.depth_map.borrow().as_ref().expect("depth map").get_cell_value(x, z)
    }
    fn set_depth(&self, x: i32, z: i32, v: u8) {
        self.p.depth_map.borrow().as_ref().expect("depth map").set_tract_value(x, z, v);
    }
    fn send(&self, m: &Msg, id: u32) {
        assert!(self.p.do_message_impl(&*m.message(id)));
    }
}

/// Behaviour: the finder sets up once with a one-cell depth grid and listens to six notifications.
/// Why: a second Init returns false.
#[test]
fn init_creates_grid_and_subscribes_once() {
    let r = rig();
    assert!(!r.p.init());
    let g = r.p.depth_map.borrow().clone().expect("depth map");
    assert_eq!((g.get_tract_size(), g.get_instance_id()), (1, DEPTH_MAP_INSTANCE_ID));
    assert_eq!((g.get_tract_count_x(), g.get_tract_count_z()), (SIDE, SIDE));
    let subs = r.w.subscriptions(&r.p);
    for id in [
        MSG_FULL_UPDATE,
        MSG_RECT_CHANGED_A,
        MSG_RECT_CHANGED_B,
        MSG_UPDATE_IF_DIRTY,
        MSG_OCCUPANT_INSERTED,
        MSG_OCCUPANT_REMOVED,
    ] {
        assert!(subs.contains(&id), "{id:#x}");
    }
}

/// Behaviour: shutting down drops the grid and the notifications, once. Why: Shutdown returns
/// false when not initialized.
#[test]
fn shutdown_releases_grid_and_unsubscribes() {
    let r = rig();
    assert!(r.p.shutdown());
    assert!(r.p.depth_map.borrow().is_none());
    assert!(r.w.subscriptions(&r.p).is_empty());
    assert!(!r.p.shutdown());
}

/// Behaviour: the depth map holds depth in fifths of a metre, rounded up and capped at 40 m. Why:
/// the original stores ceil(min(40, depth) / 0.2).
#[test]
fn depth_values_are_quantised() {
    let r = rig();
    let cases = [(0.1, 1), (0.3, 2), (1.0, 5), (7.3, 37), (40.0, 200), (100.0, 200), (0.0, 0), (-3.0, 0)];
    for (i, (d, _)) in cases.iter().enumerate() {
        r.water.depth.borrow_mut().insert((i.trunc::<i32>(), 3), *d);
    }
    r.send(&Msg::new(), MSG_FULL_UPDATE);
    for (i, (d, v)) in cases.iter().enumerate() {
        assert_eq!(r.depth(i.trunc::<i32>(), 3), *v, "depth {d}");
    }
    assert!(!r.p.dirty.get());
}

/// Behaviour: deep water that boats cannot use counts as land. Why: only navigable cells get a
/// depth.
#[test]
fn unnavigable_water_is_zero() {
    let r = rig();
    r.water.depth.borrow_mut().insert((9, 9), 10.0);
    r.water.blocked.borrow_mut().push((9, 9));
    r.send(&Msg::new(), MSG_FULL_UPDATE);
    assert_eq!(r.depth(9, 9), 0);
}

/// Behaviour: loading a city refreshes the whole map, including the far corner. Why: the dirty
/// rectangle is (0, 0, width - 1, height - 1).
#[test]
fn full_update_covers_the_whole_city() {
    let r = rig();
    r.water.depth.borrow_mut().insert((0, 0), 1.0);
    r.water.depth.borrow_mut().insert((SIDE - 1, SIDE - 1), 1.0);
    r.send(&Msg::new(), MSG_FULL_UPDATE);
    assert_eq!((r.depth(0, 0), r.depth(SIDE - 1, SIDE - 1)), (5, 5));
    assert_eq!(r.p.dirty_rect.get(), GridRect { x1: 0, y1: 0, x2: SIDE - 1, y2: SIDE - 1 });
}

fn edit(x: (u64, u64), z: (u64, u64)) -> Msg {
    Msg::new().data(1, x.0 << 16 | x.1).data(2, z.0 << 16 | z.1)
}

/// Behaviour: a terrain edit marks the edited cells plus one before them. Why: the first corner is
/// the high half minus one, the second the low half.
#[test]
fn terrain_edit_marks_a_dirty_rect() {
    for id in [MSG_RECT_CHANGED_A, MSG_RECT_CHANGED_B] {
        let r = rig();
        r.send(&edit((5, 7), (3, 4)), id);
        assert!(r.p.dirty.get());
        assert_eq!(r.p.dirty_rect.get(), GridRect { x1: 4, y1: 2, x2: 7, y2: 4 });
    }
}

/// Behaviour: edits at the map borders stay inside the map. Why: a zero high half gives 0 and a
/// far coordinate becomes the last cell.
#[test]
fn terrain_edit_is_clamped_to_the_map() {
    let r = rig();
    r.send(&edit((0, 200), (0, 32)), MSG_RECT_CHANGED_A);
    assert_eq!(r.p.dirty_rect.get(), GridRect { x1: 0, y1: 0, x2: SIDE - 1, y2: SIDE - 1 });
}

/// Behaviour: several edits are refreshed together. Why: a pending rectangle is united with the
/// new one.
#[test]
fn pending_rects_are_united() {
    let r = rig();
    r.send(&edit((11, 12), (11, 12)), MSG_RECT_CHANGED_A);
    r.send(&edit((3, 4), (21, 22)), MSG_RECT_CHANGED_A);
    assert_eq!(r.p.dirty_rect.get(), GridRect { x1: 2, y1: 10, x2: 12, y2: 22 });
}

/// Behaviour: only the edited area is recomputed, when the seaport asks. Why: the update walks the
/// dirty rectangle and clears the flag.
#[test]
fn seaport_request_updates_only_the_dirty_area() {
    let r = rig();
    r.water.depth.borrow_mut().insert((6, 3), 2.0);
    r.water.depth.borrow_mut().insert((20, 20), 2.0);
    r.send(&edit((5, 7), (3, 4)), MSG_RECT_CHANGED_A);
    assert_eq!(r.depth(6, 3), 0, "not yet");
    r.send(&Msg::new(), MSG_UPDATE_IF_DIRTY);
    assert_eq!((r.depth(6, 3), r.depth(20, 20)), (10, 0));
    assert!(!r.p.dirty.get());
    r.set_depth(6, 3, 77);
    r.send(&Msg::new(), MSG_UPDATE_IF_DIRTY);
    assert_eq!(r.depth(6, 3), 77, "nothing pending");
}

fn occupant_message(r: &Rig, x: i32, z: i32, data3: u64, id: u32) {
    let o = FakeOccupant::at_cell(1, x, z);
    o.occupant();
    r.send(&Msg::new().data(3, data3).unknown(o as Rc<dyn Object>), id);
}

/// Behaviour: building or demolishing a network piece over water refreshes its cells. Why: the
/// occupant's cells become dirty when the terrain has water at their first corner.
#[test]
fn network_piece_over_water_marks_its_cell() {
    for id in [MSG_OCCUPANT_INSERTED, MSG_OCCUPANT_REMOVED] {
        let r = rig();
        occupant_message(&r, 4, 5, OCCUPANT_MESSAGE_DATA3, id);
        assert!(r.p.dirty.get());
        assert_eq!(r.p.dirty_rect.get(), GridRect { x1: 4, y1: 5, x2: 4, y2: 5 });
    }
}

/// Behaviour: pieces on dry land and other occupant kinds change nothing. Why: both are filtered
/// before the rectangle is kept.
#[test]
fn dry_or_unrelated_occupants_are_ignored() {
    let r = rig();
    occupant_message(&r, 8, 8, OCCUPANT_MESSAGE_DATA3, MSG_OCCUPANT_INSERTED);
    occupant_message(&r, 4, 5, 1, MSG_OCCUPANT_INSERTED);
    assert!(!r.p.dirty.get());
}

/// Fills the depth grid with `v` on the listed cells.
fn fill(r: &Rig, xs: std::ops::RangeInclusive<i32>, z: i32, v: u8) {
    for x in xs {
        r.set_depth(x, z, v);
    }
}

fn search(r: &Rig, a: (i32, i32), b: (i32, i32)) -> Option<(i32, Vec<u8>, Vec<u8>)> {
    let (mut count, mut fwd, mut rev) = (0, Vec::new(), Vec::new());
    r.p.find_path(a.0, a.1, b.0, b.1, &mut count, Some(&mut fwd), Some(&mut rev)).then_some((count, fwd, rev))
}

/// Behaviour: a boat on open water sails straight, with the way back ready too. Why: the search
/// builds the forward and the reversed path.
#[test]
fn straight_route_in_deep_water() {
    let r = rig();
    fill(&r, 0..=10, 2, 200);
    let (count, fwd, rev) = search(&r, (2, 2), (5, 2)).expect("path");
    assert_eq!(count, 4);
    assert_eq!(fwd, vec![0, 2, 2, 64, 3, 0x2a]);
    assert_eq!(rev, vec![0, 5, 2, 64, 3, 0]);
}

/// Behaviour: a trip to the same cell is a path of one cell. Why: the start is already the goal.
#[test]
fn route_to_the_same_cell() {
    let r = rig();
    let (count, fwd, _) = search(&r, (7, 7), (7, 7)).expect("path");
    assert_eq!((count, fwd), (1, vec![0, 7, 7]));
}

/// Behaviour: boats cannot cross between separate bodies of water or sail on none. Why: both ends
/// must have the same non-zero body number.
#[test]
fn separate_bodies_have_no_route() {
    let r = rig();
    fill(&r, 0..=10, 2, 200);
    r.water.bodies.set_tract_value(5, 2, 2);
    assert!(search(&r, (2, 2), (5, 2)).is_none());
    r.water.bodies.set_tract_value(5, 2, 0);
    r.water.bodies.set_tract_value(2, 2, 0);
    assert!(search(&r, (2, 2), (5, 2)).is_none());
}

/// Behaviour: land in the way blocks the route. Why: cells of depth 0 are only entered when they
/// are the goal, and an exhausted queue returns false.
#[test]
fn land_blocks_the_route() {
    let r = rig();
    fill(&r, 0..=3, 2, 200);
    fill(&r, 5..=8, 2, 200);
    assert!(search(&r, (1, 2), (7, 2)).is_none());
}

/// Behaviour: the destination may be a dry cell such as a dock. Why: the goal is accepted with
/// depth 0.
#[test]
fn dry_goal_is_reachable() {
    let r = rig();
    fill(&r, 0..=3, 2, 200);
    let (count, _, _) = search(&r, (1, 2), (4, 2)).expect("path");
    assert_eq!(count, 4);
}

/// Behaviour: boats prefer a longer deep channel to a short shallow one. Why: each step costs more
/// the shallower the cell, (40 - 0.2 x depth) x 0.1 on top of 1.
#[test]
fn deep_channel_beats_shallow_shortcut() {
    let r = rig();
    fill(&r, 0..=6, 6, 200);
    fill(&r, 1..=5, 5, 1);
    r.set_depth(0, 5, 200);
    r.set_depth(6, 5, 200);
    let (count, _, _) = search(&r, (0, 5), (6, 5)).expect("path");
    assert_eq!(count, 9);
}

/// Behaviour: routes along the map corner stay on the map. Why: neighbours outside the city are
/// skipped.
#[test]
fn corner_route_stays_on_the_map() {
    let r = rig();
    let last = SIDE - 1;
    fill(&r, last - 2..=last, last, 200);
    let (count, fwd, _) = search(&r, (last, last), (last - 2, last)).expect("path");
    assert_eq!((count, fwd), (3, vec![0, 31, 31, 64, 2, 0]));
}

/// Behaviour: a search sees terrain edits that are still pending. Why: it refreshes the depth map
/// first.
#[test]
fn search_applies_pending_edits() {
    let r = rig();
    for x in 0..=6 {
        r.water.depth.borrow_mut().insert((x, 3), 40.0);
    }
    r.send(&edit((1, 8), (3, 4)), MSG_RECT_CHANGED_A);
    let (count, _, _) = search(&r, (0, 3), (6, 3)).expect("path");
    assert_eq!(count, 7);
    assert!(!r.p.dirty.get());
}

/// A 512-cell test city: 8192 m of 16 m cells.
fn rig_512() -> Rig {
    let city: Rc<dyn CityInterface> = FakeCity::new().with_size(8192.0, 8192.0).rc();
    assert_eq!(city.cell_count_x(), 512);
    let bodies = SimGrid::<u16>::new();
    bodies.set_tract_size_on(1, &*city);
    bodies.set_tract_values(1);
    let water = Rc::new(Water { depth: RefCell::default(), blocked: RefCell::default(), bodies });
    let w = World::builder().bus().city(city).surface_water(water.clone()).terrain(Rc::new(Terrain(vec![]))).build();
    let p = WaterPathFinder::new();
    assert!(p.init());
    Rig { p, water, w }
}

/// Behaviour: a boat route at cells around (300, 300) of a 512-cell city reaches its goal, and the cell keys of (300, 300) and
/// (44, 44) are different. Why: with the 8-bit shift column 300 wraps to column 44, so the search would walk the wrong cells.
#[test]
fn route_at_cell_300_in_a_512_city() {
    assert_ne!(CellKey::pack(300, 300, 512), CellKey::pack(44, 44, 512));
    let r = rig_512();
    fill(&r, 290..=310, 300, 200);
    let (count, fwd, rev) = search(&r, (295, 300), (305, 300)).expect("path");
    assert_eq!(count, 11);
    // The first cell keeps its full 16-bit coordinates; the ten moves are all +x.
    assert_eq!(
        fwd,
        vec![av_automata::compressed_route_reader::WIDE_START_HEADER, 39, 1, 44, 1, 64, 10, 0xaa, 0xaa, 0x0a]
    );
    assert_eq!(route_start_cell(&rev), Some(((305, 300), 5)));
    let mut reader = av_automata::compressed_route_reader::CompressedRouteReader::default();
    reader.set_data(&fwd);
    let mut cell = av_automata::compressed_route_reader::UncompressedData::default();
    let mut seen = Vec::new();
    while reader.get_next(&mut cell) {
        seen.push((cell.x, cell.z));
    }
    assert_eq!(seen, (295..=305).map(|x| (x, 300)).collect::<Vec<_>>());
}

/// Behaviour: a goal on column 300 is not found through the cell of column 44 with the same low bits.
#[test]
fn search_in_a_512_city_does_not_alias_column_44() {
    let r = rig_512();
    fill(&r, 290..=310, 300, 200);
    r.set_depth(44, 300, 200);
    let (count, _, _) = search(&r, (300, 300), (300, 300)).expect("path");
    assert_eq!(count, 1);
    assert!(search(&r, (300, 300), (44, 300)).is_none(), "no water joins the two columns");
}
