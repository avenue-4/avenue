//! The dispatch loops (`runtime/dispatch.rs`) with mods that do not all listen: a cancellable stops at the first
//! cancel and skips non-subscribers, a replacement takes the first answer, a gather joins the lists in load order and
//! cuts an oversized one, the lifecycle notices reach only subscribers, a UI action reaches only its owner, and a
//! wasm guest's answer bytes decode as the hook's answer (bytes that do not decode count as the default).

use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::{GATHER_ITEMS, Linked, ModWarning, Mods, Timing};
use avenue_mod_api::wire::to_bytes;
use avenue_mod_api::{
    CellRect, Date, EventAction, Flow, Hook, Hooks, KeyEvent, Money, MouseAction, MouseButton, MouseInputEvent,
    NetworkChangedEvent, NetworkSet, ObjRef, OrdinanceMonthlyEvent, QueryEvent, QueryLine, QueryTarget, Registrar,
    Scope, SimHost, SimView, UiActionEvent,
};
use zip::write::SimpleFileOptions;

use super::support::{
    ALL_CAPABILITIES, Recorder, deposit, entry, load, load_trusting, native, note, orders, paths, take_journal,
};

fn line(n: usize) -> QueryLine {
    QueryLine { section: "s".into(), label: format!("l{n}"), value: n.to_string() }
}

/// Lets everything through, answers no replacement, gathers more lines than the cap, and journals and deposits on
/// each lifecycle notice.
#[derive(Default)]
struct First;

impl Hooks for First {
    fn register(&self, r: &mut dyn Registrar) {
        for hook in [
            Hook::Key,
            Hook::MouseInput,
            Hook::OrdinanceMonthly,
            Hook::QueryLines,
            Hook::PluginsLoaded,
            Hook::RegionOpened,
            Hook::RegionClosed,
            Hook::CitySaveBegin,
            Hook::CitySaveEnd,
            Hook::NetworkChanged,
            Hook::UiAction,
        ] {
            r.subscribe(hook);
        }
    }
    fn key(&self, _host: &mut dyn SimHost, _e: &mut KeyEvent) -> Flow {
        note("a key");
        Flow::Continue
    }
    fn mouse_input(&self, _host: &mut dyn SimHost, _e: &mut MouseInputEvent) -> EventAction {
        note("a mouse");
        EventAction::Pass
    }
    fn ordinance_monthly(&self, _view: &dyn SimView, _e: &OrdinanceMonthlyEvent) -> Option<Money> {
        note("a monthly");
        None
    }
    fn query_lines(&self, _view: &dyn SimView, _e: &QueryEvent) -> Vec<QueryLine> {
        (0..GATHER_ITEMS + 44).map(line).collect()
    }
    fn plugins_loaded(&self, host: &mut dyn SimHost) {
        note("a plugins loaded");
        host.command(deposit(1));
    }
    fn region_opened(&self, host: &mut dyn SimHost) {
        note("a region opened");
        host.command(deposit(2));
    }
    fn region_closed(&self, host: &mut dyn SimHost) {
        note("a region closed");
        host.command(deposit(3));
    }
    fn city_save_begin(&self, host: &mut dyn SimHost) {
        note("a save begin");
        host.command(deposit(4));
    }
    fn city_save_end(&self, host: &mut dyn SimHost) {
        note("a save end");
        host.command(deposit(5));
    }
    fn network_changed(&self, host: &mut dyn SimHost, _e: &mut NetworkChangedEvent) {
        note("a network changed");
        host.command(deposit(6));
    }
    fn ui_action(&self, _host: &mut dyn SimHost, e: &mut UiActionEvent) {
        note(format!("a ui {} {}", e.id, e.scope.name()));
    }
}

/// Listens to nothing the tests send.
#[derive(Default)]
struct Quiet;

impl Hooks for Quiet {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }
}

/// Cancels, consumes, answers 5 and gathers two lines.
#[derive(Default)]
struct Decider;

impl Hooks for Decider {
    fn register(&self, r: &mut dyn Registrar) {
        for hook in [Hook::Key, Hook::MouseInput, Hook::OrdinanceMonthly, Hook::QueryLines] {
            r.subscribe(hook);
        }
    }
    fn key(&self, _host: &mut dyn SimHost, _e: &mut KeyEvent) -> Flow {
        note("c key");
        Flow::Cancel
    }
    fn mouse_input(&self, _host: &mut dyn SimHost, _e: &mut MouseInputEvent) -> EventAction {
        note("c mouse");
        EventAction::Consume
    }
    fn ordinance_monthly(&self, _view: &dyn SimView, _e: &OrdinanceMonthlyEvent) -> Option<Money> {
        note("c monthly");
        Some(Money(5))
    }
    fn query_lines(&self, _view: &dyn SimView, _e: &QueryEvent) -> Vec<QueryLine> {
        vec![line(1000), line(1001)]
    }
}

/// Would answer too, but loads last.
#[derive(Default)]
struct Last;

impl Hooks for Last {
    fn register(&self, r: &mut dyn Registrar) {
        for hook in [Hook::Key, Hook::MouseInput, Hook::OrdinanceMonthly] {
            r.subscribe(hook);
        }
    }
    fn key(&self, _host: &mut dyn SimHost, _e: &mut KeyEvent) -> Flow {
        note("d key");
        Flow::Continue
    }
    fn mouse_input(&self, _host: &mut dyn SimHost, _e: &mut MouseInputEvent) -> EventAction {
        note("d mouse");
        EventAction::Pass
    }
    fn ordinance_monthly(&self, _view: &dyn SimView, _e: &OrdinanceMonthlyEvent) -> Option<Money> {
        note("d monthly");
        Some(Money(9))
    }
}

/// `a_first`, `b_quiet`, `c_decider` and `d_last`, in that load order.
fn four(dir: &Path) -> Mods {
    let linked = vec![
        Linked { locales: &[], manifest: native("a_first", ALL_CAPABILITIES, ""), entry: entry::<First> },
        Linked { locales: &[], manifest: native("b_quiet", ALL_CAPABILITIES, ""), entry: entry::<Quiet> },
        Linked { locales: &[], manifest: native("c_decider", ALL_CAPABILITIES, ""), entry: entry::<Decider> },
        Linked { locales: &[], manifest: native("d_last", ALL_CAPABILITIES, ""), entry: entry::<Last> },
    ];
    load(dir, linked, &["a_first", "b_quiet", "c_decider", "d_last"], Timing::Deterministic)
}

fn key_event() -> KeyEvent {
    KeyEvent { code: 0x41, modifiers: 0, pressed: true, held: false, repeat: false, scope: Scope::City }
}

fn mouse_event() -> MouseInputEvent {
    MouseInputEvent {
        button: Some(MouseButton::Left),
        action: MouseAction::Down,
        x: 10.0,
        y: 20.0,
        dx: 0.0,
        dy: 0.0,
        wheel_delta: 0.0,
        modifiers: 0,
        scope: Scope::City,
    }
}

fn monthly_event() -> OrdinanceMonthlyEvent {
    OrdinanceMonthlyEvent { id: 0x42, date: Date::default() }
}

fn query_event() -> QueryEvent {
    QueryEvent { target: QueryTarget::Lot { id: ObjRef::from_raw(1) }, tooltip: false }
}

/// Behaviour: a cancellable hook goes through the subscribers in load order, skipping a loaded mod that does not
/// listen, and stops at the first `Cancel`: the mod after it is never called.
#[test]
fn a_cancellable_skips_non_subscribers_and_stops_at_the_first_cancel() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = four(dir.path());
    let mut out = Vec::new();
    assert_eq!(mods.key(&Recorder::default(), &mut key_event(), &mut out), Flow::Cancel);
    assert_eq!(take_journal(), ["a key", "c key"]);
    assert_eq!(mods.mouse_input(&Recorder::default(), &mut mouse_event(), &mut out), EventAction::Consume);
    assert_eq!(take_journal(), ["a mouse", "c mouse"], "an input answer stops the same way");
}

/// Behaviour: with no mod listening to the mouse, the input passes to the game and no mod is called.
#[test]
fn a_mouse_event_nobody_listens_to_passes_without_a_call() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked =
        vec![Linked { locales: &[], manifest: native("b_quiet", ALL_CAPABILITIES, ""), entry: entry::<Quiet> }];
    let mut mods = load(dir.path(), linked, &["b_quiet"], Timing::Deterministic);
    let calls = mods.stats("b_quiet").expect("loaded").calls;
    assert_eq!(mods.mouse_input(&Recorder::default(), &mut mouse_event(), &mut Vec::new()), EventAction::Pass);
    assert_eq!(mods.stats("b_quiet").expect("loaded").calls, calls);
    assert!(take_journal().is_empty());
}

/// Behaviour: a replacement asks the subscribers in load order and takes the first answer: a mod that answers
/// nothing passes, a non-subscriber is skipped, and the mod after the first answer is never asked.
#[test]
fn a_replacement_takes_the_first_answer_in_load_order() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = four(dir.path());
    let answer = mods.ordinance_monthly(&Recorder::default(), &monthly_event(), &mut Vec::new());
    assert_eq!(answer, Some(Money(5)));
    assert_eq!(take_journal(), ["a monthly", "c monthly"]);
}

/// Behaviour: a gather joins every subscriber's list in load order; one mod's list over [`GATHER_ITEMS`] is cut to
/// the cap, the cut is said in that mod's log, and the next mod's items still follow.
#[test]
fn a_gather_joins_the_lists_in_load_order_and_cuts_an_oversized_one() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = four(dir.path());
    let lines = mods.query_lines(&Recorder::default(), &query_event(), &mut Vec::new());
    assert_eq!(lines.len(), GATHER_ITEMS + 2);
    assert_eq!(lines[0], line(0));
    assert_eq!(lines[GATHER_ITEMS - 1], line(GATHER_ITEMS - 1));
    assert_eq!(&lines[GATHER_ITEMS..], [line(1000), line(1001)]);
    let log = mods.log_lines("a_first").join("\n");
    assert!(log.contains(&format!("{} answers are over the cap of {GATHER_ITEMS}", GATHER_ITEMS + 44)), "{log}");
    assert!(mods.log_lines("c_decider").is_empty(), "a list under the cap is not cut");
}

/// Behaviour: the lifecycle notices with no event (plugins loaded, region opened and closed, save begin and end) and
/// the network notice reach only their subscribers, and each one's commands leave in the order the notices came.
#[test]
fn the_lifecycle_notices_reach_only_subscribers_and_their_commands_leave_in_order() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = four(dir.path());
    let world = Recorder::default();
    let mut out = Vec::new();
    mods.notify_plugins_loaded(&world, &mut out);
    mods.notify_region_opened(&world, &mut out);
    mods.notify_region_closed(&world, &mut out);
    mods.notify_city_save_begin(&world, &mut out);
    mods.notify_city_save_end(&world, &mut out);
    let rect = CellRect { x0: 0, z0: 0, x1: 2, z1: 2 };
    mods.notify_network_changed(&world, &mut NetworkChangedEvent { rect, networks: NetworkSet::default() }, &mut out);
    assert_eq!(
        take_journal(),
        ["a plugins loaded", "a region opened", "a region closed", "a save begin", "a save end", "a network changed",]
    );
    let expected: Vec<_> = (1..=6).map(deposit).collect();
    assert_eq!(orders(&out), expected.iter().map(|command| ("a_first", command)).collect::<Vec<_>>());
    // The game does not call these yet: the load says so as a warning, and the subscription stands.
    let unwired: Vec<_> = mods
        .warnings()
        .iter()
        .filter_map(|warning| match warning {
            ModWarning::UnwiredHook { id, hook } if id.as_str() == "a_first" => Some(*hook),
            _ => None,
        })
        .collect();
    for hook in [Hook::PluginsLoaded, Hook::NetworkChanged, Hook::QueryLines] {
        assert!(unwired.contains(&hook), "{}", hook.name());
    }
    // The region screen's lifecycle is wired: no warning.
    for hook in [Hook::RegionOpened, Hook::RegionClosed] {
        assert!(!unwired.contains(&hook), "{}", hook.name());
    }
}

/// Behaviour: a UI action reaches only the mod it names, and carries the screen the game is on; a mod that is not
/// loaded, or loaded but not listening, gets nothing and the answer says so.
#[test]
fn a_ui_action_reaches_only_its_listening_owner_with_the_current_screen() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = four(dir.path());
    let world = Recorder::default();
    let mut out = Vec::new();
    let event = || UiActionEvent { action: 1, id: "go".into(), value: None, scope: Scope::City };
    assert!(!mods.ui_action_to(&world, "nobody", &mut event(), &mut out));
    assert!(!mods.ui_action_to(&world, "b_quiet", &mut event(), &mut out));
    assert!(take_journal().is_empty());
    mods.set_scope(Scope::Region);
    let mut sent = event();
    assert!(!mods.ui_action_to(&world, "a_first", &mut sent, &mut out), "a city-only mod is not called");
    assert_eq!(sent.scope, Scope::Region, "the event carries the screen");
    mods.set_scope(Scope::City);
    assert!(mods.ui_action_to(&world, "a_first", &mut event(), &mut out));
    assert_eq!(take_journal(), ["a ui go city"]);
}

/// Behaviour: a key with no binding and an element no mod registered trigger nothing.
#[test]
fn an_unbound_key_and_an_unknown_element_trigger_nothing() {
    take_journal();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = four(dir.path());
    let world = Recorder::default();
    let mut out = Vec::new();
    assert!(!mods.keybinding_pressed(&world, 0x41, 0, &mut out));
    let owner = av_mods::ModId::new("a_first").expect("a valid id");
    let input = av_mods::UiInput::Keybinding { id: "nothing".into() };
    assert!(!mods.ui_input(&world, &owner, &input, &mut out));
    assert!(take_journal().is_empty());
    assert!(out.is_empty());
}

/// Behaviour: with no mod loaded a tick is free: no step, no order.
#[test]
fn a_tick_with_no_mod_loaded_does_nothing() {
    let mut mods = Mods::none();
    let mut out = Vec::new();
    let mut event = avenue_mod_api::TickEvent { date: Date::default(), speed: 1 };
    mods.tick(&Recorder::default(), &mut event, 10.0, &mut out);
    assert!(out.is_empty());
    assert!(mods.load_order().is_empty());
}

// ---- a wasm guest's answers ----------------------------------------------------------------------------------------

/// Escapes bytes for a WebAssembly text data segment.
fn data(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "\\{byte:02x}");
        text
    })
}

/// A guest that subscribes to `Key`, `OrdinanceMonthly` and `QueryLines` and answers each with the given bytes.
fn answering_guest(key: &[u8], monthly: &[u8], lines: &[u8]) -> Vec<u8> {
    let packed = |at: u64, bytes: &[u8]| (at << 32) | u64::try_from(bytes.len()).expect("small");
    let (k, m, l) = (Hook::Key.wire_id(), Hook::OrdinanceMonthly.wire_id(), Hook::QueryLines.wire_id());
    let text = format!(
        r#"(module
  (import "host" "subscribe" (func $subscribe (param i32)))
  (memory (export "memory") 1)
  (data (i32.const 1024) "{key_data}")
  (data (i32.const 2048) "{monthly_data}")
  (data (i32.const 3072) "{lines_data}")
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x10000))
  (func (export "mod_register")
    (call $subscribe (i32.const {k}))
    (call $subscribe (i32.const {m}))
    (call $subscribe (i32.const {l})))
  (func (export "mod_call") (param $hook i32) (param i32 i32) (result i64)
    (if (i32.eq (local.get $hook) (i32.const {k})) (then (return (i64.const {key_packed}))))
    (if (i32.eq (local.get $hook) (i32.const {m})) (then (return (i64.const {monthly_packed}))))
    (if (i32.eq (local.get $hook) (i32.const {l})) (then (return (i64.const {lines_packed}))))
    (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32)))"#,
        key_data = data(key),
        monthly_data = data(monthly),
        lines_data = data(lines),
        key_packed = packed(1024, key),
        monthly_packed = packed(2048, monthly),
        lines_packed = packed(3072, lines),
    );
    wat::parse_str(text).expect("valid text")
}

/// Writes the package of the wasm mod `id`.
fn wasm_package(dir: &Path, id: &str, code: &[u8]) {
    let mods_dir = paths(dir).mods_dir;
    std::fs::create_dir_all(&mods_dir).expect("the folder is made");
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\ncapabilities = \
         {ALL_CAPABILITIES}\n"
    );
    let file = std::fs::File::create(mods_dir.join(format!("{id}.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, code)] {
        zip.start_file(entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
}

fn wasm_mods(dir: &Path, code: &[u8]) -> Mods {
    wasm_package(dir, "guest", code);
    let mods = load_trusting(dir, vec![], &["guest"], &["guest"], Timing::Deterministic);
    assert!(mods.is_running("guest"), "{:?}", mods.problems());
    mods
}

/// Behaviour: a wasm guest's answer travels as wire bytes: a `Cancel` byte stops the key, encoded money is the
/// ordinance's cost, and an encoded list of lines is what the gather returns.
#[test]
fn a_wasm_guests_answer_bytes_decode_as_the_hooks_answer() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let lines = vec![line(1), line(2)];
    let code = answering_guest(&to_bytes(&Flow::Cancel), &to_bytes(&Money(42)), &to_bytes(&lines));
    let mut mods = wasm_mods(dir.path(), &code);
    let world = Recorder::default();
    let mut out = Vec::new();
    assert_eq!(mods.key(&world, &mut key_event(), &mut out), Flow::Cancel);
    assert_eq!(mods.ordinance_monthly(&world, &monthly_event(), &mut out), Some(Money(42)));
    assert_eq!(mods.query_lines(&world, &query_event(), &mut out), lines);
    assert!(mods.is_running("guest"));
    assert_eq!(mods.stats("guest").expect("loaded").calls, 3);
}

/// Behaviour: answer bytes that do not decode are the hook's default, not a fault: the key goes on, no ordinance cost
/// is replaced, the gather adds nothing, and the guest keeps running.
#[test]
fn a_wasm_answer_that_does_not_decode_counts_as_the_default() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let garbage = [0xFF, 0xFF, 0xFF];
    let mut mods = wasm_mods(dir.path(), &answering_guest(&garbage, &garbage, &garbage));
    let world = Recorder::default();
    let mut out = Vec::new();
    assert_eq!(mods.key(&world, &mut key_event(), &mut out), Flow::Continue);
    assert_eq!(mods.ordinance_monthly(&world, &monthly_event(), &mut out), None);
    assert!(mods.query_lines(&world, &query_event(), &mut out).is_empty());
    assert!(mods.is_running("guest"));
}

/// Behaviour: an empty answer (a zero length) is the hook's default too.
#[test]
fn an_empty_wasm_answer_is_the_default() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = wasm_mods(dir.path(), &answering_guest(&[], &[], &[]));
    let world = Recorder::default();
    let mut out = Vec::new();
    assert_eq!(mods.key(&world, &mut key_event(), &mut out), Flow::Continue);
    assert_eq!(mods.ordinance_monthly(&world, &monthly_event(), &mut out), None);
    assert!(mods.query_lines(&world, &query_event(), &mut out).is_empty());
}
