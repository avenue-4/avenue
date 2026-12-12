//! What a hostile guest may not do: declare outside `mod_register`, declare without bound, or make the host copy
//! bytes for free.

use super::instance::run_job_with_fuel;
use super::{CutCause, Engine, Lend, Module, WasmInstance, run_job};
use crate::error::WasmError;
use crate::runtime::limits::{
    BYTES_PER_FUEL, CALL_FUEL, CARS_PER_CALL, COMMANDS_PER_CALL, JOB_DEADLINE_US, LOG_LINES_PER_CALL,
    MAX_DECLARATIONS_PER_KIND, MEMORY_LIMIT, TABLE_ELEMENTS_LIMIT, Timing,
};
use avenue_mod_api::{
    CarInstance, CellXZ, Command, Date, DrawHost, Holder, Hook, JobId, JobKind, Money, SettingValue, SimHost, SimView,
    ZoneType,
};

/// Counts what reaches the host.
#[derive(Default)]
struct Counter {
    commands: usize,
    lines: usize,
    cars: usize,
}

impl SimView for Counter {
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

impl SimHost for Counter {
    fn command(&mut self, _c: Command) {
        self.commands += 1;
    }
    fn rand(&mut self) -> u32 {
        0
    }
    fn log(&mut self, _line: &str) {
        self.lines += 1;
    }
    fn spawn_job(&mut self, _kind: JobKind, _input: &[u8], _join_after_ticks: u32) -> JobId {
        JobId(0)
    }
}

impl DrawHost for Counter {
    fn car(&mut self, _car: &CarInstance) {
        self.cars += 1;
    }
    fn log(&mut self, _line: &str) {
        self.lines += 1;
    }
}

/// A guest with every import, whose `mod_register`, `mod_call` and `mod_job` have the given bodies. `$repeat`
/// is a local counter for [`times`].
fn guest(register: &str, call: &str, job: &str) -> String {
    format!(
        r#"(module
  (import "host" "command" (func $command (param i32 i32)))
  (import "host" "log" (func $log (param i32 i32)))
  (import "host" "car" (func $car (param i32 i32)))
  (import "host" "job_output" (func $job_output (param i32 i32)))
  (import "host" "subscribe" (func $subscribe (param i32)))
  (import "host" "share" (func $share (param f32)))
  (import "host" "declare" (func $declare (param i32 i32 i32)))
  (memory (export "memory") 32)
  (data (i32.const 2080) "\07\00\00\00")
  (data (i32.const 4096) "\06\00\05\00\00\00\00\00\00\00")
  (data (i32.const 4128) "\01\00\00\00")
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x10000))
  (func (export "mod_register") (local $repeat i32) {register})
  (func (export "mod_call") (param i32 i32 i32) (result i64) (local $repeat i32) {call} (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32) (local $repeat i32) {job}))"#
    )
}

fn times(count: usize, body: &str) -> String {
    format!(
        "(local.set $repeat (i32.const {count})) (loop $again {body} \
         (local.tee $repeat (i32.sub (local.get $repeat) (i32.const 1))) (br_if $again))"
    )
}

/// One log line from the guest: the proof that it went on running after the check before it.
const LOG_ONE: &str = "(call $log (i32.const 0) (i32.const 4))";

/// Calls the tick hook once and returns how many log lines the host received.
fn lines_after_tick(instance: &mut WasmInstance) -> usize {
    let mut host = Counter::default();
    let answer = instance.call(Hook::Tick, &[], Lend::Sim(&mut host));
    assert!(answer.is_ok(), "{answer:?}");
    host.lines
}

const DECLARE_JOB_KIND: &str = "(call $declare (i32.const 2) (i32.const 2080) (i32.const 4))";
const SUBSCRIBE: &str = "(call $subscribe (i32.const 0))";
const SHARE: &str = "(call $share (f32.const 0.01))";

fn compile(timing: Timing, text: &str) -> (Engine, Module) {
    let engine = Engine::new(timing).expect("the engine is made");
    let module = engine.compile(&wat::parse_str(text).expect("valid text")).expect("it compiles");
    (engine, module)
}

fn started(text: &str) -> (Engine, WasmInstance) {
    let (engine, module) = compile(Timing::Deterministic, text);
    let (instance, _) = WasmInstance::start(&module).expect("the guest starts");
    (engine, instance)
}

#[test]
fn declaring_after_registration_traps() {
    for import in [DECLARE_JOB_KIND, SUBSCRIBE, SHARE] {
        let (_engine, mut instance) = started(&guest("", import, ""));
        let cut = instance.call(Hook::Tick, &[], Lend::Sim(&mut Counter::default())).expect_err("it traps");
        assert!(matches!(cut.cause, CutCause::Trap(_)), "{import}: {:?}", cut.cause);
    }
}

#[test]
fn declaring_from_a_job_traps_even_after_registering() {
    for import in [DECLARE_JOB_KIND, SUBSCRIBE, SHARE] {
        let (_engine, module) = compile(Timing::Deterministic, &guest(import, "", import));
        assert!(run_job(&module, JobKind(7), &[]).is_err(), "{import}");
    }
}

#[test]
fn each_kind_of_declaration_is_capped() {
    for import in [DECLARE_JOB_KIND, SUBSCRIBE, SHARE] {
        let (_engine, module) =
            compile(Timing::Deterministic, &guest(&times(MAX_DECLARATIONS_PER_KIND, import), "", ""));
        assert!(WasmInstance::start(&module).is_ok(), "{import}: the cap itself is allowed");
        let over = guest(&times(MAX_DECLARATIONS_PER_KIND + 1, import), "", "");
        let (_engine, module) = compile(Timing::Deterministic, &over);
        assert!(WasmInstance::start(&module).is_err(), "{import}: one more is refused");
    }
}

#[test]
fn host_copies_cost_fuel_by_the_byte() {
    // One log call naming 1 MiB: only a line of it is kept, but all of it is paid for.
    let (_engine, mut instance) = started(&guest("", "(call $log (i32.const 0) (i32.const 1048576))", ""));
    let answer = instance.call(Hook::Tick, &[], Lend::Sim(&mut Counter::default())).expect("it finishes");
    assert!(answer.fuel_used > (1 << 20) / BYTES_PER_FUEL, "{}", answer.fuel_used);
}

#[test]
fn a_guest_that_floods_the_host_runs_out_of_fuel() {
    let flood = format!("(loop $on {} (br $on))", "(call $log (i32.const 0) (i32.const 1048576))");
    let (_engine, mut instance) = started(&guest("", &flood, ""));
    let mut host = Counter::default();
    let cut = instance.call(Hook::Tick, &[], Lend::Sim(&mut host)).expect_err("it is cut");
    assert_eq!(cut.cause, CutCause::Fuel);
    assert_eq!(cut.fuel_used, CALL_FUEL);
    assert!(host.lines <= LOG_LINES_PER_CALL);
}

#[test]
fn job_output_is_charged() {
    let job = format!("(loop $on {} (br $on))", "(call $job_output (i32.const 0) (i32.const 1048576))");
    let (_engine, module) = compile(Timing::Deterministic, &guest("", "", &job));
    assert_eq!(run_job(&module, JobKind(0), &[]), Err("the job ran out of fuel".to_owned()));
}

#[test]
fn commands_lines_and_cars_are_capped_per_call() {
    let command = times(COMMANDS_PER_CALL + 100, "(call $command (i32.const 4096) (i32.const 10))");
    let (_engine, mut instance) = started(&guest("", &command, ""));
    for _ in 0..2 {
        let mut host = Counter::default();
        instance.call(Hook::Tick, &[], Lend::Sim(&mut host)).expect("it finishes");
        assert_eq!((host.commands, host.lines), (COMMANDS_PER_CALL, 1), "the caps start again on each call");
    }
    let car = times(CARS_PER_CALL + 100, "(call $car (i32.const 4128) (i32.const 27))");
    let (_engine, mut instance) = started(&guest("", &car, ""));
    let mut host = Counter::default();
    instance.call(Hook::TrafficDraw, &[], Lend::Draw(&mut host)).expect("it finishes");
    assert_eq!(host.cars, CARS_PER_CALL);
}

#[test]
fn in_play_a_job_has_a_wall_clock_deadline() {
    let (_engine, module) = compile(Timing::Play, &guest("", "", "(loop $on (br $on))"));
    let started = std::time::Instant::now();
    let result = run_job_with_fuel(&module, JobKind(0), &[], u64::MAX / 2);
    assert_eq!(result, Err("the job ran out of time".to_owned()));
    // Not before the deadline, which is far longer than a call's.
    assert!(started.elapsed() >= std::time::Duration::from_micros(JOB_DEADLINE_US));
}

// ---- the sandbox has no door but the host's own imports -------------------------------------------------------

/// A module with one import and a `mod_*` surface that does nothing, so only the import decides the outcome.
fn importing(import: &str) -> String {
    format!(
        r#"(module
  {import}
  (memory (export "memory") 1)
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x10000))
  (func (export "mod_register"))
  (func (export "mod_call") (param i32 i32 i32) (result i64) (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32)))"#
    )
}

fn compile_error(import: &str) -> String {
    let engine = Engine::new(Timing::Deterministic).expect("the engine is made");
    let bytes = wat::parse_str(importing(import)).expect("valid text");
    match engine.compile(&bytes) {
        Err(WasmError::Compile(reason)) => reason,
        Err(other) => panic!("{import}: expected a compile refusal, got {other:?}"),
        Ok(_) => panic!("{import}: the module with a foreign import was accepted"),
    }
}

/// The website promises a mod cannot reach files, the network, the webcam or the microphone: the only ways to
/// those from a wasm guest are WASI and host functions the game does not provide, and neither links.
#[test]
fn wasi_imports_do_not_link() {
    for import in [
        r#"(import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32)))"#,
        r#"(import "wasi_snapshot_preview1" "path_open" (func (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))"#,
        r#"(import "wasi_snapshot_preview1" "sock_accept" (func (param i32 i32 i32) (result i32)))"#,
        r#"(import "wasi_snapshot_preview1" "random_get" (func (param i32 i32) (result i32)))"#,
        r#"(import "wasi:filesystem/types" "open-at" (func (param i32)))"#,
    ] {
        let reason = compile_error(import);
        assert!(reason.contains("unknown import"), "{import}: {reason}");
        assert!(reason.contains("wasi"), "the refusal names the import: {reason}");
    }
}

#[test]
fn unknown_host_functions_do_not_link() {
    for (name, import) in [
        ("open_file", r#"(import "host" "open_file" (func (param i32 i32)))"#),
        ("connect", r#"(import "host" "connect" (func (param i32 i32) (result i32)))"#),
        ("camera", r#"(import "host" "webcam_frame" (func (result i32)))"#),
        ("microphone", r#"(import "host" "microphone_read" (func (param i32 i32) (result i32)))"#),
        ("another module", r#"(import "env" "memory_copy" (func (param i32 i32 i32)))"#),
    ] {
        let reason = compile_error(import);
        assert!(reason.contains("unknown import"), "{name}: {reason}");
    }
}

#[test]
fn a_known_import_with_the_wrong_signature_does_not_link() {
    let reason = compile_error(r#"(import "host" "command" (func (param i64 i64 i64) (result i32)))"#);
    assert!(reason.contains("incompatible import type"), "{reason}");
}

#[test]
fn imported_memory_and_tables_from_the_host_do_not_link() {
    for import in [
        r#"(import "host" "memory" (memory 1))"#,
        r#"(import "host" "table" (table 1 funcref))"#,
        r#"(import "host" "command" (global i32))"#,
    ] {
        let reason = compile_error(import);
        assert!(reason.contains("unknown import") || reason.contains("incompatible import type"), "{import}: {reason}");
    }
}

// ---- a guest pointer is never trusted --------------------------------------------------------------------------

/// Which import and call context a guest pointer test runs in.
#[derive(Clone, Copy, Debug)]
enum Reader {
    Command,
    Log,
    Car,
    JobOutput,
}

impl Reader {
    const ALL: [Reader; 4] = [Reader::Command, Reader::Log, Reader::Car, Reader::JobOutput];

    fn body(self, pointer: i64, length: u32) -> String {
        let import = match self {
            Reader::Command => "command",
            Reader::Log => "log",
            Reader::Car => "car",
            Reader::JobOutput => "job_output",
        };
        format!("(call ${import} (i32.const {pointer}) (i32.const {length}))")
    }

    /// Runs the import once with `pointer` / `length`: `Ok` with what the host received (commands, log lines, cars
    /// or job-output bytes, by import) when it took the call, `Err` when the call was cut by a trap (any other cut,
    /// fuel or time, fails the test). The host saw nothing of a refused call.
    fn run(self, pointer: i64, length: u32) -> Result<usize, String> {
        let body = self.body(pointer, length);
        let mut host = Counter::default();
        let result = match self {
            Reader::JobOutput => {
                let (_engine, module) = compile(Timing::Deterministic, &guest("", "", &body));
                run_job(&module, JobKind(0), &[]).map(|output| output.len())
            }
            Reader::Car => {
                let (_engine, mut instance) = started(&guest("", &body, ""));
                instance.call(Hook::TrafficDraw, &[], Lend::Draw(&mut host)).map_err(cut_reason).map(|_| host.cars)
            }
            Reader::Command => {
                let (_engine, mut instance) = started(&guest("", &body, ""));
                instance.call(Hook::Tick, &[], Lend::Sim(&mut host)).map_err(cut_reason).map(|_| host.commands)
            }
            Reader::Log => {
                let (_engine, mut instance) = started(&guest("", &body, ""));
                instance.call(Hook::Tick, &[], Lend::Sim(&mut host)).map_err(cut_reason).map(|_| host.lines)
            }
        };
        if result.is_err() {
            assert_eq!((host.commands, host.lines, host.cars), (0, 0, 0), "{self:?}: a refused call reached the host");
        }
        result
    }
}

fn cut_reason(cut: super::Cut) -> String {
    match cut.cause {
        CutCause::Trap(reason) => reason,
        other => panic!("expected a trap, got {other:?}"),
    }
}

#[test]
fn in_bounds_pointers_are_the_control_and_do_not_trap() {
    for reader in Reader::ALL {
        let length = if matches!(reader, Reader::Command) {
            10
        } else if matches!(reader, Reader::Car) {
            27
        } else {
            4
        };
        let pointer = if matches!(reader, Reader::Command) {
            4096
        } else if matches!(reader, Reader::Car) {
            4128
        } else {
            0
        };
        // Each guest sends exactly one item, and the host receives exactly one (job output counts its 4 bytes).
        let received = reader.run(pointer, length);
        let expected = if matches!(reader, Reader::JobOutput) { 4 } else { 1 };
        assert_eq!(received, Ok(expected), "{reader:?}");
    }
}

#[test]
fn a_pointer_past_the_memory_traps_in_every_import_that_reads() {
    // The guest memory is 32 pages = 2 MiB.
    for reader in Reader::ALL {
        let length = if matches!(reader, Reader::Command) {
            10
        } else if matches!(reader, Reader::Car) {
            27
        } else {
            4
        };
        assert!(reader.run(4_194_304, length).is_err(), "{reader:?}");
    }
}

#[test]
fn a_pointer_plus_length_that_overflows_traps_without_panicking() {
    // 0xffff_ffff and 0xffff_fff8 are -1 and -8 as the guest's i32.
    for reader in Reader::ALL {
        for pointer in [-1i64, -8, -16] {
            assert!(reader.run(pointer, 9).is_err(), "{reader:?} at {pointer}");
        }
    }
}

#[test]
fn a_read_ending_exactly_at_the_memory_end_works_and_one_byte_more_traps() {
    let end = 32 * 65_536;
    assert_eq!(Reader::Log.run(end - 4, 4), Ok(1));
    assert!(Reader::Log.run(end - 4, 5).is_err());
    // Five zero bytes are one whole command that ends exactly at the end of the memory.
    assert_eq!(Reader::Command.run(end - 5, 5), Ok(1));
    assert!(Reader::Command.run(end - 4, 5).is_err());
}

// ---- memory growth is capped -------------------------------------------------------------------------------------

/// A guest whose `mod_call` traps unless `memory.grow` of `pages` answers `expected`, then logs one line.
fn grow_guest(initial: u32, pages: u32, expected: i64) -> String {
    let check =
        format!("(if (i32.ne (memory.grow (i32.const {pages})) (i32.const {expected})) (then unreachable)) {LOG_ONE}");
    guest("", &check, "").replace("(memory (export \"memory\") 32)", &format!("(memory (export \"memory\") {initial})"))
}

#[test]
fn memory_grow_past_the_limit_answers_minus_one_and_the_guest_goes_on() {
    let limit_pages = u32::try_from(MEMORY_LIMIT / 65_536).expect("small");
    // From 32 pages, growing to one page over the limit is refused...
    let (_engine, mut instance) = started(&grow_guest(32, limit_pages - 32 + 1, -1));
    assert_eq!(lines_after_tick(&mut instance), 1, "a refused growth is -1 in the guest, not a trap");
    // ...a huge request is refused too...
    let (_engine, mut instance) = started(&grow_guest(32, 0x7fff_ffff, -1));
    assert_eq!(lines_after_tick(&mut instance), 1);
    // ...and growing exactly to the limit is allowed (the old size in pages comes back).
    let (_engine, mut instance) = started(&grow_guest(32, limit_pages - 32, 32));
    assert_eq!(lines_after_tick(&mut instance), 1);
}

#[test]
fn a_second_growth_counts_against_the_same_limit() {
    let limit_pages = u32::try_from(MEMORY_LIMIT / 65_536).expect("small");
    let half = limit_pages / 2;
    let body = format!(
        "(drop (memory.grow (i32.const {})))\n(if (i32.ne (memory.grow (i32.const {})) (i32.const -1)) (then unreachable))\n{LOG_ONE}",
        half - 32,
        half + 1
    );
    let (_engine, mut instance) = started(&guest("", &body, ""));
    assert_eq!(lines_after_tick(&mut instance), 1);
}

#[test]
fn a_module_that_starts_over_the_memory_limit_does_not_start() {
    let limit_pages = u32::try_from(MEMORY_LIMIT / 65_536).expect("small");
    let text = guest("", "", "")
        .replace("(memory (export \"memory\") 32)", &format!("(memory (export \"memory\") {})", limit_pages + 1));
    let (_engine, module) = compile(Timing::Deterministic, &text);
    match WasmInstance::start(&module) {
        Err(WasmError::Start(reason)) => assert!(reason.to_lowercase().contains("memory"), "{reason}"),
        Err(other) => panic!("expected a start refusal, got {other:?}"),
        Ok(_) => panic!("a guest over the memory limit started"),
    }
}

// ---- recursion and table growth are capped -----------------------------------------------------------------------

/// A guest whose `mod_call` recurses forever when the event is not empty and answers nothing otherwise.
fn recursing_guest() -> String {
    guest("", "(if (local.get 2) (then (call $deep)))", "").replace(
        "  (func (export \"mod_register\")",
        "  (global $depth (mut i32) (i32.const 0))\n  \
         (func $deep (global.set $depth (i32.add (global.get $depth) (i32.const 1))) (call $deep))\n  \
         (func (export \"mod_register\")",
    )
}

/// Behaviour: a guest that recurses without end is cut with a trap, and a rebuilt instance answers again.
/// Why: unbounded recursion must never overflow the host's native stack or leave the mod dead for good.
#[test]
fn a_runaway_recursion_traps_not_crashes() {
    let (_engine, mut instance) = started(&recursing_guest());
    let mut host = Counter::default();
    let cut = instance.call(Hook::Tick, &[1], Lend::Sim(&mut host)).expect_err("the recursion is cut");
    assert!(matches!(cut.cause, CutCause::Trap(_)), "{:?}", cut.cause);
    instance.rebuild().expect("the instance is rebuilt");
    instance.call(Hook::Tick, &[], Lend::Sim(&mut host)).expect("the next call succeeds");
}

/// How many nested calls of the endless recursion fit before the trap, on an engine built from `config`.
fn recursion_depth(config: &wasmtime::Config) -> i32 {
    let text = r#"(module
  (global $depth (export "depth") (mut i32) (i32.const 0))
  (func $deep (global.set $depth (i32.add (global.get $depth) (i32.const 1))) (call $deep))
  (func (export "run") (call $deep)))"#;
    let engine = wasmtime::Engine::new(config).expect("the engine is made");
    let module =
        wasmtime::Module::from_binary(&engine, &wat::parse_str(text).expect("valid text")).expect("it compiles");
    let mut store = wasmtime::Store::new(&engine, ());
    // Fails on an engine that does not count fuel (play); the epoch deadline is the only limit there.
    let _ = store.set_fuel(u64::MAX / 2);
    store.set_epoch_deadline(1 << 40);
    let instance = wasmtime::Instance::new(&mut store, &module, &[]).expect("it starts");
    let run = instance.get_typed_func::<(), ()>(&mut store, "run").expect("run exists");
    run.call(&mut store, ()).expect_err("the recursion traps");
    let depth = instance.get_global(&mut store, "depth").expect("depth exists");
    depth.get(&mut store).i32().expect("an i32")
}

/// Behaviour: the runtime engine cuts guest recursion at its own explicit stack cap, clearly shallower than
/// wasmtime's default. Why: a fixed cap keeps the reachable depth identical on every platform and well below
/// the host thread's native stack.
#[test]
fn the_runtime_engine_caps_the_guest_stack_below_the_default() {
    // Each timing against wasmtime's default stack with the same instrumentation, so frame sizes match.
    for timing in [Timing::Play, Timing::Deterministic] {
        let mut default = wasmtime::Config::new();
        default.consume_fuel(timing == Timing::Deterministic);
        default.epoch_interruption(timing == Timing::Play);
        let default_depth = recursion_depth(&default);
        let runtime_depth = recursion_depth(&Engine::config(timing));
        assert!(runtime_depth > 100, "the cap still leaves room for real code: {runtime_depth}");
        assert!(
            runtime_depth * 3 / 2 < default_depth,
            "{timing:?}: runtime {runtime_depth} vs default {default_depth}"
        );
    }
}

/// Behaviour: `table.grow` past the store's element cap answers -1 and the guest keeps working.
/// Why: a refused growth must not trap, and one mod may not hold unbounded host memory in tables.
#[test]
fn a_guest_table_grow_past_the_cap_returns_minus_one() {
    let over = TABLE_ELEMENTS_LIMIT + 1;
    let body = format!(
        "(table.grow $t (ref.null func) (i32.const {over}))\n\
         (if (i32.ne (i32.const -1)) (then unreachable))\n\
         (call $log (i32.const 0) (i32.const 4))"
    );
    let text = guest("", &body, "").replace("  (memory (export", "  (table $t 1 funcref)\n  (memory (export");
    let (_engine, mut instance) = started(&text);
    let mut host = Counter::default();
    instance.call(Hook::Tick, &[], Lend::Sim(&mut host)).expect("a refused growth is -1, not a trap");
    assert_eq!(host.lines, 1, "the guest went on after the refused growth");
}

/// Behaviour: a guest that subscribes to the provider hook (75) traps at registration and does not start; the same
/// guest subscribing to the next hook (76) starts with the subscription.
/// Why: provider traffic reaches only the instance bound to a slot by the manifest and the registration; a
/// subscription must not be a way to receive it.
#[test]
fn subscribing_to_the_provider_hook_is_refused() {
    let provider = Hook::Provider.wire_id();
    let (_engine, module) =
        compile(Timing::Deterministic, &guest(&format!("(call $subscribe (i32.const {provider}))"), "", ""));
    match WasmInstance::start(&module) {
        Err(WasmError::Start(_)) => {}
        Err(other) => panic!("expected a start refusal, got {other:?}"),
        Ok(_) => panic!("a guest subscribed to the provider hook"),
    }
    let next = Hook::RouteCommitted.wire_id();
    let (_engine, module) =
        compile(Timing::Deterministic, &guest(&format!("(call $subscribe (i32.const {next}))"), "", ""));
    let (_, registration) = WasmInstance::start(&module).expect("an ordinary hook is accepted");
    assert!(registration.subscribed.contains(Hook::RouteCommitted));
}
