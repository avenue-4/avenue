//! The limits a guest runs under: fuel, memory and the epoch.

use super::{CutCause, Engine, Lend, Module, WasmInstance, run_job, run_job_within};
use crate::runtime::limits::{
    ANSWER_BYTES, CALL_DEADLINE_US, CALL_FUEL, EPOCH_TICK_US, MEMORY_LIMIT, REGION_JOB_BOUNDS, REGION_JOB_OUTPUT_BYTES,
    REGION_JOB_STORE_BYTES, Timing,
};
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

/// Runs `region_grow` in play asking for `wanted` bytes back: the pages its memory reached and the output length, or
/// the error.
fn grow_and_answer(bounds: Option<crate::runtime::limits::JobBounds>, wanted: usize) -> Result<(u32, usize), String> {
    let engine = Engine::new(Timing::Play).expect("the engine is made");
    let module = compile(&engine, "region_grow");
    let input = u32::try_from(wanted).expect("fits").to_le_bytes();
    let output = match bounds {
        None => run_job(&module, JobKind(0), &input),
        Some(bounds) => run_job_within(&module, JobKind(0), &input, bounds),
    }?;
    let pages = u32::from_le_bytes(output[..4].try_into().expect("the page count leads"));
    Ok((pages, output.len()))
}

/// Behaviour: a region job's store may grow to `REGION_JOB_STORE_BYTES` and hand back more than a mebibyte, up to
/// `REGION_JOB_OUTPUT_BYTES`; over that the job fails naming the cap. A plain job keeps the 64 MiB store and the 1 MiB `job_output` it always had. Why: a real region's saves are
/// several MiB each, and the region bounds must not leak to plain jobs.
#[test]
fn a_region_job_gets_the_region_store_and_output_and_a_plain_job_keeps_its_own() {
    let page = 65_536;
    let two_mib = 2 << 20;
    let region = grow_and_answer(Some(REGION_JOB_BOUNDS), two_mib).expect("a region job hands back 2 MiB");
    assert_eq!(region, (u32::try_from(REGION_JOB_STORE_BYTES / page).expect("fits"), two_mib));
    let over = grow_and_answer(Some(REGION_JOB_BOUNDS), REGION_JOB_OUTPUT_BYTES + 1).unwrap_err();
    assert!(over.contains(&format!("where {REGION_JOB_OUTPUT_BYTES} is the most")), "{over}");
    let plain = grow_and_answer(None, 4).expect("a plain job runs");
    assert_eq!(plain, (u32::try_from(MEMORY_LIMIT / page).expect("fits"), 4));
    // A plain job's error text is the one it always had; only its refusal is pinned.
    assert!(grow_and_answer(None, ANSWER_BYTES).is_ok(), "a plain job may hand back exactly its cap");
    assert!(grow_and_answer(None, ANSWER_BYTES + 1).is_err(), "a plain job may not hand back more");
}
