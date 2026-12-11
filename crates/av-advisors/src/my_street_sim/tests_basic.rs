//! Unit tests of the My Street Sim that need no city services: the state chosen for a trip in transport, the constants the save and the message bus depend on, the constructor's starting values and the attach and detach bookkeeping.
use super::*;
use av_testkit::api::FakeAutomatonInterface;

struct T0;
impl TimerStream for T0 {
    fn reset(&mut self) {}
    fn set_units(&mut self, _: u32) {}
    fn set_elapsed_time(&mut self, _: u64) {}
    fn stop(&mut self) {}
    fn start(&mut self) {}
    fn get_units(&self) -> u32 {
        5
    }
    fn get_elapsed_time(&self) -> u64 {
        0
    }
    fn is_timer_running(&self) -> bool {
        false
    }
}

fn timers() -> [Box<dyn TimerStream>; 3] {
    [Box::new(T0), Box::new(T0), Box::new(T0)]
}

/// A street sim built through its real constructor, with inert timers.
fn street_sim() -> Rc<MyStreetSim> {
    MyStreetSim::new(timers())
}

/// An automaton that answers nothing: the code under test must not reach it.
struct Inert;
impl Object for Inert {}
impl FakeAutomatonInterface for Inert {}

/// Behaviour: a street sim in transport is in state 5 when the random number is below the signed maximum, otherwise 4.
/// Why: the original stores `(r < 2147483647) | 4`, so the comparison result (0 or 1) is or-ed into the constant 4.
#[test]
fn transport_state_is_five_below_the_signed_maximum() {
    assert_eq!(street_sim_state(0), 5);
    assert_eq!(street_sim_state(1), 5);
    assert_eq!(street_sim_state(0x7fff_fffe), 5);
}

/// Behaviour: at the signed maximum and above the transport state is 4.
/// Why: the original comparison is strict (`<`), so the boundary value itself falls on the 4 side.
#[test]
fn transport_state_is_four_from_the_signed_maximum_up() {
    assert_eq!(street_sim_state(0x7fff_ffff), 4);
    assert_eq!(street_sim_state(0x8000_0000), 4);
    assert_eq!(street_sim_state(u32::MAX), 4);
}

/// Behaviour: the transport state is never anything but 4 or 5.
/// Why: the or with 4 leaves bit 2 always set and only bit 0 comes from the comparison.
#[test]
fn transport_state_only_takes_two_values() {
    for r in [0u32, 7, 0x3fff_ffff, 0x7fff_fffe, 0x7fff_ffff, 0x9000_0000, u32::MAX] {
        assert!(matches!(street_sim_state(r), 4 | 5), "{r:#x}");
    }
}

/// Behaviour: the class ID and the bitmap ID are the ones the original constructor and `GetCLSID` use.
/// Why: the class ID tags the object in the save file and the bitmap ID picks the sim's picture, so a change breaks old saves.
#[test]
fn class_and_bitmap_constants_match_the_original() {
    assert_eq!(CLSID_MY_STREET_SIM, 200_672_933);
    assert_eq!(STREET_SIM_BITMAP_ID, 200_946_462);
    assert_eq!(IID_MY_STREET_SIM, 0x0bf6_069f);
}

/// Behaviour: the three messages the street sim reacts to carry the original type numbers.
/// Why: the original switches on -2035478290 (tick), 1271147592 (update request) and 165228483 (automaton callback).
#[test]
fn message_types_match_the_original_switch() {
    assert_eq!(MSG_STREET_SIM_TICK, 0x86ad_10ee);
    assert_eq!(MSG_STREET_SIM_UPDATE, 0x4bc4_2c48);
    assert_eq!(MSG_STREET_SIM_DETACH, 0x09d9_2fc3);
}

/// Behaviour: only the automaton callback data 2, 3 and 5 release the automaton.
/// Why: the original tests `data <= 5 && (44 >> data) & 1`, and 44 is binary 101100.
#[test]
fn detach_mask_selects_data_two_three_and_five() {
    let hits: Vec<u64> = (0..=5).filter(|d| (DETACH_DATA_MASK >> d) & 1 != 0).collect();
    assert_eq!(hits, [2, 3, 5]);
    assert_eq!(DETACH_DATA_MASK, 44);
}

/// Behaviour: the automata flag that marks a street sim's automaton, the wealth it writes and the "no transport" type.
/// Why: the original sets flag 0x2000000, writes wealth 2 and uses travel type 9 until a transport group is matched.
#[test]
fn attach_constants_match_the_original() {
    assert_eq!(AUTOMATA_FLAG_STREET_SIM, 0x0200_0000);
    assert!((STREET_SIM_WEALTH - 2.0).abs() < f64::EPSILON);
    assert_eq!(TRAVEL_TYPE_NONE, 9);
    assert_eq!(BEHAVIOR_IDLE, 7);
    assert_eq!(TRACKER_TYPE_MY_SIM, 3);
}

/// Behaviour: a new street sim has the street sim bitmap ID.
/// Why: the original constructor writes 200946462 into the base's bitmap field.
#[test]
fn new_street_sim_has_the_street_bitmap() {
    assert_eq!(street_sim().sim.bitmap_id.get(), 200_946_462);
}

/// Behaviour: a new street sim tracks nothing.
/// Why: the original constructor writes -1 (no handle) into the track handle, and `get_track_handle` returns it as is.
#[test]
fn new_street_sim_has_no_track_handle() {
    let s = street_sim();
    assert_eq!(s.sim.track_handle(), -1);
    assert_eq!(s.get_track_handle(), -1);
}

/// Behaviour: a new street sim has no automaton, state 0 and transport type 0.
/// Why: the original constructor leaves the automaton pointer and the state zero and does not write the transport type.
#[test]
fn new_street_sim_starts_detached() {
    let s = street_sim();
    assert!(s.automaton().is_none());
    assert_eq!(s.sim.state.get(), 0);
    assert_eq!(s.travel_type.get(), 0);
    assert!(!s.sim.balloons_on());
}

/// Behaviour: the landmark name used when no landmark is near starts as an empty string.
/// Why: the original constructor allocates a fresh empty string for the "`trip_landmark_name`" fallback.
#[test]
fn new_street_sim_has_an_empty_landmark_name() {
    let s = street_sim();
    let name = s.empty_landmark_name.borrow();
    assert_eq!(name.as_ref().expect("string created in the constructor").as_str(), "");
}

/// Behaviour: the street sim reports its own class ID, not the base My Sim's.
/// Why: the original overrides `GetCLSID` to return 200672933.
#[test]
fn street_sim_reports_its_own_class_id() {
    assert_eq!(street_sim().get_gzclsid(), 0x0bf6_06a5);
}

/// Behaviour: the track handle accessor follows the handle that attach stored.
/// Why: the original `get_track_handle` returns the field as is.
#[test]
fn track_handle_accessor_reads_the_field() {
    let s = street_sim();
    s.sim.put_track_handle(42);
    assert_eq!(s.get_track_handle(), 42);
}

/// Behaviour: detaching a street sim that follows nothing succeeds and leaves everything cleared.
/// Why: the original skips the automaton part without an automaton, skips the untrack without a handle, then writes state 0, flag 0 and returns true.
#[test]
fn detach_without_automaton_or_handle_clears_state() {
    let s = street_sim();
    s.sim.state.set(5);
    s.sim.put_balloons_on(true);
    assert!(s.detach_automaton());
    assert_eq!(s.sim.state.get(), 0);
    assert!(!s.sim.balloons_on());
    assert_eq!(s.get_track_handle(), -1);
}

/// Behaviour: detaching twice in a row is harmless.
/// Why: the second call finds no automaton and no handle and writes the same cleared values again.
#[test]
fn detach_twice_is_idempotent() {
    let s = street_sim();
    assert!(s.detach_automaton());
    assert!(s.detach_automaton());
    assert_eq!(s.sim.state.get(), 0);
    assert!(s.automaton().is_none());
}

/// Behaviour: attaching nothing detaches and reports success.
/// Why: the original always detaches first and returns 1 when the automaton is null.
#[test]
fn attach_none_detaches_and_succeeds() {
    let s = street_sim();
    s.sim.state.set(4);
    s.sim.put_balloons_on(true);
    assert!(s.attach_automaton(None));
    assert_eq!(s.sim.state.get(), 0);
    assert!(!s.sim.balloons_on());
    assert!(s.automaton().is_none());
}

/// Behaviour: attaching an automaton while the Lua context does not exist succeeds without keeping the automaton.
/// Why: the original returns 1 right after the detach when the script context pointer is null.
#[test]
fn attach_without_lua_context_keeps_nothing() {
    let s = street_sim();
    assert!(s.sim.lua.borrow().is_none());
    let a: Rc<dyn AutomatonInterface> = Rc::new(Inert);
    assert!(s.attach_automaton(Some(&a)));
    assert!(s.automaton().is_none());
    assert_eq!(s.sim.state.get(), 0);
    assert_eq!(s.get_track_handle(), -1);
}

/// Behaviour: the daily, daily-event and monthly simulation do nothing when no automaton is followed.
/// Why: the original returns at once when the automaton pointer is null, before it touches the Lua context or the base.
#[test]
fn simulation_steps_without_automaton_do_nothing() {
    let s = street_sim();
    s.simulate_day();
    s.simulate_day_events();
    s.simulate_month();
    assert_eq!(s.sim.state.get(), 0);
    assert!(!s.sim.balloons_on());
}

/// Behaviour: hiding the location without an automaton does nothing.
/// Why: the original returns when the automaton pointer is null, before it detaches or touches the view.
#[test]
fn hide_location_without_automaton_does_nothing() {
    let s = street_sim();
    s.sim.state.set(3);
    s.hide_location();
    assert_eq!(s.sim.state.get(), 3);
}

/// Behaviour: showing the location without an automaton does nothing.
/// Why: the original returns when the automaton pointer is null instead of attaching.
#[test]
fn show_location_without_automaton_does_nothing() {
    let s = street_sim();
    s.sim.state.set(3);
    s.show_location();
    assert_eq!(s.sim.state.get(), 3);
}

/// Behaviour: the street sim answers as an advisor that is a My Street Sim and a My Sim.
/// Why: the original's interface lookup hands out the whole object for those interfaces.
#[test]
fn street_sim_is_its_own_my_street_sim_and_my_sim() {
    let s = street_sim();
    assert!(AdvisorInterface::as_my_street_sim(&*s).is_some());
    assert!(AdvisorInterface::as_my_sim(&*s).is_some());
}

/// Behaviour: the street sim's advisor identity (ID and names) is the base's.
/// Why: the original forwards `GetID`, `GetName` and `GetPersonalName` to the base advisor unchanged.
#[test]
fn advisor_identity_comes_from_the_base() {
    let s = street_sim();
    s.sim.base.put_id(9);
    assert_eq!(AdvisorInterface::get_id(&*s), 9);
    AdvisorInterface::set_name(&*s, &EngineString::from_str("Sim"));
    assert_eq!(AdvisorInterface::get_name(&*s).as_str(), "Sim");
    assert_eq!(s.sim.base.get_name().as_str(), "Sim");
    AdvisorInterface::set_personal_name(&*s, &EngineString::from_str("Pat"));
    assert_eq!(AdvisorInterface::get_personal_name(&*s).as_str(), "Pat");
}

/// Behaviour: the message target the street sim registers is the street sim's own target, created once.
/// Why: the original gives the base the whole object's target so that add and remove callbacks use the same identity.
#[test]
fn message_target_is_installed_once() {
    let s = street_sim();
    let a = s.sim.target().expect("target");
    let b = crate::advisor::AdvisorThis::this_target(&*s.sim).expect("target");
    assert!(Rc::ptr_eq(&a, &b));
}
