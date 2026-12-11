//! Tests of the crew's per-occupant crew counter, the usable marking, init and shutdown bookkeeping, and the crew record reset.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::msg::{self, MessageId};
use av_iface::{
    NetworkOccupantInterface, OccupantInterface, PathInfoPathType, PropertyHolderInterface, View3DWinInterface,
};
use av_lib::property::PropertyHolder;

use super::*;
use crate::fakes::{FakeNetworkOccupantInterface, FakeOccupantInterface, FakeView3DWinInterface, Val};

/// A network occupant that has a real property holder behind its occupant face.
fn occupant_with_holder() -> Rc<FakeNetworkOccupantInterface> {
    let holder: Rc<dyn PropertyHolderInterface> = PropertyHolder::new().into_rc();
    let occ = FakeOccupantInterface::new("occ");
    occ.ret("AsPropertyHolder", Val::obj(holder));
    let net = FakeNetworkOccupantInterface::new("net");
    net.ret("AsOccupant", Val::obj(occ as Rc<dyn OccupantInterface>));
    net
}

fn net_ref(o: &Rc<FakeNetworkOccupantInterface>) -> &dyn NetworkOccupantInterface {
    &**o
}

/// Behaviour: the crew counter property id is the one the original stores on network pieces. Why: the original reads and writes property 0xaa24ae57 (as a signed constant) on the occupant.
#[test]
fn crew_count_property_id() {
    assert_eq!(PROP_CONSTRUCTION_CREW_COUNT, 0xaa24_ae57);
    assert_eq!(PROP_CONSTRUCTION_CREW_COUNT, (-1_440_436_649i32).cast_unsigned());
}

/// Behaviour: the crew subscribes to occupant removal and city pre-shutdown. Why: the original registers exactly the messages 0x99ef1143 and 0x26d31ec2 in its init.
#[test]
fn crew_notification_ids() {
    assert_eq!(<msg::OccupantRemoved as MessageId>::ID, 0x99ef_1143);
    assert_eq!(<msg::CityPreShutdown as MessageId>::ID, 0x26d3_1ec2);
}

/// Behaviour: the animation tick priority the crew registers with is 192. Why: the original passes 192 when it adds and removes itself from the tick manager.
#[test]
fn tick_priority_is_192() {
    assert_eq!(CREW_TICK_PRIORITY, 192);
}

/// Behaviour: a piece with no crews reports a count of zero. Why: the original reads the property and leaves its zero default when the property is missing.
#[test]
fn count_of_a_fresh_piece_is_zero() {
    let o = occupant_with_holder();
    assert_eq!(get_network_occupant_crew_count(net_ref(&o)), 0);
}

/// Behaviour: adding a crew returns the count from before the increment and the count then goes up by one. Why: the original returns the old value and stores old + 1.
#[test]
fn add_returns_the_previous_count() {
    let o = occupant_with_holder();
    assert_eq!(add_crew_to_network_occupant(net_ref(&o)), 0);
    assert_eq!(get_network_occupant_crew_count(net_ref(&o)), 1);
    assert_eq!(add_crew_to_network_occupant(net_ref(&o)), 1);
    assert_eq!(add_crew_to_network_occupant(net_ref(&o)), 2);
    assert_eq!(get_network_occupant_crew_count(net_ref(&o)), 3);
}

/// Behaviour: removing a crew returns the new, lowered count. Why: the original stores count - 1 and returns it.
#[test]
fn remove_returns_the_new_count() {
    let o = occupant_with_holder();
    for _ in 0..3 {
        add_crew_to_network_occupant(net_ref(&o));
    }
    assert_eq!(remove_crew_from_network_occupant(net_ref(&o)), 2);
    assert_eq!(remove_crew_from_network_occupant(net_ref(&o)), 1);
    assert_eq!(get_network_occupant_crew_count(net_ref(&o)), 1);
}

/// Behaviour: removing from a piece with no crews stays at zero and never wraps. Why: the original returns 0 without writing when the count is already 0.
#[test]
fn remove_at_zero_stays_zero() {
    let o = occupant_with_holder();
    assert_eq!(remove_crew_from_network_occupant(net_ref(&o)), 0);
    assert_eq!(get_network_occupant_crew_count(net_ref(&o)), 0);
    assert_eq!(add_crew_to_network_occupant(net_ref(&o)), 0);
    assert_eq!(get_network_occupant_crew_count(net_ref(&o)), 1);
}

/// Behaviour: adding then removing returns the piece to zero. Why: each add stores +1 and each remove stores -1 on the same property.
#[test]
fn add_then_remove_round_trips() {
    let o = occupant_with_holder();
    add_crew_to_network_occupant(net_ref(&o));
    assert_eq!(remove_crew_from_network_occupant(net_ref(&o)), 0);
    assert_eq!(get_network_occupant_crew_count(net_ref(&o)), 0);
}

/// Behaviour: two pieces count their crews independently. Why: the counter is a property of each occupant, not shared state.
#[test]
fn counts_are_per_piece() {
    let a = occupant_with_holder();
    let b = occupant_with_holder();
    add_crew_to_network_occupant(net_ref(&a));
    add_crew_to_network_occupant(net_ref(&a));
    add_crew_to_network_occupant(net_ref(&b));
    assert_eq!(get_network_occupant_crew_count(net_ref(&a)), 2);
    assert_eq!(get_network_occupant_crew_count(net_ref(&b)), 1);
}

/// Behaviour: a piece without a property holder reports zero for all three counter calls. Why: the original returns 0 when the occupant has no property holder.
#[test]
fn piece_without_a_holder_counts_zero() {
    let occ = FakeOccupantInterface::new("occ");
    let net = FakeNetworkOccupantInterface::new("net");
    net.ret("AsOccupant", Val::obj(occ as Rc<dyn OccupantInterface>));
    assert_eq!(add_crew_to_network_occupant(net_ref(&net)), 0);
    assert_eq!(remove_crew_from_network_occupant(net_ref(&net)), 0);
    assert_eq!(get_network_occupant_crew_count(net_ref(&net)), 0);
}

struct Usable {
    view: Rc<FakeView3DWinInterface>,
    net: Rc<FakeNetworkOccupantInterface>,
    set: Rc<RefCell<Vec<u64>>>,
    cleared: Rc<RefCell<Vec<u64>>>,
    visible: Rc<RefCell<Vec<(u64, u64)>>>,
}

fn usable_setup(level: u64) -> Usable {
    let view = FakeView3DWinInterface::new("view");
    view.ret("GetCurrentViewLevel", Val::Int(level));
    let occ = FakeOccupantInterface::new("occ");
    let visible: Rc<RefCell<Vec<(u64, u64)>>> = Rc::default();
    let v = visible.clone();
    occ.on("SetVisibility", move |c| v.borrow_mut().push((c.int(0), c.int(1))));
    let net = FakeNetworkOccupantInterface::new("net");
    net.ret("AsOccupant", Val::obj(occ as Rc<dyn OccupantInterface>));
    let set: Rc<RefCell<Vec<u64>>> = Rc::default();
    let cleared: Rc<RefCell<Vec<u64>>> = Rc::default();
    let (s, c2) = (set.clone(), cleared.clone());
    net.on("SetNetworkFlag", move |c| s.borrow_mut().push(c.int(0)));
    net.on("ClearNetworkFlag", move |c| c2.borrow_mut().push(c.int(0)));
    Usable { view, net, set, cleared, visible }
}

fn mark(u: &Usable) {
    let net: Rc<dyn NetworkOccupantInterface> = u.net.clone();
    let view: Rc<dyn View3DWinInterface> = u.view.clone();
    mark_occupant_usable_with(Some(&net), move || view);
}

/// Behaviour: marking a piece usable shows it and sets the usable flag. Why: the original makes the occupant visible (both flags true) and sets network flag 0x10000000.
#[test]
fn marking_usable_shows_the_piece_and_sets_the_flag() {
    let u = usable_setup(0);
    mark(&u);
    assert_eq!(*u.visible.borrow(), vec![(1, 1)]);
    assert_eq!(*u.set.borrow(), vec![0x1000_0000]);
}

/// Behaviour: at view level 1 the 0x4000 network flag is cleared first. Why: the original clears flag 16384 only when the current view level is 1.
#[test]
fn marking_usable_at_view_level_one_clears_the_flag() {
    let u = usable_setup(1);
    mark(&u);
    assert_eq!(*u.cleared.borrow(), vec![0x4000]);
    assert_eq!(*u.set.borrow(), vec![0x1000_0000]);
}

/// Behaviour: at other view levels no flag is cleared. Why: the original compares the level to 1 and does nothing else.
#[test]
fn marking_usable_at_other_levels_clears_nothing() {
    for level in [0, 2, 5] {
        let u = usable_setup(level);
        mark(&u);
        assert!(u.cleared.borrow().is_empty(), "level {level}");
    }
}

/// Behaviour: marking a missing piece does nothing, not even a view query. Why: the original returns at once for a null occupant.
#[test]
fn marking_a_missing_piece_does_nothing() {
    let asked = Cell::new(false);
    mark_occupant_usable_with(None, || {
        asked.set(true);
        FakeView3DWinInterface::new("v") as Rc<dyn View3DWinInterface>
    });
    assert!(!asked.get());
}

/// Behaviour: the network flags the crew uses have the original's values. Why: the original passes 16384 to the clear and 268435456 to the set call.
#[test]
fn usable_flag_values() {
    assert_eq!(NETWORK_FLAG_CLEARED_AT_VIEW_LEVEL_1, 16_384);
    assert_eq!(NETWORK_FLAG_USABLE, 268_435_456);
}

/// Behaviour: init stores the kind, the speed in thousandths truncated to an integer, the rate in millionths, and the vehicle and path types. Why: the original stores `(long)(speed * 1000)`, `rate / 1000000` and the raw type arguments.
#[test]
fn init_stores_the_converted_parameters() {
    let crew = NetworkConstructionCrew::new_rc();
    assert!(crew.init(&BaseCrewHooks, 7, 2.0, 500_000.0, 0x11, 0x22, PathInfoPathType(5)));
    assert_eq!(crew.st.borrow().kind, 7);
    assert_eq!(crew.st.borrow().speed, 2000);
    assert_eq!(crew.st.borrow().rate, 0.5);
    assert_eq!((crew.st.borrow().vehicle_a, crew.st.borrow().vehicle_b, crew.st.borrow().path_type), (0x11, 0x22, 5));
    assert!(crew.shutdown(&BaseCrewHooks));
}

/// Behaviour: a speed that is not a whole number of thousandths is truncated toward zero. Why: the original converts with a plain float-to-integer cast.
#[test]
fn init_truncates_the_speed() {
    for (speed, want) in [(0.0009f32, 0), (2.9999, 2999), (-1.5, -1500), (-0.0009, 0)] {
        let crew = NetworkConstructionCrew::new_rc();
        crew.init(&BaseCrewHooks, 0, speed, 0.0, 0, 0, PathInfoPathType(1));
        assert_eq!(crew.st.borrow().speed, want, "speed {speed}");
        crew.shutdown(&BaseCrewHooks);
    }
}

/// Behaviour: init empties the occupant, step, cell and crew lists. Why: the original clears all four containers before it marks itself initialized.
#[test]
fn init_empties_the_crew_lists() {
    let crew = NetworkConstructionCrew::new_rc();
    crew.crews.borrow_mut().push(ConstructionCrewData::default());
    assert!(crew.init(&BaseCrewHooks, 0, 1.0, 1.0, 0, 0, PathInfoPathType(1)));
    assert!(crew.crews.borrow().is_empty());
    assert!(crew.occupants.borrow().is_empty());
    crew.shutdown(&BaseCrewHooks);
}

/// Behaviour: a second init on an initialized crew changes nothing. Why: the original returns true as soon as the initialized byte is set.
#[test]
fn second_init_is_ignored() {
    let crew = NetworkConstructionCrew::new_rc();
    crew.init(&BaseCrewHooks, 3, 1.0, 1.0, 1, 2, PathInfoPathType(1));
    assert!(crew.init(&BaseCrewHooks, 9, 5.0, 9.0, 8, 9, PathInfoPathType(2)));
    assert_eq!((crew.st.borrow().kind, crew.st.borrow().speed, crew.st.borrow().vehicle_a), (3, 1000, 1));
    crew.shutdown(&BaseCrewHooks);
}

/// Behaviour: shutting down a crew that was never initialized succeeds and touches nothing. Why: the original returns true at once when the initialized byte is clear.
#[test]
fn shutdown_without_init_is_a_no_op() {
    let crew = NetworkConstructionCrew::new_rc();
    crew.crews.borrow_mut().push(ConstructionCrewData::default());
    assert!(crew.shutdown(&BaseCrewHooks));
    assert_eq!(crew.crews.borrow().len(), 1);
}

/// Behaviour: shutdown clears the initialized state so the crew can be initialized again with new values. Why: the original clears the byte first and init re-reads its arguments afterwards.
#[test]
fn shutdown_allows_a_fresh_init() {
    let crew = NetworkConstructionCrew::new_rc();
    crew.init(&BaseCrewHooks, 1, 1.0, 1.0, 0, 0, PathInfoPathType(1));
    assert!(crew.shutdown(&BaseCrewHooks));
    assert!(!crew.st.borrow().inited);
    crew.init(&BaseCrewHooks, 2, 4.0, 1.0, 0, 0, PathInfoPathType(1));
    assert_eq!((crew.st.borrow().kind, crew.st.borrow().speed), (2, 4000));
    crew.shutdown(&BaseCrewHooks);
}

/// Behaviour: the static flag toggles with static init and shutdown, and both succeed every time. Why: the original sets or clears the byte only when it differs and always returns true.
#[test]
fn static_init_and_shutdown_always_succeed() {
    assert!(NetworkConstructionCrew::static_init());
    assert!(NetworkConstructionCrew::static_init());
    assert!(NetworkConstructionCrew::static_shutdown());
    assert!(NetworkConstructionCrew::static_shutdown());
}

/// Behaviour: resetting a crew record applies the crew's speed and vehicle types and empties its progress. Why: the original copies the speed and the two vehicle types, zeroes the remaining cells, occupant and handle, and marks both vehicles as arrived.
#[test]
fn init_construction_crew_resets_the_record() {
    let crew = NetworkConstructionCrew::new_rc();
    crew.st.borrow_mut().speed = 2500;
    crew.st.borrow_mut().vehicle_a = 0x11;
    crew.st.borrow_mut().vehicle_b = 0x22;
    let mut data = ConstructionCrewData { cells_remaining: 7, speed: 1, ..ConstructionCrewData::default() };
    data.vehicle_68.follower_kind = 9;
    data.vehicle_90.follower_kind = 9;
    crew.init_construction_crew(&mut data);
    assert_eq!((data.speed, data.cells_remaining), (2500, 0));
    assert_eq!((data.vehicle_68.follower_kind, data.vehicle_68.vehicle_type), (0, 0x11));
    assert_eq!((data.vehicle_90.follower_kind, data.vehicle_90.vehicle_type), (1, 0x22));
    assert!(data.occupant.is_none() && data.handle.is_none());
    assert!(data.occupants.is_empty());
    assert!(data.vehicle_68.vehicle.is_none() && data.vehicle_90.vehicle.is_none());
}

/// Behaviour: a crew of a one-crew drag takes the first `cells_remaining` pieces of the dragged list, in list
/// order, and each taken piece counts one more crew; the rest of the list stays in order for the next crew.
/// Why: the original pops the front of the list once per cell the crew covers and adds a crew to each piece.
#[test]
fn a_crew_takes_the_front_pieces_in_order() {
    let crew = NetworkConstructionCrew::new_rc();
    let pieces: Vec<_> = (0..5).map(|_| occupant_with_holder()).collect();
    let addr = |o: &Rc<dyn NetworkOccupantInterface>| Rc::as_ptr(o).cast::<()>();
    let dynamic: Vec<Rc<dyn NetworkOccupantInterface>> =
        pieces.iter().map(|p| p.clone() as Rc<dyn NetworkOccupantInterface>).collect();
    *crew.occupants.borrow_mut() = dynamic.clone();
    let mut data = ConstructionCrewData { cells_remaining: 3, ..ConstructionCrewData::default() };
    crew.hand_front_occupants_to_crew(&mut data);
    let taken: Vec<_> = data.occupants.iter().map(addr).collect();
    assert_eq!(taken, dynamic[..3].iter().map(addr).collect::<Vec<_>>());
    let left: Vec<_> = crew.occupants.borrow().iter().map(addr).collect();
    assert_eq!(left, dynamic[3..].iter().map(addr).collect::<Vec<_>>());
    let counts: Vec<_> = pieces.iter().map(|p| get_network_occupant_crew_count(net_ref(p))).collect();
    assert_eq!(counts, [1, 1, 1, 0, 0]);
}
