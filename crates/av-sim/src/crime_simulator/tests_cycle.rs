//! The monthly state machine, its messages, the tunable defaults and saving.

use super::tests_support::*;
use super::*;
use ::av_lib::sim_grid::SimGrid;
use av_testkit::api::FakeOrdinanceSimulatorInterface;
use av_testkit::{Msg, RamSegment, World};

const MONTHLY: u32 = 0x6695_6816;

/// Behaviour: a new month restarts only a finished cycle. Why: the original resets state 6 to 0 and ignores the message while a cycle runs.
#[test]
fn month_message_restarts_a_finished_cycle() {
    let s = sim();
    let m = Msg::new().message(MONTHLY);
    assert!(MessageTarget2Interface::do_message(&*s, &m));
    assert_eq!(s.idle_state(), 0);
    s.put_idle_state(3);
    MessageTarget2Interface::do_message(&*s, &m);
    assert_eq!(s.idle_state(), 3);
}

/// Behaviour: the cycle waits for initialization, and does nothing once finished. Why: state 0 of the original advances only when initialized; state 6 has no work.
#[test]
fn cycle_waits_for_init_and_stops_when_done() {
    let s = sim();
    s.do_idle(0);
    assert_eq!(s.idle_state(), 6);
    s.put_idle_state(0);
    s.do_idle(0);
    assert_eq!(s.idle_state(), 0);
    s.put_initialized(true);
    s.do_idle(0);
    assert_eq!(s.idle_state(), 1);
}

/// Behaviour: the crime month clears old events, processes police statistics and updates the average. Why: state 4 of the original decays, clears, adds crimes, calls the police statistics and averages.
#[test]
fn crime_month_replaces_last_months_incidents() {
    let p = police(0, 0, 0);
    let _w = World::builder().police_sim(p.clone()).zone_manager(zones(1)).build();
    let s = sim();
    put(&crime_grid(&s), 0, 0, 32);
    s.crime_events.borrow_mut().push(CrimeEvent::default());
    s.put_monthly_crime_count(9);
    s.put_idle_state(4);
    s.do_idle(0);
    assert_eq!((s.idle_state(), s.crime_events.borrow().len(), p.processed.get()), (5, 0, 1));
    assert_eq!(CrimeSimulatorInterface::get_monthly_crime_count(&*s), 0);
    assert_eq!(s.average_crime(), 1.0);
}

/// Behaviour: the end of the month is announced once. Why: state 5 of the original posts message 0x88ea4dff and moves to 6.
#[test]
fn end_of_month_is_announced() {
    let w = World::builder().bus().build();
    let s = sim();
    *s.ms2.borrow_mut() = Some(w.ms2());
    s.put_idle_state(5);
    s.do_idle(0);
    s.do_idle(0);
    assert_eq!(s.idle_state(), 6);
    assert_eq!(w.sent().iter().filter(|m| m.id == 0x88ea_4dff).count(), 1);
}

struct Laws;
impl Object for Laws {}
impl FakeOrdinanceSimulatorInterface for Laws {
    fn get_cumulative_factor(&self, id: u32, index: u32) -> f32 {
        assert_eq!((id, index), (0x28ed_0380, 0));
        0.75
    }
}

/// Behaviour: enacting an ordinance changes the crime factor at once. Why: the original re-reads the cumulative factor on that message.
#[test]
fn ordinance_message_updates_the_law_factor() {
    let s = sim();
    *s.ordinance_simulator.borrow_mut() = Some(Rc::new(Laws));
    MessageTarget2Interface::do_message(&*s, &Msg::new().message((-1_027_566_252_i32).cast_unsigned()));
    assert_eq!(s.crime_factor(), 0.75);
}

/// Behaviour: without a tuning record the crime defaults apply. Why: the original sets tract size 2, decay 0.5 and escapee factor 1.0 before looking for the record.
#[test]
fn missing_tuning_record_gives_the_defaults() {
    let _w = World::builder().no_resources().build();
    let s = CrimeSimulator::new();
    s.put_tract_size(9);
    s.put_decay(0.1);
    s.put_unjailed_factor(3.0);
    s.read_simulator_tunable_values();
    assert_eq!((s.tract_size(), s.decay(), s.unjailed_factor()), (2, 0.5, 1.0));
}

/// Behaviour: shutting down releases the grids and incidents. Why: the original drops both grids and clears the event list, once.
#[test]
fn shutdown_releases_grids_and_incidents() {
    let _w = World::builder().build();
    let s = sim();
    s.put_initialized(true);
    s.crime_events.borrow_mut().push(CrimeEvent::default());
    assert!(CrimeSimulatorInterface::shutdown(&*s));
    assert!(CrimeSimulatorInterface::get_crime_grid(&*s).is_none());
    assert!(s.crime_events.borrow().is_empty());
    assert!(!s.initialized());
    assert!(CrimeSimulatorInterface::shutdown(&*s));
}

const KEY: (u32, u32, u32) = (CLSID_CRIME_SIMULATOR, 0, 1);

fn segment() -> Rc<RamSegment> {
    let seg = RamSegment::new();
    let id = Serializable::get_gzclsid(&*SimGrid::<u8>::new());
    seg.register_class(id, || SimGrid::<u8>::new() as Rc<dyn Serializable>);
    seg
}

/// Behaviour: a saved city keeps its crime maps, statistics and incidents. Why: the original writes version 6 with both grids, the counters, the factor, the hotspot and each event.
#[test]
fn save_and_load_round_trips() {
    let a = sim();
    put(&crime_grid(&a), 2, 1, 150);
    put(&a.crime_effect_grid.borrow().clone().unwrap(), 3, 3, 40);
    a.put_serialized_a0(5);
    a.put_serialized_a4(6);
    a.put_average_crime(12.5);
    a.put_crime_factor(0.8);
    a.put_monthly_crime_count(31);
    a.put_hotspot_x(2);
    a.put_hotspot_z(1);
    a.put_hotspot_value(150);
    let key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
    a.crime_events.borrow_mut().push(CrimeEvent {
        crime_type: 7,
        name: EngineString::from_str("Theft"),
        key,
        visuals_created: 1,
        ..CrimeEvent::default()
    });
    let seg = segment();
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2));
    assert_eq!(&seg.record(KEY.0, KEY.1, KEY.2).unwrap()[..2], &6u16.to_le_bytes());
    let b = CrimeSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(b.loaded_from_save());
    assert_eq!(get(&crime_grid(&b), 2, 1), 150);
    assert_eq!(get(&b.crime_effect_grid.borrow().clone().unwrap(), 3, 3), 40);
    assert_eq!((b.serialized_a0(), b.serialized_a4()), (5, 6));
    assert_eq!((b.average_crime(), b.crime_factor(), b.monthly_crime_count()), (12.5, 0.8, 31));
    assert_eq!((b.hotspot_x(), b.hotspot_z(), b.hotspot_value()), (2, 1, 150));
    let e = b.crime_events.borrow();
    assert_eq!(e.len(), 1);
    assert_eq!((e[0].crime_type, e[0].name.as_str(), e[0].key, e[0].visuals_created), (7, "Theft", key, 0));
}

/// Behaviour: an iterator cell count the record cannot supply fails the load there, and the city is not marked as loaded from the save. Why: the original reads one cell per counted element, so such a count is a broken record.
#[test]
fn iterator_count_past_the_record_stops_the_load() {
    let mut rec = 6u16.to_le_bytes().to_vec();
    rec.extend_from_slice(&[0; 8]); // both grids: null objects
    rec.extend_from_slice(&[0; 23]); // iterator: three bytes and five 32-bit values
    rec.extend_from_slice(&100_000u32.to_le_bytes()); // cell count
    let seg = segment();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = CrimeSimulator::new();
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(!b.loaded_from_save());
}

/// A fresh simulator's record with its last field, the event count, replaced by `count`.
fn record_with_event_count(count: i32) -> Vec<u8> {
    let seg = segment();
    assert!(seg.write(&*CrimeSimulator::new(), KEY.0, KEY.1, KEY.2));
    let mut rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    let at = rec.len() - 4;
    rec[at..].copy_from_slice(&count.to_le_bytes());
    rec
}

/// Behaviour: an event count the record cannot supply fails the load without adding events, and the city is not marked as loaded. Why: the original writes one record per counted event, so such a count is a broken record.
#[test]
fn event_count_past_the_record_adds_no_events() {
    let seg = segment();
    seg.set_record(KEY.0, KEY.1, KEY.2, record_with_event_count(100_000));
    let b = CrimeSimulator::new();
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(b.crime_events.borrow().is_empty());
    assert!(!b.loaded_from_save());
}

/// Behaviour: an event count above 999,999 is refused even when the record is long enough to supply it. Why: no city saves that many incidents; the count is a broken record.
#[test]
fn event_count_above_the_limit_is_refused() {
    let mut rec = record_with_event_count(1_000_000);
    // Each zeroed event: a null lot, the type, an empty name and the key.
    rec.resize(rec.len() + 1_000_000 * 24, 0);
    let seg = segment();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = CrimeSimulator::new();
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(b.crime_events.borrow().is_empty());
}

/// Behaviour: the file's program-start generator is seeded with the local time as seconds counted from Julian day 0, xor the salt. Why: the original builds the generator in a static initializer, which runs before the time module sets its reference date.
#[test]
fn static_generator_seed_counts_from_julian_day_zero() {
    use ::av_lib::lot_base_texture_occupant::{local_time_random_seed, static_random_seed};
    let now = framework::class_registry::LocalTime { sec: 40, min: 46, hour: 22, mday: 8, mon: 8, year: 101 };
    assert_eq!(seed_at(now), static_random_seed(now, CRIME_RANDOM_SALT));
    assert_ne!(seed_at(now), local_time_random_seed(now, CRIME_RANDOM_SALT));
}

/// Behaviour: another record version is refused. Why: the original accepts only version 6.
#[test]
fn other_versions_are_rejected() {
    let seg = segment();
    seg.set_record(KEY.0, KEY.1, KEY.2, 5u16.to_le_bytes().to_vec());
    let b = CrimeSimulator::new();
    assert!(!seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert!(!b.loaded_from_save());
}
