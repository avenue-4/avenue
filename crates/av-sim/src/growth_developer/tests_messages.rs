//! The growth developer's message handling.
use super::tests_support::*;
use super::*;
use av_testkit::World;
use framework::message2::make;

#[derive(Debug, PartialEq)]
enum Call {
    Idle(u32),
    Population(u32, bool),
    MaxCapacity(i32, i32, i32, i32),
}

fn handle(d: &GrowthDeveloper, m: &MessageRef) -> (bool, Vec<Call>) {
    let mut calls = Vec::new();
    let r = d.do_message_with(m, |c| {
        calls.push(match c {
            GrowthMessageCall::DoIdle(ms) => Call::Idle(ms),
            GrowthMessageCall::UpdatePopulationCount(_, b, add) => Call::Population(b, add),
            GrowthMessageCall::UpdateMaxCapacity(r) => Call::MaxCapacity(r.x1, r.y1, r.x2, r.y2),
        });
    });
    (r, calls)
}

fn lot_change(old: u32, new: u32, building: u32, wealth: u32) -> MessageRef {
    let lot: Rc<dyn LotInterface> = Rc::new(Lot { capacity: 0, size: (1, 1), rect: (0, 0, 0, 0), location: (0, 0) });
    framework::concrete_slot::publish_role(&lot);
    make::<av_iface::msg::LotStateChanged>(&av_iface::msg::LotStateChanged {
        lot: Some(lot),
        old_state: old,
        data2: new,
        data3: building,
        data4: wealth,
    })
}

fn wealthy() -> Rc<GrowthDeveloper> {
    let d = GrowthDeveloper::new();
    d.set_wealth(2);
    d
}

/// Behaviour: a lot becoming occupied adds its building's population. Why: the original adds when the new state, ignoring its low bit, is 2 and the old one was not.
#[test]
fn a_lot_becoming_occupied_adds_population() {
    assert_eq!(handle(&wealthy(), &lot_change(1, 3, 77, 2)), (true, vec![Call::Population(77, true)]));
}

/// Behaviour: a lot leaving the occupied states removes the population. Why: the original removes when the old state was occupied and the new one is not.
#[test]
fn a_lot_leaving_occupation_removes_population() {
    assert_eq!(handle(&wealthy(), &lot_change(2, 5, 77, 2)), (true, vec![Call::Population(77, false)]));
}

/// Behaviour: switching between the two occupied states changes nothing. Why: the original masks the low bit of both states and skips when both fall in the same class.
#[test]
fn moving_between_occupied_states_is_ignored() {
    assert_eq!(handle(&wealthy(), &lot_change(2, 3, 77, 2)), (true, vec![]));
    assert_eq!(handle(&wealthy(), &lot_change(0, 5, 77, 2)), (true, vec![]));
}

/// Behaviour: a developer ignores lots of another wealth class. Why: the original compares the message's wealth with its own first.
#[test]
fn lots_of_another_wealth_are_ignored() {
    assert_eq!(handle(&wealthy(), &lot_change(1, 2, 77, 1)), (true, vec![]));
}

/// Behaviour: a state change without a building adds nothing. Why: the original only reads the lot's building type when the message has no building.
#[test]
fn a_change_without_building_does_not_count() {
    let lot: Rc<dyn LotInterface> = Rc::new(NoBuilding);
    framework::concrete_slot::publish_role(&lot);
    let m = make::<av_iface::msg::LotStateChanged>(&av_iface::msg::LotStateChanged {
        lot: Some(lot),
        old_state: 1,
        data2: 2,
        data3: 0,
        data4: 2,
    });
    assert_eq!(handle(&wealthy(), &m), (true, vec![]));
}

struct NoBuilding;
impl Object for NoBuilding {
    framework::interfaces! { NoBuilding { dyn LotInterface, dyn Object } }
}
impl av_testkit::api::FakeLotInterface for NoBuilding {
    fn get_building_type(&self, _use_configuration: bool) -> i32 {
        0
    }
}

/// Behaviour: the idle message runs one update step with the message's time budget. Why: the original passes the third data value to its idle routine.
#[test]
fn idle_passes_the_budget_on() {
    let m = av_testkit::Msg::new().data(3, 12).message(0x6695_681a);
    assert_eq!(handle(&GrowthDeveloper::new(), &m), (true, vec![Call::Idle(12)]));
}

fn daily(state: i32, now: i32) -> (bool, Vec<Call>) {
    let _w = World::builder().simulator(Rc::new(Clock(Cell::new(now)))).build();
    let d = GrowthDeveloper::new();
    d.set_map_update_state(state);
    d.set_update_start_date(100);
    handle(&d, &av_testkit::Msg::new().message(0x6695_6814))
}

/// Behaviour: each new day runs an idle step with a budget of 5, and reports failure when the update has fallen behind one state per day. Why: the original returns false when the state number is smaller than the days since the update began.
#[test]
fn daily_message_reports_a_lagging_update() {
    assert_eq!(daily(3, 103), (true, vec![Call::Idle(5)]));
    assert_eq!(daily(3, 104), (false, vec![Call::Idle(5)]));
    assert_eq!(daily(0, 1000), (true, vec![Call::Idle(5)]));
}

/// Behaviour: rezoning recomputes the maximum capacity over the changed rectangle. Why: the original passes the rectangle that the zone message points to.
#[test]
fn zone_change_recomputes_the_changed_rectangle() {
    let region = CellRegion { bounds: GridRect { x1: 1, y1: 2, x2: 3, y2: 4 }, ..Default::default() };
    let m = make::<av_iface::msg::ZoneChange>(&av_iface::msg::ZoneChange {
        manager_ptr: 0,
        manager: None,
        region: Some(CellRegionHolder::new(region) as Rc<dyn CellRegionHolderInterface>),
        zone_type: 0,
        data4: 0,
    });
    assert_eq!(handle(&GrowthDeveloper::new(), &m), (true, vec![Call::MaxCapacity(1, 2, 3, 4)]));
}
