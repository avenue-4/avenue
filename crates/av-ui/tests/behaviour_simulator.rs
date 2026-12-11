//! Behaviour tests of the simulator: its pause counters, the speed, the hidden pause that Init holds until the city's post-init message, the agents and Shutdown, through the facade (the class looked up by CLSID, the real bus, typed messages).
//! The system-service contract is `contract_simulator_service.rs`. The timing code (`SimulateTimePassage`, `SimulateAgents`, `OnTick`) is pinned bit-exactly by the frozen reference tests in simulator.rs. The inventory is tests/BEHAVIOURS.md.

use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::{World, original};

/// The simulator's class identifier, as returned by its class-ID lookup.
const CLSID_SIMULATOR: u32 = 0x2990_c1e5;
/// The simulation start date, 1 January 2000, as a Julian day number.
const JDAY_2000_01_01: i32 = 2_451_545;

fn world() -> (World, Rc<dyn SimulatorInterface>) {
    let w = World::builder().classes(av_ui::CLASSES).bus().build();
    let sim = w.create::<dyn SimulatorInterface>(CLSID_SIMULATOR).expect("cSC4Simulator by CLSID");
    (w, sim)
}

/// What the simulator posted of one message type, as (data1) values in order.
fn posted(w: &World, id: u32) -> Vec<u64> {
    w.sent().iter().filter(|s| s.id == id && s.posted).map(|s| s.data(1)).collect()
}

/// Behaviour: Init hidden-pauses the simulator (the hidden pause count is set to 1, nothing is posted: the count is set, not incremented), listens for the city's post-init message and the `GetSimulationDate` command, and, with the constructor's speed 3 ('none yet'), SetSimSpeed(0) posts the speed message (data1 = 0). The city's post-init message then removes that notification and `HiddenResume` posts the hidden pause message with data1 = 0: the simulation runs.
/// Why: a city's simulation must not run before the city finished its post-init.
#[test]
fn init_holds_a_hidden_pause_until_the_city_post_init() {
    let init = original!("cSC4Simulator::Init", "+0x4c = 1, notifications, SetSimSpeed(0)");
    let post_init = original!("cSC4Simulator::DoMessage", "0x26d31ec1: RemoveNotification, HiddenResume");
    let (w, sim) = world();
    assert!(sim.init());
    assert!(sim.is_hidden_paused(), "{init}");
    assert!(!sim.is_paused(), "{init}");
    assert_eq!(sim.get_sim_speed(), 0, "{init}");
    assert_eq!(posted(&w, <msg::SimSpeed as MessageId>::ID), vec![0], "{init}");
    assert!(posted(&w, <msg::HiddenPause as MessageId>::ID).is_empty(), "{init}: the count is stored, not posted");
    let subs = w.subscriptions(&sim);
    assert!(
        subs.contains(&<msg::CityPostInit as MessageId>::ID)
            && subs.contains(&<av_iface::msg::GetSimDate as av_iface::msg::MessageId>::ID),
        "{init}: {subs:x?}"
    );

    w.clear_sent();
    w.send(<msg::CityPostInit as MessageId>::ID, Msg::new());
    assert!(!sim.is_hidden_paused(), "{post_init}");
    assert_eq!(posted(&w, <msg::HiddenPause as MessageId>::ID), vec![0], "{post_init}");
    assert!(!w.subscriptions(&sim).contains(&<msg::CityPostInit as MessageId>::ID), "{post_init}");
    assert!(sim.init(), "a second Init does nothing and answers true");
    assert!(!sim.is_hidden_paused(), "{init}: once only (+0x44)");
}

/// Behaviour: Pause and Resume count the pause depth. The pause message is posted with data1 = 1 on the first Pause and data1 = 0 when the last Resume brings the count back to 0; nested calls post nothing. `HiddenPause` and `HiddenResume` work the same way on their own counter, with their own message.
/// Why: the clock, the speed buttons and the sounds follow the message, not the count.
#[test]
fn pause_and_resume_post_on_the_first_and_the_last() {
    let pause = original!("cSC4Simulator::Pause", "incl 0x48, post 0xaa7fb7e0 (1) from 0");
    let resume = original!("cSC4Simulator::Resume", "decl 0x48, post 0xaa7fb7e0 (0) at 0");
    let (w, sim) = world();
    assert!(sim.init());
    w.clear_sent();
    sim.pause();
    sim.pause();
    assert!(sim.is_paused() && sim.is_any_paused(), "{pause}");
    assert_eq!(posted(&w, <msg::Pause as MessageId>::ID), vec![1], "{pause}");
    sim.resume();
    assert!(sim.is_paused(), "{resume}: 2 -> 1");
    assert_eq!(posted(&w, <msg::Pause as MessageId>::ID), vec![1], "{resume}");
    sim.resume();
    assert!(!sim.is_paused(), "{resume}");
    assert_eq!(posted(&w, <msg::Pause as MessageId>::ID), vec![1, 0], "{resume}");

    // Start with the pause counter at 1: one more HiddenPause is nested, and two HiddenResume calls
    // bring it back to 0.
    w.clear_sent();
    sim.hidden_pause();
    assert!(posted(&w, <msg::HiddenPause as MessageId>::ID).is_empty(), "1 -> 2 posts nothing");
    sim.hidden_resume();
    sim.hidden_resume();
    assert_eq!(posted(&w, <msg::HiddenPause as MessageId>::ID), vec![0]);
    sim.hidden_pause();
    assert_eq!(posted(&w, <msg::HiddenPause as MessageId>::ID), vec![0, 1], "0 -> 1 posts data1 = 1");
}

/// Behaviour: `EmergencyPause` is a Pause that also forbids Resume and `SetSimSpeed` until `EmergencyResume`, which allows them again and resumes. The emergency pause message is posted with 1 and 0.
/// Why: a disaster's emergency pause cannot be lifted by the player's pause or speed buttons.
#[test]
fn emergency_pause_blocks_resume_and_speed_changes() {
    let pause = original!("cSC4Simulator::EmergencyPause", "Pause, +0x5c = 0, post 0x4a7fb807 (1)");
    let blocked = original!("cSC4Simulator::SetSimSpeed", "+0x5c == 0: false");
    let resume = original!("cSC4Simulator::EmergencyResume", "+0x5c = 1, Resume, post 0x4a7fb807 (0)");
    let (w, sim) = world();
    assert!(sim.init());
    w.clear_sent();
    sim.emergency_pause();
    assert!(sim.is_paused() && sim.is_emergency_paused(), "{pause}");
    assert_eq!(posted(&w, <msg::EmergencyPause as MessageId>::ID), vec![1], "{pause}");
    assert_eq!(posted(&w, <msg::Pause as MessageId>::ID), vec![1], "{pause}: through Pause");
    sim.resume();
    assert!(sim.is_paused(), "{pause}: Resume is ignored");
    assert!(!sim.set_sim_speed(2), "{blocked}");
    assert_eq!(sim.get_sim_speed(), 0, "{blocked}");
    sim.emergency_resume();
    assert!(!sim.is_paused() && !sim.is_emergency_paused(), "{resume}");
    assert_eq!(posted(&w, <msg::EmergencyPause as MessageId>::ID), vec![1, 0], "{resume}");
    assert_eq!(posted(&w, <msg::Pause as MessageId>::ID), vec![1, 0], "{resume}");
    assert!(sim.set_sim_speed(2), "{resume}: allowed again");
}

/// Behaviour: `SetSimSpeed` posts the speed message (data1 = the speed) only when the speed changes. `DoSetSimSpeed` takes only 0..2: another value keeps the speed (`SetSimSpeed` still answers true).
/// Why: the speed buttons are updated by that message.
#[test]
fn set_sim_speed_posts_only_on_a_change_in_range() {
    let set = original!("cSC4Simulator::SetSimSpeed", "same speed: nothing");
    let range = original!("cSC4Simulator::DoSetSimSpeed", "cmpl $2; ja: out of range ignored");
    let (w, sim) = world();
    assert!(sim.init());
    w.clear_sent();
    assert!(sim.set_sim_speed(2));
    assert!(sim.set_sim_speed(2));
    assert_eq!(sim.get_sim_speed(), 2, "{set}");
    assert_eq!(posted(&w, <msg::SimSpeed as MessageId>::ID), vec![2], "{set}");
    assert!(sim.set_sim_speed(1));
    assert_eq!(posted(&w, <msg::SimSpeed as MessageId>::ID), vec![2, 1], "{set}");
    assert!(sim.set_sim_speed(7), "{range}");
    assert_eq!(sim.get_sim_speed(), 1, "{range}");
    assert_eq!(posted(&w, <msg::SimSpeed as MessageId>::ID), vec![2, 1], "{range}");
}

/// Behaviour: an agent added before the city is established is enabled only if its flags have bit 1 (bit 2 after). `SetCityEstablished` re-evaluates every agent by the new mask. `RemoveAgent` by target takes it out of every interval.
/// Why: the city simulators run only once the city exists; the region agents only before.
#[test]
fn agents_follow_the_city_established_mask() {
    let add = original!("cSC4Simulator::AddAgent", "enabled = flags & (established ? 2 : 1)");
    let est = original!("cSC4Simulator::SetCityEstablished", "every agent by the new mask");
    let (w, sim) = world();
    assert!(sim.init());
    let city_agent: TargetRef = w.probe("city agent");
    let region_agent: TargetRef = w.probe("region agent");
    let city_name = EngineString::from_str("CityAgent");
    let region_name = EngineString::from_str("RegionAgent");
    assert!(sim.add_agent(Some(&city_agent), 4, &city_name, 2));
    assert!(sim.add_agent(Some(&region_agent), 6, &region_name, 1));
    assert!(!sim.get_agent_enabled(&city_name), "{add}");
    assert!(sim.get_agent_enabled(&region_name), "{add}");
    sim.set_city_established(true);
    assert!(sim.get_agent_enabled(&city_name), "{est}");
    assert!(!sim.get_agent_enabled(&region_name), "{est}");
    let mut names = Vec::new();
    sim.enumerate_agents_by_name(&mut names);
    assert_eq!(names.len(), 2);
    assert!(sim.remove_agent_by_target(Some(&city_agent)));
    assert!(!sim.remove_agent_by_target(Some(&city_agent)), "already gone");
    sim.enumerate_agents_by_name(&mut names);
    assert_eq!(names.iter().map(|n| n.as_str().to_string()).collect::<Vec<_>>(), vec!["RegionAgent".to_string()]);
}

/// Behaviour: Shutdown puts the date back to 1 January 2000, the speed back to 3, removes every agent and stops listening. A second Shutdown does nothing.
/// Why: the next city starts from the simulator's initial state.
#[test]
fn shutdown_resets_the_date_the_speed_and_the_agents() {
    let shutdown = original!("cSC4Simulator::Shutdown", "date 2000-01-01, speed 3, no agents");
    let (w, sim) = world();
    assert!(sim.init());
    let agent: TargetRef = w.probe("agent");
    assert!(sim.add_agent(Some(&agent), 3, &EngineString::from_str("A"), 3));
    sim.get_sim_date().expect("GetSimDate").set_2(6, 15, 2003);
    assert_ne!(sim.get_sim_date_number(), JDAY_2000_01_01);
    assert!(sim.set_sim_speed(2));
    assert!(sim.shutdown());
    assert_eq!(sim.get_sim_date_number(), JDAY_2000_01_01, "{shutdown}");
    assert_eq!(sim.get_sim_speed(), 3, "{shutdown}");
    let mut names = Vec::new();
    sim.enumerate_agents_by_name(&mut names);
    assert!(names.is_empty(), "{shutdown}");
    assert!(w.subscriptions(&sim).is_empty(), "{shutdown}");
    assert!(sim.shutdown(), "a second Shutdown answers true");
}
