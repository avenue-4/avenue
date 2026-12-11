//! The host side of the guest's imports: the numbered city reads answer in the guest's wire encoding, the typed
//! queries ride on the numbers from `FIRST_QUERY`, each command tag has its byte cap, and real guests see what an
//! oversized, undecodable or misplaced request costs them: a line in the log and nothing done, or a trap.

use std::fmt::Write as _;

use avenue_mod_api::query::{FIRST_QUERY, HeightField};
use avenue_mod_api::wire::to_bytes;
use avenue_mod_api::{
    CameraPose, CarInstance, CellRect, CellXZ, Command, Date, DrawHost, EconomyCommand, ExportCommand, Holder, Hook,
    JobId, JobKind, LogCommand, LotCommand, Money, OverlayCommand, Query, QueryReply, SettingValue, SimHost, SimView,
    StorageCommand, TerrainCommand, ZoneKind, ZoneType,
};

use super::*;
use crate::runtime::limits::Timing;
use crate::wasm::{CutCause, Engine, Lend, WasmInstance};

/// A city with known values that records what reaches it as a sim or draw host.
#[derive(Default)]
struct Recorder {
    commands: Vec<Command>,
    lines: Vec<String>,
    jobs: Vec<(JobKind, Vec<u8>)>,
    cars: Vec<CarInstance>,
}

impl SimView for Recorder {
    fn date(&self) -> Date {
        Date { day_number: 400, day: 4, month: 3, year: 2001 }
    }
    fn funds(&self) -> Money {
        Money(1234)
    }
    fn residential_population(&self) -> u32 {
        77
    }
    fn city_cells(&self) -> (u32, u32) {
        (64, 128)
    }
    fn zone_at(&self, cell: CellXZ) -> Option<ZoneType> {
        (cell == CellXZ { x: 1, z: 2 }).then_some(ZoneType(3))
    }
    fn setting(&self, key: &str) -> Option<SettingValue> {
        (key == "speed").then_some(SettingValue::Int(3))
    }
    fn attachment(&self, holder: Holder, name: &str) -> Option<Vec<u8>> {
        (holder == Holder::City && name == "note").then(|| vec![9, 9])
    }
    fn camera_pose(&self) -> Option<CameraPose> {
        Some(CameraPose::DEFAULT)
    }
    fn query(&self, query: &Query) -> QueryReply {
        match query {
            Query::SeaLevel => QueryReply::SeaLevel(12.5),
            // Far more than one answer may carry.
            Query::HeightField { .. } => QueryReply::HeightField(HeightField {
                origin: CellXZ { x: 0, z: 0 },
                width: 600,
                height: 500,
                heights: vec![0.0; 300_000],
            }),
            _ => QueryReply::Unsupported,
        }
    }
}

impl SimHost for Recorder {
    fn command(&mut self, command: Command) {
        self.commands.push(command);
    }
    fn rand(&mut self) -> u32 {
        77
    }
    fn log(&mut self, line: &str) {
        self.lines.push(line.to_owned());
    }
    fn spawn_job(&mut self, kind: JobKind, input: &[u8], _join_after_ticks: u32) -> JobId {
        self.jobs.push((kind, input.to_vec()));
        JobId(5)
    }
}

impl DrawHost for Recorder {
    fn car(&mut self, car: &CarInstance) {
        self.cars.push(*car);
    }
    fn log(&mut self, line: &str) {
        self.lines.push(line.to_owned());
    }
}

// ---- the numbered reads, the typed queries and the caps, without a guest -----------------------------------------

/// Behaviour: the city reads 0..=6 and 13 answer in the guest's encoding; an argument that does not decode, or
/// decodes with bytes left over, answers nothing, and the camera pose takes no argument at all.
#[test]
fn the_city_reads_answer_in_the_guests_encoding() {
    let view = Recorder::default();
    assert_eq!(answer(&view, QUERY_DATE, &[]), Some(encode(&view.date())));
    assert_eq!(answer(&view, QUERY_FUNDS, &[]), Some(encode(&Money(1234))));
    assert_eq!(answer(&view, QUERY_POPULATION, &[]), Some(encode(&77u32)));
    assert_eq!(answer(&view, QUERY_CITY_CELLS, &[]), Some(encode(&(64u32, 128u32))));

    let cell = encode(&CellXZ { x: 1, z: 2 });
    assert_eq!(answer(&view, QUERY_ZONE_AT, &cell), Some(encode(&Some(ZoneType(3)))));
    assert_eq!(answer(&view, QUERY_ZONE_AT, &encode(&CellXZ { x: 2, z: 2 })), Some(encode(&None::<ZoneType>)));
    assert_eq!(answer(&view, QUERY_ZONE_AT, &[1]), None, "too short");
    assert_eq!(answer(&view, QUERY_ZONE_AT, &[cell.as_slice(), &[0]].concat()), None, "a byte left over");

    let speed = encode(&"speed".to_owned());
    assert_eq!(answer(&view, QUERY_SETTING, &speed), Some(encode(&Some(SettingValue::Int(3)))));
    assert_eq!(answer(&view, QUERY_SETTING, &encode(&"other".to_owned())), Some(encode(&None::<SettingValue>)));
    assert_eq!(answer(&view, QUERY_SETTING, &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF]), None);

    let note = encode(&(Holder::City, "note".to_owned()));
    assert_eq!(answer(&view, QUERY_ATTACHMENT, &note), Some(encode(&Some(vec![9u8, 9]))));
    let elsewhere = encode(&(Holder::Lot(avenue_mod_api::ObjRef::from_raw(4)), "note".to_owned()));
    assert_eq!(answer(&view, QUERY_ATTACHMENT, &elsewhere), Some(encode(&None::<Vec<u8>>)));
    assert_eq!(answer(&view, QUERY_ATTACHMENT, &encode(&"note".to_owned())), None, "the holder is missing");

    assert_eq!(answer(&view, QUERY_CAMERA_POSE, &[]), Some(encode(&Some(CameraPose::DEFAULT))));
    assert_eq!(answer(&view, QUERY_CAMERA_POSE, &[0]), None);
}

/// Behaviour: a number from `FIRST_QUERY` up is the first byte of an encoded typed `Query`, the rest being its
/// argument; the reply is the view's, or `TooLarge` past the answer cap. A number no byte can hold, or bytes left
/// over, answer nothing.
#[test]
fn typed_queries_ride_on_the_numbers_from_the_first_query() {
    let view = Recorder::default();
    let sea = to_bytes(&Query::SeaLevel);
    assert_eq!(u32::from(sea[0]), FIRST_QUERY + 1);
    let reply = encode(&QueryReply::SeaLevel(12.5));
    assert_eq!(answer(&view, u32::from(sea[0]), &sea[1..]), Some(reply.clone()));
    assert_eq!(typed_answer(&view, &sea), Some(reply));
    assert_eq!(answer(&view, u32::from(sea[0]), &[0]), None, "a byte left over");

    let heights = to_bytes(&Query::HeightField { rect: CellRect { x0: 0, z0: 0, x1: 599, z1: 499 } });
    assert_eq!(u32::from(heights[0]), FIRST_QUERY);
    assert_eq!(answer(&view, FIRST_QUERY, &heights[1..]), Some(encode(&QueryReply::TooLarge)));
    assert!(encode(&view.query(&Query::SeaLevel)).len() <= ANSWER_BYTES);

    let clock = to_bytes(&Query::Clock);
    assert_eq!(typed_answer(&view, &clock), Some(encode(&QueryReply::Unsupported)));
    assert_eq!(answer(&view, 256 + u32::from(sea[0]), &[]), None, "the number is past a byte");
    assert_eq!(answer(&view, 255, &[]), None, "no query has that number");
    assert_eq!(typed_answer(&view, &[]), None);
}

/// Behaviour: the first byte of an encoded command is its group's tag, and the tag picks the cap: exports get the
/// most, the groups that carry many cells or values get the large cap, the rest (and a tag that cannot be read) the
/// small one.
#[test]
fn each_command_tag_has_its_byte_cap() {
    let rect = CellRect { x0: 0, z0: 0, x1: 1, z1: 1 };
    let cases: [(Command, u8, usize); 8] = [
        (Command::Batch(vec![]), command_tag::BATCH, LARGE_COMMAND_BYTES),
        (
            Command::Lots(LotCommand::PlaceZoneCells {
                zone: ZoneKind::ResidentialLow,
                cells: vec![],
                auto_streets: false,
            }),
            command_tag::LOTS,
            LARGE_COMMAND_BYTES,
        ),
        (Command::Terrain(TerrainCommand::Flatten { rect, height: 1.0 }), command_tag::TERRAIN, LARGE_COMMAND_BYTES),
        (Command::Overlay(OverlayCommand::ClearGridOverlay { id: 1 }), command_tag::OVERLAY, LARGE_COMMAND_BYTES),
        (
            Command::Export(ExportCommand::WriteFile { name: "a.csv".into(), bytes: vec![] }),
            command_tag::EXPORT,
            EXPORT_BYTES + 1024,
        ),
        (Command::Economy(EconomyCommand::Deposit(Money(1))), command_tag::ECONOMY, COMMAND_BYTES),
        (Command::Log(LogCommand::Info("x".into())), command_tag::LOG, COMMAND_BYTES),
        (Command::Storage(StorageCommand::RequestAutoSave), command_tag::STORAGE, COMMAND_BYTES),
    ];
    for (command, tag, cap) in cases {
        assert_eq!(to_bytes(&command)[0], tag, "{command:?}");
        assert_eq!(command_cap(Some(tag)), cap, "{command:?}");
    }
    assert_eq!(command_cap(None), COMMAND_BYTES);
    assert_eq!(command_cap(Some(200)), COMMAND_BYTES);
    const { assert!(COMMAND_BYTES < LARGE_COMMAND_BYTES && LARGE_COMMAND_BYTES < EXPORT_BYTES) };
}

/// Behaviour: a value the guest sends must be exactly one encoding: short bytes and bytes left over are refused.
#[test]
fn a_guest_value_must_be_exactly_one_encoding() {
    let bytes = encode(&0x0102_0304u32);
    assert_eq!(decode_all::<u32>(&bytes), Some(0x0102_0304));
    assert_eq!(decode_all::<u32>(&bytes[..3]), None);
    assert_eq!(decode_all::<u32>(&[bytes.as_slice(), &[0]].concat()), None);
    assert_eq!(decode_all::<Command>(&[]), None);
}

// ---- real guests -------------------------------------------------------------------------------------------------

/// Escapes bytes for a WebAssembly text data segment.
fn data(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "\\{byte:02x}");
        text
    })
}

/// A guest with 2 MiB of memory, the data segments `segments` (address, bytes), and `body` as `mod_call`.
fn guest(segments: &[(u32, Vec<u8>)], register: &str, body: &str) -> String {
    let segments = segments.iter().fold(String::new(), |mut text, (at, bytes)| {
        let _ = writeln!(text, "  (data (i32.const {at}) \"{}\")", data(bytes));
        text
    });
    format!(
        r#"(module
  (import "host" "command" (func $command (param i32 i32)))
  (import "host" "log" (func $log (param i32 i32)))
  (import "host" "rand" (func $rand (result i32)))
  (import "host" "spawn_job" (func $spawn_job (param i32 i32 i32 i32) (result i32)))
  (import "host" "view" (func $view (param i32 i32 i32) (result i32)))
  (import "host" "query" (func $query (param i32 i32) (result i32)))
  (import "host" "car" (func $car (param i32 i32)))
  (import "host" "cars" (func $cars (param i32 i32)))
  (import "host" "subscribe" (func $subscribe (param i32)))
  (memory (export "memory") 32)
{segments}  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x10000))
  (func (export "mod_register") {register})
  (func (export "mod_call") (param i32 i32 i32) (result i64) {body} (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32)))"#
    )
}

fn start(text: &str) -> Result<(Engine, WasmInstance), String> {
    start_in(text, Timing::Deterministic)
}

fn start_in(text: &str, timing: Timing) -> Result<(Engine, WasmInstance), String> {
    let engine = Engine::new(timing).expect("the engine is made");
    let module = engine.compile(&wat::parse_str(text).expect("valid text")).expect("it compiles");
    let (instance, _) = WasmInstance::start(&module).map_err(|error| error.to_string())?;
    Ok((engine, instance))
}

/// Runs `body` once as a sim call on `recorder`; the trap's text when it traps.
fn run_sim(segments: &[(u32, Vec<u8>)], body: &str, recorder: &mut Recorder) -> Result<(), String> {
    let (_engine, mut instance) = start(&guest(segments, "", body)).expect("the guest starts");
    match instance.call(Hook::Tick, &[], Lend::Sim(recorder)) {
        Ok(_) => Ok(()),
        Err(cut) => match cut.cause {
            CutCause::Trap(reason) => Err(reason),
            other => panic!("expected a trap, got {other:?}"),
        },
    }
}

fn run_draw(segments: &[(u32, Vec<u8>)], body: &str, recorder: &mut Recorder) -> Result<(), String> {
    let (_engine, mut instance) = start(&guest(segments, "", body)).expect("the guest starts");
    instance.call(Hook::TrafficDraw, &[], Lend::Draw(recorder)).map(|_| ()).map_err(|cut| format!("{:?}", cut.cause))
}

/// Traps unless `call` answers `expected`.
fn expect(call: &str, expected: u32) -> String {
    format!("(if (i32.ne {call} (i32.const {expected})) (then unreachable))")
}

fn over_cap_line(what: &str, length: usize, cap: usize) -> String {
    format!("{what} of {length} bytes is over the {cap} byte cap; it was dropped")
}

/// Behaviour: a command longer than its tag's cap is dropped before a byte of it is copied, with a line in the log,
/// and the guest goes on; one whose pointer cannot even be read is held to the smallest cap and dropped the same way.
#[test]
fn an_oversized_command_is_dropped_with_a_line_not_a_trap() {
    let over = COMMAND_BYTES + 1;
    let body =
        format!("(call $command (i32.const 0) (i32.const {over})) (call $command (i32.const -16) (i32.const {over}))");
    let mut recorder = Recorder::default();
    let economy = vec![command_tag::ECONOMY];
    assert_eq!(run_sim(&[(0, economy)], &body, &mut recorder), Ok(()));
    assert!(recorder.commands.is_empty());
    assert_eq!(recorder.lines, vec![over_cap_line("a command", over, COMMAND_BYTES); 2]);
}

/// Behaviour: a lots command or an export may be longer than the small cap: each is read under its own cap and
/// reaches the host whole.
#[test]
fn the_large_command_groups_pass_the_small_cap_whole() {
    let cells: Vec<CellXZ> = (0..9000).map(|i| CellXZ { x: i % 64, z: i / 64 }).collect();
    let zoning =
        Command::Lots(LotCommand::PlaceZoneCells { zone: ZoneKind::ResidentialLow, cells, auto_streets: true });
    let export = Command::Export(ExportCommand::WriteFile { name: "big.csv".into(), bytes: vec![7; COMMAND_BYTES] });
    let (zoning_bytes, export_bytes) = (to_bytes(&zoning), to_bytes(&export));
    assert!(zoning_bytes.len() > COMMAND_BYTES && export_bytes.len() > COMMAND_BYTES);
    let export_at = 0x10_0000;
    let body = format!(
        "(call $command (i32.const 0) (i32.const {})) (call $command (i32.const {export_at}) (i32.const {}))",
        zoning_bytes.len(),
        export_bytes.len()
    );
    let mut recorder = Recorder::default();
    let segments = [(0, zoning_bytes), (export_at, export_bytes)];
    assert_eq!(run_sim(&segments, &body, &mut recorder), Ok(()));
    assert_eq!(recorder.commands, [zoning, export]);
    assert!(recorder.lines.is_empty());
}

/// Behaviour: a command within its cap that does not decode, or decodes with bytes left over, is a broken guest:
/// the call traps and nothing reaches the host. The same bytes without the extra one are the control: they go
/// through.
#[test]
fn a_command_that_does_not_decode_exactly_traps() {
    let deposit = Command::Economy(EconomyCommand::Deposit(Money(5)));
    let valid = to_bytes(&deposit);
    let mut longer = valid.clone();
    longer.push(0);
    let garbage = vec![command_tag::ECONOMY, 0xFF, 0xFF, 0xFF];
    for (bytes, what) in [(garbage, "garbage"), (longer, "a byte left over")] {
        let body = format!("(call $command (i32.const 0) (i32.const {}))", bytes.len());
        let mut recorder = Recorder::default();
        run_sim(&[(0, bytes)], &body, &mut recorder).expect_err(what);
        assert!(recorder.commands.is_empty(), "{what}");
    }
    let body = format!("(call $command (i32.const 0) (i32.const {}))", valid.len());
    let mut recorder = Recorder::default();
    assert_eq!(run_sim(&[(0, valid)], &body, &mut recorder), Ok(()));
    assert_eq!(recorder.commands, [deposit]);
}

/// Behaviour: a job input over its cap gets no job (id 0) and a line; one within the cap reaches the sim host with
/// its kind and bytes and answers the host's id; with no sim host lent (a read-only view) there is no job either.
#[test]
fn a_job_input_over_its_cap_gets_no_job_and_a_line() {
    let over = JOB_INPUT_BYTES + 1;
    let body = format!(
        "{} {}",
        expect(&format!("(call $spawn_job (i32.const 2) (i32.const 0) (i32.const {over}) (i32.const 0))"), 0),
        expect("(call $spawn_job (i32.const 2) (i32.const 0) (i32.const 3) (i32.const 1))", 5),
    );
    let mut recorder = Recorder::default();
    assert_eq!(run_sim(&[(0, vec![4, 5, 6])], &body, &mut recorder), Ok(()));
    assert_eq!(recorder.jobs, [(JobKind(2), vec![4, 5, 6])]);
    assert_eq!(recorder.lines, [over_cap_line("a job input", over, JOB_INPUT_BYTES)]);

    let (_engine, mut instance) =
        start(&guest(&[], "", &expect("(call $spawn_job (i32.const 2) (i32.const 0) (i32.const 3) (i32.const 1))", 0)))
            .expect("the guest starts");
    let view = Recorder::default();
    assert!(instance.call(Hook::Tick, &[], Lend::View(&view)).is_ok(), "a view lend spawns nothing");
}

/// Behaviour: `rand` draws from the sim host; with only a draw host lent it answers 0 rather than trapping.
#[test]
fn rand_draws_only_from_a_sim_host() {
    let mut recorder = Recorder::default();
    assert_eq!(run_sim(&[], &expect("(call $rand)", 77), &mut recorder), Ok(()));
    assert_eq!(run_draw(&[], &expect("(call $rand)", 0), &mut recorder), Ok(()));
}

/// Behaviour: the arguments of `view`, `query` and `car` are held to the declaration cap: one byte more traps
/// before anything is read, so a guest cannot make the host copy a large argument.
#[test]
fn an_argument_over_the_declaration_cap_traps() {
    let over = DECLARATION_BYTES + 1;
    let calls = [
        format!("(drop (call $view (i32.const {QUERY_FUNDS}) (i32.const 0) (i32.const {over})))"),
        format!("(drop (call $query (i32.const 0) (i32.const {over})))"),
        format!("(call $car (i32.const 0) (i32.const {over}))"),
    ];
    for body in calls {
        run_sim(&[], &body, &mut Recorder::default()).expect_err(&body);
    }
    let at_cap = format!("(drop (call $view (i32.const {QUERY_FUNDS}) (i32.const 0) (i32.const {DECLARATION_BYTES})))");
    assert_eq!(run_sim(&[], &at_cap, &mut Recorder::default()), Ok(()), "the cap itself is allowed");
    let query_at_cap = format!("(drop (call $query (i32.const 0) (i32.const {DECLARATION_BYTES})))");
    assert_eq!(run_sim(&[], &query_at_cap, &mut Recorder::default()), Ok(()));
}

/// Behaviour: a typed query that is not one (zero bytes, or a number below `FIRST_QUERY`) answers an empty reply
/// rather than trapping; a real one answers its encoded length.
#[test]
fn a_query_that_is_not_one_answers_nothing() {
    let sea = to_bytes(&Query::SeaLevel);
    let reply = encode(&QueryReply::SeaLevel(12.5));
    let body = format!(
        "{} {} {}",
        expect("(call $query (i32.const 0) (i32.const 0))", 0),
        expect("(call $query (i32.const 64) (i32.const 1))", 0),
        expect(&format!("(call $query (i32.const 32) (i32.const {}))", sea.len()), u32::try_from(reply.len()).unwrap()),
    );
    let segments = [(32, sea), (64, vec![u8::try_from(QUERY_FUNDS).unwrap()])];
    assert_eq!(run_sim(&segments, &body, &mut Recorder::default()), Ok(()));
}

/// Behaviour: a log line is read only up to one byte past [`LOG_LINE_BYTES`] (enough for the host to cut and mark
/// it) whatever length the guest gives, bytes that are not UTF-8 become U+FFFD, and a draw call's lines go to the
/// draw host.
#[test]
fn log_lines_are_read_up_to_the_cap_and_repaired() {
    let long = vec![b'x'; 5000];
    let broken = vec![b'h', b'i', 0xFF, 0xFE];
    let body = "(call $log (i32.const 0) (i32.const 5000)) (call $log (i32.const 8192) (i32.const 4))";
    let segments = [(0, long), (8192, broken)];
    let mut recorder = Recorder::default();
    assert_eq!(run_sim(&segments, body, &mut recorder), Ok(()));
    assert_eq!(recorder.lines, ["x".repeat(LOG_LINE_BYTES + 1), "hi\u{FFFD}\u{FFFD}".to_owned()]);

    let mut drawn = Recorder::default();
    assert_eq!(run_draw(&segments, "(call $log (i32.const 8192) (i32.const 2))", &mut drawn), Ok(()));
    assert_eq!(drawn.lines, ["hi"]);
}

/// Behaviour: a car that does not decode traps; a decoded car reaches a draw host, and is dropped without a trap when
/// the call lent only a sim host.
#[test]
fn a_car_must_decode_and_reaches_only_a_draw_host() {
    let car = CarInstance { id: 9, x: 1.5, z: 2.5, lift: 0.0, heading: [0.0, 1.0], style: 2, parked: true, tint: 1 };
    let bytes = to_bytes(&car);
    let body = format!("(call $car (i32.const 0) (i32.const {}))", bytes.len());
    let mut drawn = Recorder::default();
    assert_eq!(run_draw(&[(0, bytes.clone())], &body, &mut drawn), Ok(()));
    assert_eq!(drawn.cars, [car]);

    let mut sim = Recorder::default();
    assert_eq!(run_sim(&[(0, bytes.clone())], &body, &mut sim), Ok(()));
    assert!(sim.cars.is_empty());

    let short = format!("(call $car (i32.const 0) (i32.const {}))", bytes.len() - 1);
    run_sim(&[(0, bytes)], &short, &mut sim).expect_err("a short car traps");
    assert!(sim.cars.is_empty());
}

/// Behaviour: subscribing to a hook number that names no hook stops the guest from starting.
#[test]
fn subscribing_to_a_hook_that_does_not_exist_stops_the_start() {
    let error = start(&guest(&[], "(call $subscribe (i32.const 100000))", "")).err().expect("it does not start");
    assert!(error.starts_with("the mod did not start"), "{error}");
    let known = format!("(call $subscribe (i32.const {}))", Hook::Tick.wire_id());
    assert!(start(&guest(&[], &known, "")).is_ok());
}

/// Behaviour: on a play engine, which counts no fuel, every host import that charges fuel in a deterministic run
/// (command, log, rand, view, query, spawn_job, car) still does its work instead of trapping on a missing fuel
/// counter. Why: play runs with the epoch as its only hang guard, so the host must not give or read fuel there.
#[test]
fn host_imports_work_on_a_fuel_free_engine() {
    let deposit = Command::Economy(EconomyCommand::Deposit(Money(5)));
    let command = to_bytes(&deposit);
    let sea = to_bytes(&Query::SeaLevel);
    let reply = encode(&QueryReply::SeaLevel(12.5));
    let body = format!(
        "(call $command (i32.const 0) (i32.const {})) (call $log (i32.const 64) (i32.const 2)) {} {} {} {}",
        command.len(),
        expect("(call $rand)", 77),
        expect(&format!("(call $view (i32.const {QUERY_FUNDS}) (i32.const 0) (i32.const 0))"), 8),
        expect(
            &format!("(call $query (i32.const 128) (i32.const {}))", sea.len()),
            u32::try_from(reply.len()).unwrap()
        ),
        expect("(call $spawn_job (i32.const 2) (i32.const 64) (i32.const 2) (i32.const 1))", 5),
    );
    let segments = [(0, command), (64, b"hi".to_vec()), (128, sea)];
    let (engine, mut instance) = start_in(&guest(&segments, "", &body), Timing::Play).expect("the guest starts");
    assert!(!engine.metered());
    let mut recorder = Recorder::default();
    let answer = instance.call(Hook::Tick, &[], Lend::Sim(&mut recorder)).map_err(|cut| cut.cause);
    assert_eq!(answer.map(|answer| answer.fuel_used), Ok(0));
    assert_eq!(recorder.commands, [deposit]);
    assert_eq!(recorder.lines, ["hi"]);
    assert_eq!(recorder.jobs, [(JobKind(2), b"hi".to_vec())]);

    let car = CarInstance { id: 9, x: 1.5, z: 2.5, lift: 0.0, heading: [0.0, 1.0], style: 2, parked: true, tint: 1 };
    let bytes = to_bytes(&car);
    let body = format!("(call $car (i32.const 0) (i32.const {}))", bytes.len());
    let (_engine, mut instance) = start_in(&guest(&[(0, bytes)], "", &body), Timing::Play).expect("the guest starts");
    let mut drawn = Recorder::default();
    assert!(instance.call(Hook::TrafficDraw, &[], Lend::Draw(&mut drawn)).is_ok());
    assert_eq!(drawn.cars, [car]);
}

/// Behaviour: one `cars` call hands a whole batch to the draw host in order: a `u32` count, then the cars. A count
/// over [`CARS_PER_CALL`] or bytes that do not match the count cut the call, and nothing of that batch arrives; the
/// cars past the per-call budget left by earlier calls are dropped. Why: one crossing per draw call instead of one
/// per car, with the same cap as `car`.
#[test]
fn cars_import_takes_a_batch() {
    let car = |id| CarInstance { id, x: 1.5, z: 2.5, lift: 0.0, heading: [0.0, 1.0], style: 2, parked: false, tint: 0 };
    assert_eq!(to_bytes(&car(1)).len(), CAR_BYTES);
    let batch = |cars: &[CarInstance], count: u32| {
        let mut bytes = to_bytes(&count);
        for one in cars {
            bytes.extend(to_bytes(one));
        }
        bytes
    };
    let three = batch(&[car(1), car(2), car(3)], 3);
    let body = format!("(call $cars (i32.const 0) (i32.const {}))", three.len());
    let mut drawn = Recorder::default();
    assert_eq!(run_draw(&[(0, three.clone())], &body, &mut drawn), Ok(()));
    assert_eq!(drawn.cars, [car(1), car(2), car(3)]);

    let short = format!("(call $cars (i32.const 0) (i32.const {}))", three.len() - 1);
    let mut drawn = Recorder::default();
    assert!(run_draw(&[(0, three.clone())], &short, &mut drawn).is_err(), "bytes that do not match the count");
    assert!(drawn.cars.is_empty());

    let mut trailing = three.clone();
    trailing.push(0);
    let long = format!("(call $cars (i32.const 0) (i32.const {}))", trailing.len());
    let mut drawn = Recorder::default();
    assert!(run_draw(&[(0, trailing)], &long, &mut drawn).is_err(), "bytes past the last car");
    assert!(drawn.cars.is_empty());

    let too_many = u32::try_from(CARS_PER_CALL + 1).unwrap();
    let over = batch(&[car(1)], too_many);
    let body = format!("(call $cars (i32.const 0) (i32.const {}))", over.len());
    let mut drawn = Recorder::default();
    assert!(run_draw(&[(0, over)], &body, &mut drawn).is_err(), "a count over the cap");
    assert!(drawn.cars.is_empty());

    // The budget is per call and shared with `car`: after CARS_PER_CALL - 1 single cars only one of the batch fits.
    let single = to_bytes(&car(9));
    let mut body = format!(
        "(local $i i32) (local.set $i (i32.const {})) (loop $on (call $car (i32.const 4096) (i32.const {})) \
         (local.set $i (i32.sub (local.get $i) (i32.const 1))) (br_if $on (local.get $i)))",
        CARS_PER_CALL - 1,
        single.len()
    );
    let _ = write!(body, " (call $cars (i32.const 0) (i32.const {}))", three.len());
    let mut drawn = Recorder::default();
    assert_eq!(run_draw(&[(0, three), (4096, single)], &body, &mut drawn), Ok(()));
    assert_eq!(drawn.cars.len(), CARS_PER_CALL);
    assert_eq!(drawn.cars.last(), Some(&car(1)));
}
