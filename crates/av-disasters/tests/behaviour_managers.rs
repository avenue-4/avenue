//! Behaviour tests of the disaster managers' start rules (DisasterManager and its
//! subclasses), through the test facade only (docs/CONTRACT-TESTS.md). Inventory:
//! tests/BEHAVIOURS.md.

use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::original;

const CLSID_FIRE_MANAGER: u32 = 0x69c1_718e;
const CLSID_EARTHQUAKE_MANAGER: u32 = 0x0a08_6bd3;
const CLSID_TOXIC_MANAGER: u32 = 0xebfb_0402;
const CLSID_RIOT_MANAGER: u32 = 0x4a38_206c;
const CLSID_EFFECT_MANAGER: u32 = 0x6a7b_3e9b;
const CLSID_VOLCANO_MANAGER: u32 = 0xa9b5_ab9f;
const CLSID_PIPE_BURST_MANAGER: u32 = 0x4a13_2fdf;
const BUILDING: u32 = 0x2781_28a0;

fn manager(w: &World, clsid: u32) -> Rc<dyn DisasterManagerInterface> {
    w.create::<dyn DisasterManagerInterface>(clsid).unwrap_or_else(|| panic!("manager 0x{clsid:08x}"))
}

/// Behaviour: only the volcano and the pipe burst can start by themselves. The random `AttemptDisasterStart()` of the fire, earthquake, toxic, riot and effect managers returns 0 and creates no instance.
/// Why: random fires come from the flammability simulator, not from the fire manager; the others only start from the disaster menu at a chosen cell.
#[test]
fn random_starts_create_nothing() {
    let facts = [
        (CLSID_FIRE_MANAGER, original!("cSC4DisasterManagerFire::AttemptDisasterStart", "return 0")),
        (CLSID_EARTHQUAKE_MANAGER, original!("cSC4DisasterManagerEarthquake::AttemptDisasterStart", "return 0")),
        (CLSID_TOXIC_MANAGER, original!("cSC4DisasterManagerToxic::AttemptDisasterStart", "return 0")),
        (CLSID_RIOT_MANAGER, original!("cSC4DisasterManagerRiot::AttemptDisasterStart", "return 0")),
        (CLSID_EFFECT_MANAGER, original!("cSC4DisasterManagerEffect::AttemptDisasterStart", "return 0")),
    ];
    let w = World::builder().classes(av_disasters::CLASSES).build();
    for (clsid, fact) in facts {
        let m = manager(&w, clsid);
        assert!(!m.attempt_disaster_start(), "{fact}");
        assert!(m.get_instances().is_empty(), "{fact}");
    }
}

/// Behaviour: a manager's active instance count is the number of its instances in phase 1; instances that have not begun or are over do not count.
/// Why: the riot cap and the disaster advisor count only the riots and disasters under way.
#[test]
fn active_instances_are_those_in_phase_1() {
    let active = original!("cSC4DisasterManager::GetActiveInstanceCount", "counts the instances whose GetPhase is 1");
    let w = World::builder().classes(av_disasters::CLASSES).build();
    let m = manager(&w, CLSID_EARTHQUAKE_MANAGER);
    assert_eq!(m.get_active_instance_count(), 0, "{active}");
    for (id, phase) in [(1, 1), (2, 3), (3, 1), (4, 0), (5, 2)] {
        let i: Rc<dyn DisasterInstance> = FakeDisasterInstance::with_phase(id, phase);
        m.add_instance_to_list(Some(&i));
    }
    assert_eq!(m.get_active_instance_count(), 2, "{active}");
}

/// Behaviour: only one earthquake and one volcano at a time: while the manager lists an instance (of any phase), starting another at a cell does nothing.
/// Refuses a start whenever the instance list is non-empty.
/// Why: the disaster menu's earthquake and volcano are refused while one is still running (an earthquake's deformation and a volcano's lava would fight over the terrain).
#[test]
fn earthquakes_and_volcanoes_run_one_at_a_time() {
    let quake =
        original!("cSC4DisasterManagerEarthquake::AttemptDisasterStart", "an instance listed (+0x38 != 0): no new one");
    let volcano =
        original!("cSC4DisasterManagerVolcano::AttemptDisasterStart", "an instance listed (+0x38 != 0): no new one");
    let w = World::builder().classes(av_disasters::CLASSES).build();
    for (clsid, fact) in [(CLSID_EARTHQUAKE_MANAGER, quake), (CLSID_VOLCANO_MANAGER, volcano)] {
        let m = manager(&w, clsid);
        let running: Rc<dyn DisasterInstance> = FakeDisasterInstance::with_phase(9, 3);
        m.add_instance_to_list(Some(&running));
        assert!(!m.attempt_disaster_start_at(10, 10), "{fact}");
        let ids: Vec<i32> = m.get_instances().iter().map(|i| i.get_id()).collect();
        assert_eq!(ids, vec![9], "{fact}");
    }
}

/// Behaviour: at most three riots run at once by default (the riot tuning exemplar can change the limit): with three active riots a new riot at a cell is refused.
/// Refuses a new riot when the active instance count is at or above the cap.
/// Why: riots spread from police-poor areas; the cap keeps a city from rioting everywhere.
#[test]
fn riots_are_capped_at_three() {
    let cap = original!(
        "cSC4DisasterManagerRiot::AttemptDisasterStart",
        "GetActiveInstanceCount >= snRiotMaxInstances (3): no new riot"
    );
    let w = World::builder().classes(av_disasters::CLASSES).no_resources().build();
    let m = manager(&w, CLSID_RIOT_MANAGER);
    for id in 1..=3 {
        let i: Rc<dyn DisasterInstance> = FakeDisasterInstance::with_phase(id, 1);
        m.add_instance_to_list(Some(&i));
    }
    assert!(!m.attempt_disaster_start_at(5, 5), "{cap}");
    assert_eq!(m.get_instances().len(), 3, "{cap}");
}

/// Behaviour: a pipe burst starts only where a watered pipe is: a cell holding something else starts nothing.
/// Looks up the first occupant on the cell that passes a watered-pipe filter; if none is found, returns 0.
/// Why: the pipe burst disaster floods from a broken water pipe; clicking a house must not start one.
#[test]
fn a_pipe_burst_needs_a_watered_pipe() {
    let pipe = original!(
        "cSC4DisasterManagerPipeBurst::AttemptDisasterStart",
        "no occupant passing the watered-pipe filter at the cell: 0"
    );
    let om = FakeOccupantManager::new().rc();
    om.seed(FakeOccupant::at_cell(BUILDING, 4, 4).occupant());
    let w = World::builder()
        .classes(av_disasters::CLASSES)
        .city(FakeCity::new().with_size(1024.0, 1024.0).rc())
        .occupant_manager(om.clone())
        .build();
    let m = manager(&w, CLSID_PIPE_BURST_MANAGER);
    assert!(m.init());
    assert!(!m.attempt_disaster_start_at(4, 4), "{pipe}");
    assert!(!m.attempt_disaster_start_at(5, 5), "{pipe}");
    assert!(m.get_instances().is_empty(), "{pipe}");
}
