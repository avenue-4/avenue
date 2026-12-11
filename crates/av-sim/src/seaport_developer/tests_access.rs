//! The seaport's water access map queries, trips, counters and messages.
use super::tests_support::*;
use super::*;
use crate::airport_developer::tests_support::Rule;
use av_testkit::Msg;

const RULES: [Rule; 3] = [(100, 100), (250, 300), (400, 1000)];
const UPGRADE: i32 = -1975956028;
const REBUILD: i32 = 1782254333;

fn map_dev(w: u32, h: u32) -> Rc<SeaportDeveloper> {
    let dev = SeaportDeveloper::new();
    dev.width.set(w);
    dev.height.set(h);
    *dev.water_map.borrow_mut() = vec![0; usize::try_from(w * h).unwrap()];
    dev
}

fn access(dev: &SeaportDeveloper, rect: (i32, i32, i32, i32)) -> bool {
    let holder = ::av_lib::property::PropertyHolder::new().into_rc();
    let lot: Rc<dyn LotInterface> =
        Rc::new(SeaLot { rect: GridRect { x1: rect.0, y1: rect.1, x2: rect.2, y2: rect.3 }, holder });
    let pl = PortLot::default();
    *pl.lot.borrow_mut() = Some(lot);
    dev.calculate_water_accessible(&pl)
}

fn set_cell(dev: &SeaportDeveloper, x: u32, z: u32, v: u8) {
    let i = usize::try_from(z * dev.width.get() + x).unwrap();
    dev.water_map.borrow_mut()[i] = v;
}

/// Behaviour: a lot with no cell reached from an edge has no water access. Why: the original looks for any cell of the lot with one of the four low bits set.
#[test]
fn lot_over_unreached_cells_has_no_access() {
    let dev = map_dev(4, 3);
    assert!(!access(&dev, (1, 1, 2, 2)));
}

/// Behaviour: water that no edge fill reached (only the water bit) does not count as access. Why: only the low four bits (the edges that reached the cell) are tested, not the water bit 0x80.
#[test]
fn water_bit_alone_is_not_access() {
    let dev = map_dev(4, 3);
    set_cell(&dev, 1, 1, 0x80);
    assert!(!access(&dev, (1, 1, 2, 2)));
}

/// Behaviour: any of the four edge bits on any cell of the lot gives access. Why: the original returns true on the first cell whose low nibble is not zero.
#[test]
fn any_edge_bit_in_the_lot_gives_access() {
    for bit in [0x1u8, 0x2, 0x4, 0x8, 0x8f] {
        let dev = map_dev(4, 3);
        set_cell(&dev, 1, 2, bit);
        assert!(access(&dev, (1, 1, 2, 2)), "bit {bit:#x}");
    }
}

/// Behaviour: the lot's rectangle is inclusive on both far edges. Why: the original loops while the cell is not past x2 and z2 (a do/while on the last row and column).
#[test]
fn rectangle_includes_its_last_row_and_column() {
    let dev = map_dev(4, 3);
    set_cell(&dev, 2, 2, 0x1);
    assert!(access(&dev, (1, 1, 2, 2)));
    assert!(!access(&dev, (0, 0, 1, 1)));
}

/// Behaviour: cells outside the lot are ignored. Why: only the rectangle's cells are visited.
#[test]
fn cells_outside_the_lot_do_not_count() {
    let dev = map_dev(4, 3);
    set_cell(&dev, 3, 1, 0xf);
    set_cell(&dev, 0, 1, 0xf);
    set_cell(&dev, 1, 0, 0xf);
    assert!(!access(&dev, (1, 1, 2, 2)));
}

/// Behaviour: a one-cell lot checks just that cell. Why: with x1 = x2 and z1 = z2 the loops run once.
#[test]
fn single_cell_lot() {
    let dev = map_dev(4, 3);
    set_cell(&dev, 3, 2, 0x4);
    assert!(access(&dev, (3, 2, 3, 2)));
    assert!(!access(&dev, (2, 2, 2, 2)));
}

/// Behaviour: a rectangle that is upside down has no access, whatever the map holds. Why: the original returns false at once when z1 is above z2.
#[test]
fn inverted_rectangle_has_no_access() {
    let dev = map_dev(4, 3);
    set_cell(&dev, 1, 1, 0xf);
    assert!(!access(&dev, (1, 2, 2, 1)));
}

/// Behaviour: a rectangle whose x1 is past x2 visits no cell. Why: the original skips the row loop when x1 > x2.
#[test]
fn reversed_columns_visit_no_cell() {
    let dev = map_dev(4, 3);
    set_cell(&dev, 1, 1, 0xf);
    assert!(!access(&dev, (2, 1, 1, 1)));
}

/// Behaviour: the sea access of a cell is the map byte at row times width plus column. Why: the original indexes the map with z * width + x as unsigned numbers.
#[test]
fn cell_sea_access_indexes_by_row() {
    let dev = map_dev(4, 3);
    set_cell(&dev, 2, 1, 0x85);
    set_cell(&dev, 1, 2, 0x0a);
    assert_eq!(dev.get_cell_sea_access(2, 1), 0x85);
    assert_eq!(dev.get_cell_sea_access(1, 2), 0x0a);
    assert_eq!(dev.get_cell_sea_access(0, 0), 0);
    assert_eq!(dev.get_cell_sea_access(3, 2), 0);
}

/// Behaviour: the city has no sea until a map was built with water on an edge. Why: the flag is false from construction and only the map build sets it.
#[test]
fn city_has_no_sea_at_first() {
    let dev = SeaportDeveloper::new();
    assert!(!dev.city_has_sea());
    dev.has_sea.set(true);
    assert!(dev.city_has_sea());
}

/// Behaviour: the seaport count is the number of port lots. Why: the original returns the size of its lot list.
#[test]
fn seaport_count() {
    let r = sea_rig(&RULES, 0, 0);
    assert_eq!(r.dev.get_num_seaports(), 0);
    sea_lot(&r, 0, (0, 0, 1, 1), 0);
    sea_lot(&r, 1, (3, 3, 4, 4), 0);
    assert_eq!(r.dev.get_num_seaports(), 2);
}

/// Behaviour: the trips of a seaport are the trips of kind 3 that arrived at its lot. Why: the original asks the city's traffic simulator for the traffic arrived at the lot's property holder with the value 3.
#[test]
fn trips_are_the_traffic_arrived_of_kind_three() {
    let r = sea_rig(&RULES, 0, 0);
    let (a, _) = sea_lot(&r, 0, (0, 0, 1, 1), 40);
    let (b, _) = sea_lot(&r, 0, (3, 3, 4, 4), 2);
    assert_eq!(r.dev.get_trips_for_port(&a.borrow()), 40);
    assert_eq!(r.dev.get_trips_for_port(&b.borrow()), 2);
    assert!(r.traffic.asked.borrow().iter().all(|&k| k == 3));
}

/// Behaviour: the seaport trip total adds the arrivals of every seaport. Why: the original sums the trips of each port lot; with none the total is zero.
#[test]
fn trip_total_is_the_sum() {
    let r = sea_rig(&RULES, 0, 0);
    assert_eq!(r.dev.get_num_seaport_trips(), 0);
    sea_lot(&r, 0, (0, 0, 1, 1), 40);
    sea_lot(&r, 0, (3, 3, 4, 4), 2);
    assert_eq!(r.dev.get_num_seaport_trips(), 42);
}

/// Behaviour: the usage values show the arrived trips against the stage capacity. Why: the base takes the stage's trip capacity and the arrived traffic and clamps one to the other.
#[test]
fn usage_values_at_full_funding() {
    let r = sea_rig(&RULES, 100, 100);
    let (_, lot) = sea_lot(&r, 1, (0, 0, 1, 1), 120);
    let (mut trips, mut capacity) = (0u32, 0u32);
    assert!(r.dev.get_seaport_usage_values(Some(&lot), &mut trips, &mut capacity));
    assert_eq!((trips, capacity), (120, 300));
}

/// Behaviour: under-funding shrinks the capacity and trips follow. Why: the capacity is multiplied by current over full expenses and trips are clamped to it.
#[test]
fn usage_values_under_funded() {
    let r = sea_rig(&RULES, 25, 100);
    let (_, lot) = sea_lot(&r, 1, (0, 0, 1, 1), 120);
    let (mut trips, mut capacity) = (0u32, 0u32);
    assert!(r.dev.get_seaport_usage_values(Some(&lot), &mut trips, &mut capacity));
    assert_eq!((trips, capacity), (75, 75));
}

/// Behaviour: an unknown lot reports not found with zero values. Why: the base zeroes both outputs and finds nothing.
#[test]
fn usage_values_of_an_unknown_lot() {
    let r = sea_rig(&RULES, 100, 100);
    sea_lot(&r, 0, (0, 0, 1, 1), 5);
    let (_, other) = {
        let r2 = sea_rig(&RULES, 0, 0);
        sea_lot(&r2, 0, (0, 0, 1, 1), 5)
    };
    let (mut trips, mut capacity) = (9u32, 9u32);
    assert!(!r.dev.get_seaport_usage_values(Some(&other), &mut trips, &mut capacity));
    assert_eq!((trips, capacity), (0, 0));
}

/// Behaviour: the maintenance cost follows the stage and the funding ratio. Why: the cost of the stage is multiplied by current over full expenses and truncated, as for the airport.
#[test]
fn maintenance_cost() {
    let r = sea_rig(&RULES, 25, 100);
    let (_, lot) = sea_lot(&r, 1, (0, 0, 1, 1), 0);
    assert_eq!(r.dev.get_maintenance_cost(Some(&lot)), 62);
    r.line.full.set(0);
    assert_eq!(r.dev.get_maintenance_cost(Some(&lot)), 250);
}

/// Behaviour: the budget update stores the sum of the stage costs, and the allocated funding is the current expenses. Why: the same two shared routines as the airport's.
#[test]
fn budget_update_and_allocated_funding() {
    let r = sea_rig(&RULES, 321, 5);
    sea_lot(&r, 0, (0, 0, 1, 1), 0);
    sea_lot(&r, 2, (3, 3, 4, 4), 0);
    r.dev.update_budget();
    assert_eq!(r.line.full.get(), 500);
    assert_eq!(r.dev.get_allocated_funding(), 321);
}

/// Behaviour: whatever the lot, the upgrade advisor event of the seaport is the same one. Why: the original ignores the lot and sends the single seaport upgrade event.
#[test]
fn advisor_upgrade_event_is_always_the_same() {
    let r = sea_rig(&RULES, 0, 0);
    let (a, _) = sea_lot(&r, 0, (0, 0, 1, 1), 0);
    let (b, _) = sea_lot(&r, 2, (3, 3, 4, 4), 0);
    r.dev.send_advisor_upgrade_message(&a);
    r.dev.send_advisor_upgrade_message(&b);
    let seen: Vec<i32> = r.advisor.events.borrow().iter().map(|(e, _)| *e).collect();
    assert_eq!(seen, vec![UPGRADE, UPGRADE]);
}

/// Behaviour: the upgrade message is handled and answers true. Why: the original grows the ports (none here) and returns true without passing it on.
#[test]
fn upgrade_message_is_handled() {
    let r = sea_rig(&RULES, 0, 0);
    assert!(r.dev.do_message(&Msg::new().message(UPGRADE.cast_unsigned())));
}

/// Behaviour: the seaport developer reports its own simulator type and class ID. Why: the original returns fixed values for both.
#[test]
fn identifiers() {
    let dev = SeaportDeveloper::new();
    assert_eq!(SeaportDeveloperInterface::get_simulator_type(&*dev), -365340755);
    assert_eq!(Serializable::get_gzclsid(&*dev).cast_signed(), -366802392);
    assert_eq!(MSG_SEAPORT_REBUILD_WATER_MAP.cast_signed(), REBUILD);
    assert_eq!(MSG_SEAPORT_UPGRADE.cast_signed(), UPGRADE);
}

/// Behaviour: a one-cell lot on a one-cell map reads that cell. Why: the index is row times width plus column, which is zero for the only cell.
#[test]
fn one_cell_lot_on_a_one_cell_map() {
    let dev = map_dev(1, 1);
    set_cell(&dev, 0, 0, 0x2);
    assert!(access(&dev, (0, 0, 0, 0)));
}
