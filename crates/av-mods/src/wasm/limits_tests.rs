//! The limits a guest runs under: fuel, memory and the epoch.

use super::{CutCause, Engine, Lend, Module, WasmInstance, run_job};
use crate::runtime::limits::{CALL_DEADLINE_US, CALL_FUEL, EPOCH_TICK_US, Timing};
use avenue_mod_api::{
    CellXZ, Command, Date, Holder, Hook, JobId, JobKind, Money, SettingValue, SimHost, SimView, ZoneType,
};

/// A host that answers every question with nothing and ignores what the guest does.
struct Quiet;

impl SimView for Quiet {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money::default()
    }
    fn residential_population(&self) -> u32 {
        0
    }
    fn city_cells(&self) -> (u32, u32) {
        (0, 0)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn setting(&self, _key: &str) -> Option<SettingValue> {
        None
    }
    fn attachment(&self, _holder: Holder, _name: &str) -> Option<Vec<u8>> {
        None
    }
}

impl SimHost for Quiet {
    fn command(&mut self, _c: Command) {}
    fn rand(&mut self) -> u32 {
        0
    }
    fn log(&mut self, _line: &str) {}
    fn spawn_job(&mut self, _kind: JobKind, _input: &[u8], _join_after_ticks: u32) -> JobId {
        JobId(0)
    }
}

fn compile(engine: &Engine, name: &str) -> Module {
    let path = format!("tests/fixtures/{name}.wat");
    let bytes = wat::parse_file(path).expect("the fixture is valid text format");
    engine.compile(&bytes).expect("the fixture compiles")
}

fn deterministic(name: &str) -> (Engine, Module) {
    let engine = Engine::new(Timing::Deterministic).expect("the engine is made");
    let module = compile(&engine, name);
    (engine, module)
}

#[test]
fn an_endless_loop_is_cut_by_fuel_and_rebuild_gives_a_working_instance() {
    let (_engine, module) = deterministic("spin");
    let Ok((mut instance, _)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    let Err(cut) = instance.call(Hook::Tick, &[], Lend::Sim(&mut Quiet)) else { panic!("the loop is cut") };
    assert_eq!(cut.cause, CutCause::Fuel);
    assert_eq!(cut.fuel_used, CALL_FUEL);
    assert!(instance.rebuild().is_ok());
    let Ok(answer) = instance.call(Hook::Month, &[], Lend::Sim(&mut Quiet)) else { panic!("the call finishes") };
    assert_eq!(answer.bytes, b"OK!");
}

#[test]
fn the_same_guest_and_input_use_the_same_fuel() {
    let (_engine, module) = deterministic("echo");
    let Ok((mut instance, _)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    let first = instance.call(Hook::Month, &[1, 2, 3], Lend::Sim(&mut Quiet)).expect("the call finishes");
    let second = instance.call(Hook::Month, &[1, 2, 3], Lend::Sim(&mut Quiet)).expect("the call finishes");
    assert!(first.fuel_used > 0);
    assert_eq!(first.fuel_used, second.fuel_used);
}

#[test]
fn memory_stops_growing_at_the_limit() {
    let (_engine, module) = deterministic("grow");
    let Ok((mut instance, _)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    let answer = instance.call(Hook::Tick, &[], Lend::Sim(&mut Quiet)).expect("the call finishes");
    // 1,024 pages of 64 KiB are 64 MiB, the limit.
    assert_eq!(answer.bytes, [0, 4, 0, 0]);
}

/// The wall clock is the hang guard: with fuel out of the way, the epoch deadline still cuts an endless loop.
#[test]
fn in_play_the_epoch_cuts_an_endless_loop() {
    let engine = Engine::new(Timing::Play).expect("the engine is made");
    let module = compile(&engine, "spin");
    let Ok((mut instance, _)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    let started = std::time::Instant::now();
    let Err(cut) = instance.call_with_fuel(Hook::Tick, &[], Lend::Sim(&mut Quiet), u64::MAX / 2) else {
        panic!("the loop is cut")
    };
    assert_eq!(cut.cause, CutCause::Epoch);
    // Not before the deadline: a healthy call is never cut by the clock inside its budget.
    assert!(started.elapsed() >= std::time::Duration::from_micros(u64::from(CALL_DEADLINE_US)));
}

/// In play the epoch is the only per-call limit: an endless loop with the normal budget is cut by the epoch, never
/// before the deadline (a burst of late ticks once cut it after 14 ms of 25) and within two ticks and some
/// scheduling slack of it (a busy machine may hold the ticker thread back).
#[test]
fn in_play_an_endless_loop_is_cut_by_the_epoch() {
    let engine = Engine::new(Timing::Play).expect("the engine is made");
    let module = compile(&engine, "spin");
    let Ok((mut instance, _)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    let started = std::time::Instant::now();
    let Err(cut) = instance.call(Hook::Tick, &[], Lend::Sim(&mut Quiet)) else { panic!("the loop is cut") };
    let elapsed = started.elapsed();
    assert_eq!(cut.cause, CutCause::Epoch);
    assert_eq!(cut.fuel_used, 0);
    let deadline = u64::from(CALL_DEADLINE_US);
    assert!(elapsed >= std::time::Duration::from_micros(deadline), "{elapsed:?}");
    assert!(elapsed <= std::time::Duration::from_micros(deadline + 2 * EPOCH_TICK_US + 100_000), "{elapsed:?}");
}

#[test]
fn an_endless_job_ends_in_an_error() {
    let (_engine, module) = deterministic("spin");
    assert!(run_job(&module, JobKind(0), &[]).is_err());
}
