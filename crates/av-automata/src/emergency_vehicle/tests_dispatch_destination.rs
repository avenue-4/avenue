//! `CloseEnoughToDispatchDestination` of an emergency vehicle (a fire truck here): the distance gate against the
//! tuning radius, then the scan of the traffic tiles under the vehicle (`EmergencyVehicle::CloseEnoughToDispatchDestination`).
use super::*;
use crate::automata::AutomatonClass;
use av_iface::{FakeCityInterface, FakeNetworkOccupantInterface, FakeTrafficNetworkMapInterface};
use std::cell::Cell;

/// A network piece with fixed flags.
struct Net(u32);
impl Object for Net {}
impl FakeNetworkOccupantInterface for Net {
    fn has_any_network_flag(&self, mask: u32) -> bool {
        self.0 & mask != 0
    }
}

/// One traffic tile and the tile after it in the cell's list.
struct Tile {
    occ: Rc<dyn NetworkOccupantInterface>,
    next: Option<Rc<TrafficNetworkMap_TileInfo>>,
}
impl crate::traffic_automata::TrafficTileInfo for Tile {
    fn network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        Some(self.occ.clone())
    }
    fn automata(&self) -> Vec<Rc<av_iface::TrafficAutomaton>> {
        unreachable!("automata")
    }
    fn occupancy_masks(&self) -> (u32, u32, u32) {
        unreachable!("occupancy_masks")
    }
    fn trip_edge_density(&self) -> [[u16; 4]; 4] {
        unreachable!("trip_edge_density")
    }
    fn next(&self) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        self.next.clone()
    }
}

/// The city: 16 m cells, recording the positions it converts.
#[derive(Default)]
struct City {
    asked: RefCell<Vec<(f32, f32)>>,
}
impl Object for City {}
impl FakeCityInterface for City {
    fn position_to_cell(&self, x: f32, z: f32, cx: &mut i32, cz: &mut i32) {
        self.asked.borrow_mut().push((x, z));
        *cx = (x / 16.0).floor().trunc_sat::<i32>();
        *cz = (z / 16.0).floor().trunc_sat::<i32>();
    }
}

/// The traffic map: the tile list of one cell, and the cells asked for.
#[derive(Default)]
struct Map {
    cell: Cell<(i32, i32)>,
    head: RefCell<Option<Rc<TrafficNetworkMap_TileInfo>>>,
    asked: RefCell<Vec<(i32, i32)>>,
}
impl Object for Map {}
impl FakeTrafficNetworkMapInterface for Map {
    fn safe_get_tile_info_at_cell(&self, x: i32, z: i32) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        self.asked.borrow_mut().push((x, z));
        if (x, z) == self.cell.get() { self.head.borrow().clone() } else { None }
    }
}

/// A tile list holding pieces with the given flags, in order.
fn tiles(flags: &[u32]) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
    flags.iter().rev().fold(None, |next, &f| {
        let t: Rc<TrafficNetworkMap_TileInfo> = Rc::new(Tile { occ: Rc::new(Net(f)), next });
        Some(t)
    })
}

/// The answer, the positions the city converted and the cells the map was asked for.
type Checked = (bool, Vec<(f32, f32)>, Vec<(i32, i32)>);

/// Runs the check for a truck at `pos` sent to `dest`, with tuning radius byte `radius`, over a cell whose tiles have
/// `flags`. Returns the answer, the positions the city converted and the cells the map was asked for.
fn check(pos: Vector3, dest: Vector3, radius: u8, flags: &[u32]) -> Checked {
    let city = Rc::new(City::default());
    let map = Rc::new(Map::default());
    map.cell.set(((pos.x / 16.0).floor().trunc_sat::<i32>(), (pos.z / 16.0).floor().trunc_sat::<i32>()));
    *map.head.borrow_mut() = tiles(flags);
    ctx().set_city(Some(city.clone() as Rc<dyn CityInterface>));
    ctx().set_traffic_network_map(Some(map.clone() as Rc<dyn TrafficNetworkMapInterface>));
    let saved = with_tuning_params(|p| std::mem::replace(&mut p.bytes_174[0], radius));

    let truck = crate::automata_leaves::SC4FireTruckCom::new();
    truck.automaton().position.set(pos);
    truck.emergency().put_dispatch_destination(dest);
    let got = EmergencyVehicle::close_enough_to_dispatch_destination(&*truck);

    with_tuning_params(|p| p.bytes_174[0] = saved);
    ctx().set_city(None);
    ctx().set_traffic_network_map(None);
    let asked = city.asked.borrow().clone();
    let cells = map.asked.borrow().clone();
    (got, asked, cells)
}

fn v3(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3 { x, y, z }
}

/// Behaviour: a truck exactly at the tuning radius (byte 2, so 32 m, in 3D) from its destination is close enough when
/// no network lies under it, and the cell looked up is the one under the truck, not under the destination.
/// Why: the original compares `(float)(byte << 4) >= distance` with `>=`, then converts the vehicle's own x/z with
/// `PositionToCell` and walks that cell's tiles; an empty list answers true.
#[test]
fn at_the_radius_with_no_network_is_close_enough() {
    let (got, asked, cells) = check(v3(40.0, 10.0, 40.0), v3(40.0, 10.0 + 32.0, 40.0), 2, &[]);
    assert!(got);
    assert_eq!(asked, [(40.0, 40.0)]);
    assert_eq!(cells, [(2, 2)]);
}

/// Behaviour: one single-precision step past the radius (32.000004 m) is not close enough, and nothing else is asked.
/// Why: the original returns false as soon as the distance is above `byte << 4`, before `PositionToCell` and the
/// tile walk.
#[test]
fn past_the_radius_is_not_close_enough() {
    let far = f32::from_bits(32.0f32.to_bits() + 1);
    let (got, asked, cells) = check(v3(0.0, 0.0, 0.0), v3(far, 0.0, 0.0), 2, &[]);
    assert!(!got);
    assert!(asked.is_empty() && cells.is_empty());
}

/// Behaviour: the distance counts the height difference too: 3-4-12 gives exactly 13 m, inside a 16 m radius.
/// Why: the original takes `sqrtf(dz*dz + (dy*dy + dx*dx))` of the full 3D difference.
#[test]
fn the_distance_is_three_dimensional() {
    assert!(check(v3(0.0, 0.0, 0.0), v3(3.0, 4.0, 12.0), 1, &[]).0);
    assert!(!check(v3(0.0, 0.0, 0.0), v3(3.0, 4.0, 16.0), 1, &[]).0);
}

/// Behaviour: a radius byte of 0 only accepts a truck standing on its destination.
/// Why: `0 << 4` is 0 and the test is `0 >= distance`.
#[test]
fn a_zero_radius_needs_the_exact_spot() {
    assert!(check(v3(5.0, 1.0, 5.0), v3(5.0, 1.0, 5.0), 0, &[]).0);
    assert!(!check(v3(5.0, 1.0, 5.0), v3(5.0, 1.0, 5.5), 0, &[]).0);
}

/// Behaviour: inside the radius, any network piece under the truck with one of the bits 0x4, 0x100 or 0x200 makes it
/// not close enough; pieces with other bits do not, wherever the blocking one sits in the list.
/// Why: the original walks the cell's tile list and returns false on the first occupant whose
/// `HasAnyNetworkFlag(0x304)` is true, and true when the list ends.
#[test]
fn a_network_piece_with_the_blocking_bits_vetoes() {
    let at = |flags: &[u32]| check(v3(8.0, 0.0, 8.0), v3(9.0, 0.0, 8.0), 1, flags).0;
    assert!(at(&[0x1, 0x2, 0x8, 0x80, 0x400, 0x8000_0000]));
    for blocking in [0x4, 0x100, 0x200, 0x304] {
        assert!(!at(&[blocking]), "{blocking:#x}");
        assert!(!at(&[0x1, 0x2, blocking]), "{blocking:#x} last");
    }
}
