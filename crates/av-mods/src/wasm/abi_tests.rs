//! The boundary between the host and a wasm guest, over the small hand-written guests of `tests/fixtures`.
//! Each guest is a stand-in for what the mod API's guest side does: same exports, same imports, same encoding.

use super::{CutCause, Engine, Lend, Module, WasmInstance, run_job};
use crate::error::WasmError;
use crate::runtime::limits::Timing;
use crate::settings::FieldKind;
use avenue_mod_api::EconomyCommand;
use avenue_mod_api::{
    CarInstance, CellXZ, Command, Date, DrawHost, Holder, Hook, JobId, JobKind, Money, OverlayCommand, Query,
    QueryReply, SettingValue, SimHost, SimView, Wire, ZoneType,
};

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("tests/fixtures/{name}.wat");
    wat::parse_file(path).expect("the fixture is valid text format")
}

fn compile(name: &str) -> Module {
    Engine::new(Timing::Deterministic)
        .expect("the engine is made")
        .compile(&fixture(name))
        .expect("the fixture compiles")
}

/// A host that records what the guest did and answers with fixed values.
#[derive(Default)]
struct Recorder {
    commands: Vec<Command>,
    log: Vec<String>,
    cars: Vec<CarInstance>,
    jobs: Vec<(JobKind, Vec<u8>, u32)>,
}

impl SimView for Recorder {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(258)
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
    fn query(&self, q: &Query) -> QueryReply {
        match q {
            Query::SeaLevel => QueryReply::SeaLevel(250.0),
            _ => QueryReply::Unsupported,
        }
    }
}

impl SimHost for Recorder {
    fn command(&mut self, c: Command) {
        self.commands.push(c);
    }
    fn rand(&mut self) -> u32 {
        0xabcd_1234
    }
    fn log(&mut self, line: &str) {
        self.log.push(line.to_owned());
    }
    fn spawn_job(&mut self, kind: JobKind, input: &[u8], join_after_ticks: u32) -> JobId {
        self.jobs.push((kind, input.to_vec(), join_after_ticks));
        JobId(41)
    }
}

impl DrawHost for Recorder {
    fn car(&mut self, car: &CarInstance) {
        self.cars.push(*car);
    }
    fn log(&mut self, line: &str) {
        self.log.push(line.to_owned());
    }
}

#[test]
fn a_guest_that_subscribes_is_read_into_the_registration() {
    let module = compile("echo");
    let Ok((_, registration)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    assert!(registration.subscribed.contains(Hook::Month));
    assert!(!registration.subscribed.contains(Hook::Tick));
    assert_eq!(registration.share, Some(0.01));
    assert!(registration.settings.is_empty());
}

#[test]
fn a_guest_that_declares_is_read_into_the_registration() {
    let module = compile("imports");
    let Ok((_, registration)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    assert!(registration.subscribed.contains(Hook::Tick));
    assert_eq!(registration.attachments, vec![("m".to_owned(), "n".to_owned())]);
    assert_eq!(registration.job_kinds.iter().map(|k| k.0).collect::<Vec<_>>(), vec![7]);
    assert_eq!(registration.systems, vec![("s".to_owned(), None)]);
    assert_eq!(registration.settings.len(), 1);
    assert_eq!(registration.settings[0].key, "k");
    assert_eq!(registration.settings[0].label, "L");
    assert!(matches!(registration.settings[0].kind, FieldKind::Bool { default: true }));
}

#[test]
fn a_calls_answer_bytes_come_back() {
    let module = compile("echo");
    let Ok((mut instance, _)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    let Ok(answer) = instance.call(Hook::Month, &[1, 2, 3], Lend::Sim(&mut Recorder::default())) else {
        panic!("the call finishes")
    };
    assert_eq!(answer.bytes, b"OK!");
    assert!(answer.fuel_used > 0);
}

/// Behaviour: a play call answers its bytes and reports zero fuel used; the same call in a deterministic run reports
/// what it spent. Why: a play engine counts no fuel (the epoch is its hang guard), so there is nothing to read back.
#[test]
fn a_play_answer_reports_zero_fuel() {
    let module = Engine::new(Timing::Play).expect("the engine is made").compile(&fixture("echo")).expect("compiles");
    let Ok((mut instance, _)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    let Ok(answer) = instance.call(Hook::Month, &[1, 2, 3], Lend::Sim(&mut Recorder::default())) else {
        panic!("the call finishes")
    };
    assert_eq!(answer.bytes, b"OK!");
    assert_eq!(answer.fuel_used, 0);
}

#[test]
fn imports_reach_the_lent_sim_host() {
    let module = compile("imports");
    let Ok((mut instance, _)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    let mut host = Recorder::default();
    let Ok(answer) = instance.call(Hook::Tick, &[], Lend::Sim(&mut host)) else { panic!("the call finishes") };
    assert_eq!(host.commands, vec![Command::Economy(EconomyCommand::Deposit(Money(5)))]);
    assert_eq!(host.log, vec!["hi".to_owned()]);
    assert_eq!(host.jobs, vec![(JobKind(7), b"ab".to_vec(), 2)]);
    assert!(host.cars.is_empty());
    // The rand draw, the length of the funds answer, the funds as the wire writes them, the job id.
    assert_eq!(answer.bytes, [0x34, 0x12, 0xcd, 0xab, 8, 0, 0, 0, 2, 1, 0, 0, 0, 0, 0, 0, 41, 0, 0, 0]);
}

#[test]
fn a_view_lend_answers_queries_but_does_nothing_else() {
    let module = compile("imports");
    let Ok((mut instance, _)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    let host = Recorder::default();
    let Ok(answer) = instance.call(Hook::Tick, &[], Lend::View(&host)) else { panic!("the call finishes") };
    assert!(host.commands.is_empty() && host.log.is_empty() && host.jobs.is_empty());
    assert_eq!(answer.bytes, [0, 0, 0, 0, 8, 0, 0, 0, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn imports_the_lend_does_not_cover_do_nothing() {
    let module = compile("imports");
    let Ok((mut instance, _)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    let Ok(answer) = instance.call(Hook::Tick, &[], Lend::Draw(&mut Recorder::default())) else {
        panic!("the call finishes")
    };
    assert_eq!(answer.bytes, [0; 20]);
}

#[test]
fn a_draw_lend_gets_cars_and_log_lines() {
    let module = compile("imports");
    let Ok((mut instance, _)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    let mut host = Recorder::default();
    assert!(instance.call(Hook::TrafficDraw, &[], Lend::Draw(&mut host)).is_ok());
    assert_eq!(host.cars.len(), 1);
    assert_eq!(host.cars[0].id, 1);
    assert_eq!(host.log, vec!["hi".to_owned()]);
    assert!(host.commands.is_empty());
}

#[test]
fn a_job_returns_what_the_guest_gave_job_output() {
    let module = compile("imports");
    assert_eq!(run_job(&module, JobKind(7), b"ab"), Ok(b"out".to_vec()));
}

#[test]
fn a_missing_export_is_its_error() {
    let module = compile("no_call");
    assert!(matches!(WasmInstance::start(&module).err(), Some(WasmError::MissingExport(_))));
}

#[test]
fn an_api_line_no_game_serves_is_its_error() {
    let module = compile("old_api");
    assert_eq!(WasmInstance::start(&module).err(), Some(WasmError::ApiNotServed { found: 0x0009_0009 }));
}

#[test]
fn a_guest_queries_both_ways_and_sends_large_commands() {
    let module = compile("v2");
    let Ok((mut instance, registration)) = WasmInstance::start(&module) else { panic!("the line is served") };
    assert!(registration.subscribed.contains(Hook::Month));
    let mut host = Recorder::default();
    let answer = instance.call(Hook::Month, &[], Lend::Sim(&mut host)).expect("the call finishes");
    let reply = avenue_mod_api::wire::to_bytes(&QueryReply::SeaLevel(250.0));
    for (at, length) in answer.bytes[..12].chunks(4).enumerate() {
        assert_eq!(length, [5, 0, 0, 0], "length {at}");
    }
    assert_eq!(&answer.bytes[16..21], reply, "query + view_read");
    assert_eq!(&answer.bytes[21..26], reply, "view_into with room");
    assert_eq!(&answer.bytes[26..31], reply, "view_into without room keeps the answer");
    assert_eq!(host.commands[0], Command::Batch(vec![Command::Economy(EconomyCommand::Deposit(Money(5)))]));
    let Command::Overlay(OverlayCommand::SetGridOverlay { overlay, .. }) = &host.commands[1] else {
        panic!("{:?}", host.log)
    };
    assert_eq!((overlay.values.len(), overlay.palette.len()), (65_536, 255));
}

#[test]
fn bytes_that_are_not_a_module_do_not_compile() {
    let engine = Engine::new(Timing::Deterministic).expect("the engine is made");
    assert!(matches!(engine.compile(b"not a module").err(), Some(WasmError::Compile(_))));
}

#[test]
fn an_event_travels_as_the_wire_writes_it() {
    let mut bytes = Vec::new();
    Money(258).encode(&mut bytes);
    assert_eq!(bytes, [2, 1, 0, 0, 0, 0, 0, 0]);
}

/// Behaviour: a guest built for API 1.0 starts on a host that serves 1.1 (same major, older minor); a guest of a
/// newer minor or another major does not. Why: the strict equality the check used would refuse every 1.0 mod the
/// moment the host's line moved to 1.1.
#[test]
fn a_1_0_guest_is_accepted_by_serves_check() {
    let module = compile("echo");
    let newer_host = avenue_mod_api::ApiLine::new(1, 1);
    assert!(WasmInstance::start_serving(&module, newer_host).is_ok(), "1.0 on a 1.1 host");
    let older_host = avenue_mod_api::ApiLine::new(0, 9);
    assert_eq!(
        WasmInstance::start_serving(&module, older_host).err(),
        Some(WasmError::ApiNotServed { found: 0x0001_0000 })
    );
    assert!(WasmInstance::start_serving(&compile("old_api"), newer_host).is_err(), "9.9 on a 1.1 host");
}

// ---- ABI v2 -----------------------------------------------------------------------------------------------------

/// The `abi2_echo` guest with `changes` (marked text, replacement) applied, compiled for a deterministic run.
fn abi2(changes: &[(&str, &str)]) -> Module {
    let text = std::fs::read_to_string("tests/fixtures/abi2_echo.wat").expect("the fixture is there");
    let text = changes.iter().fold(text, |text, (from, to)| {
        assert!(text.contains(from), "the fixture has {from}");
        text.replace(from, to)
    });
    Engine::new(Timing::Deterministic)
        .expect("the engine is made")
        .compile(&wat::parse_str(&text).expect("valid text"))
        .expect("the fixture compiles")
}

fn month() -> Vec<u8> {
    avenue_mod_api::wire::to_bytes(&avenue_mod_api::MonthEvent {
        date: Date { day_number: 77, day: 1, month: 2, year: 2001 },
    })
}

/// Behaviour: a guest that answers revision 2 with an inbox is called with `mod_call2` alone: the event is written
/// into its inbox, the answer read from where it points, and neither `mod_alloc`, `mod_free` nor `mod_call` runs.
/// Why: one crossing per call instead of three or four is what v2 is for.
#[test]
fn a_v2_guest_is_called_with_one_crossing() {
    let Ok((mut instance, _)) = WasmInstance::start(&abi2(&[])) else { panic!("the guest starts") };
    assert_eq!(instance.abi(), avenue_mod_api::abi::ABI_V2);
    let event = month();
    let answer = instance.call(Hook::Month, &event, Lend::Sim(&mut Recorder::default())).expect("the call finishes");
    assert_eq!(answer.bytes, b"OK!");
    assert_eq!(instance.global("calls2"), 1);
    assert_eq!(instance.global("last_length"), i32::try_from(event.len()).unwrap());
    assert_eq!(instance.global("first_byte"), i32::from(event[0]));
    assert_eq!((instance.global("allocs"), instance.global("frees"), instance.global("calls")), (0, 0, 0));
}

/// Behaviour: a v2 answer is borrowed: the host never frees it, call after call.
#[test]
fn a_v2_answer_is_not_freed() {
    let Ok((mut instance, _)) = WasmInstance::start(&abi2(&[])) else { panic!("the guest starts") };
    for _ in 0..5 {
        let answer = instance.call(Hook::Month, &month(), Lend::Sim(&mut Recorder::default())).expect("it finishes");
        assert_eq!(answer.bytes, b"OK!");
    }
    assert_eq!(instance.global("calls2"), 5);
    assert_eq!(instance.global("frees"), 0);
}

/// Behaviour: an event larger than the guest's inbox goes the v1 way (`mod_alloc`, `mod_call`, `mod_free`), and
/// its answer is read the same; one that fits exactly still goes through the inbox.
#[test]
fn an_event_larger_than_the_inbox_uses_the_v1_path() {
    let module = abi2(&[("(i64.const 1024) ;; the inbox capacity", "(i64.const 16) ;; the inbox capacity")]);
    let Ok((mut instance, _)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    let large = vec![7u8; 100];
    let answer = instance.call(Hook::Month, &large, Lend::Sim(&mut Recorder::default())).expect("it finishes");
    assert_eq!(answer.bytes, b"OK!");
    assert_eq!((instance.global("calls"), instance.global("calls2")), (1, 0));
    assert_eq!(instance.global("allocs"), 1);
    assert_eq!(instance.global("frees"), 2, "the event's block and the answer");
    assert_eq!(instance.global("last_length"), 100);

    let exact = vec![9u8; 16];
    let answer = instance.call(Hook::Month, &exact, Lend::Sim(&mut Recorder::default())).expect("it finishes");
    assert_eq!(answer.bytes, b"OK!");
    assert_eq!((instance.global("calls"), instance.global("calls2")), (1, 1));
    assert_eq!(instance.global("first_byte"), 9);
}

/// Behaviour: a guest with no `mod_abi` speaks v1 and answers as it always did.
#[test]
fn a_v1_guest_still_works() {
    let module = compile("echo");
    let Ok((mut instance, _)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    assert_eq!(instance.abi(), avenue_mod_api::abi::ABI_V1);
    let answer = instance.call(Hook::Month, &[1, 2, 3], Lend::Sim(&mut Recorder::default())).expect("it finishes");
    assert_eq!(answer.bytes, b"OK!");
}

/// Behaviour: a v2 answer that points past the guest's memory cuts the call with a trap; nothing panics.
#[test]
fn an_answer_outside_guest_memory_is_refused_in_v2() {
    let module =
        abi2(&[("(i64.const 2048) ;; the answer's address", "(i64.const 4294967291) ;; the answer's address")]);
    let Ok((mut instance, _)) = WasmInstance::start(&module) else { panic!("the guest starts") };
    let Err(cut) = instance.call(Hook::Month, &month(), Lend::Sim(&mut Recorder::default())) else {
        panic!("the call is cut")
    };
    assert!(matches!(&cut.cause, CutCause::Trap(reason) if reason.contains("outside its memory")), "{cut:?}");
}

/// Behaviour: a guest that answers a revision this host does not know is called the v1 way when it has `mod_call`.
#[test]
fn an_unknown_abi_revision_falls_back_to_v1() {
    for revision in ["i32.const 3 ;; the revision", "i32.const 0 ;; the revision"] {
        let module = abi2(&[("i32.const 2 ;; the revision", revision)]);
        let Ok((mut instance, _)) = WasmInstance::start(&module) else { panic!("the guest starts") };
        assert_eq!(instance.abi(), avenue_mod_api::abi::ABI_V1, "{revision}");
        let answer = instance.call(Hook::Month, &month(), Lend::Sim(&mut Recorder::default())).expect("it finishes");
        assert_eq!(answer.bytes, b"OK!");
        assert_eq!((instance.global("calls"), instance.global("calls2")), (1, 0));
    }
}

/// Behaviour: a guest of an unknown revision without `mod_call` does not start, with `AbiNotServed`; a revision 2
/// guest without `mod_call` lacks the export its large events need.
#[test]
fn an_unknown_abi_revision_without_v1_is_refused() {
    let no_v1 = ("(func (export \"mod_call\")", "(func");
    let module = abi2(&[("i32.const 2 ;; the revision", "i32.const 3 ;; the revision"), no_v1]);
    let error = WasmInstance::start(&module).err().expect("it does not start");
    assert!(matches!(error, WasmError::AbiNotServed { found: 3 }), "{error:?}");
    let error = WasmInstance::start(&abi2(&[no_v1])).err().expect("it does not start");
    assert!(matches!(error, WasmError::MissingExport("mod_call")), "{error:?}");
}
