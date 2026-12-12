//! The domain-owner hooks through the runtime (API 1.1 extension and lifecycle hooks the game raises for a city, a
//! save, a bridge drag, the region screen and the command line): who is called, in what order, with which answer,
//! and what a refused command of a mod comes back as (`CommandReceipt`, hook 74).

use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;

use av_mods::names::{MANIFEST_FILE, PACKAGE_EXTENSION, WASM_FILE};
use av_mods::site::{self, CliRefusal, Session};
use av_mods::{Linked, Mods, Timing};
use avenue_mod_api::support;
use avenue_mod_api::wire::to_bytes;
use avenue_mod_api::{
    BridgeSpanEvent, BudgetRecalculatingEvent, CellRect, CliCommandEvent, Command, CommandReceiptEvent,
    ConfirmAnsweredEvent, Date, Hook, Hooks, LotConfigId, LotEvent, ObjRef, ReceiptReason, RegionButtonEvent,
    Registrar, SimHost, StorageCommand, TickEvent, UiCommand, ZoneKind, command_op,
};
use zip::write::SimpleFileOptions;

use super::support::{Recorder, deposit, entry, load_trusting, native, note, orders, paths, take_journal};

/// What a guest built by [`guest`] does.
#[derive(Default)]
struct Guest {
    hooks: Vec<Hook>,
    /// The bytes it answers each listed hook with (none for the others).
    answers: Vec<(Hook, Vec<u8>)>,
    /// A hook whose call traps.
    trap: Option<Hook>,
    /// An ABI v2 guest with an inbox: it takes the batchable notices gathered.
    batching: bool,
}

/// The text of a wasm guest that subscribes to its hooks and logs every call it gets as
/// `"<hook> <input length> <first input byte>"`, each as 8 lowercase hex digits (`ffffffff` is a batch).
fn guest(spec: &Guest) -> Vec<u8> {
    let subscribe: String =
        spec.hooks.iter().map(|hook| format!("    (call $subscribe (i32.const {}))\n", hook.wire_id())).collect();
    let mut data = String::new();
    let mut answer = String::new();
    for (at, (hook, bytes)) in spec.answers.iter().enumerate() {
        let offset = 512 + 32 * at;
        let escaped = bytes.iter().fold(String::new(), |mut text, byte| {
            let _ = write!(text, "\\{byte:02x}");
            text
        });
        let _ = writeln!(data, "  (data (i32.const {offset}) \"{escaped}\")");
        let packed = (u64::try_from(offset).expect("small") << 32) | u64::try_from(bytes.len()).expect("small");
        let _ = writeln!(
            answer,
            "    (if (i32.eq (local.get $hook) (i32.const {})) (then (return (i64.const {packed}))))",
            hook.wire_id()
        );
    }
    let trap = spec.trap.map_or(String::new(), |hook| {
        format!("    (if (i32.eq (local.get $hook) (i32.const {})) (then (unreachable)))\n", hook.wire_id())
    });
    let abi = if spec.batching {
        r#"  (func (export "mod_abi") (result i32) (i32.const 0x10002))
  (func (export "mod_inbox") (result i64) (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const 65536)))
  (func (export "mod_call2") (param $hook i32) (param $length i32) (result i64)
    (call $on (local.get $hook) (i32.const 1024) (local.get $length)))"#
    } else {
        ""
    };
    let text = format!(
        r#"(module
  (import "host" "subscribe" (func $subscribe (param i32)))
  (import "host" "log" (func $log (param i32 i32)))
  (memory (export "memory") 3)
{data}  (func (export "mod_api") (result i32) (i32.const 0x10001))
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 69632))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_register")
{subscribe}  )
  (func $hex (param $at i32) (param $value i32)
    (local $i i32)
    (local $nibble i32)
    (loop $digit
      (local.set $nibble
        (i32.and
          (i32.shr_u (local.get $value) (i32.sub (i32.const 28) (i32.mul (local.get $i) (i32.const 4))))
          (i32.const 15)))
      (i32.store8 (i32.add (local.get $at) (local.get $i))
        (i32.add (local.get $nibble)
          (select (i32.const 48) (i32.const 87) (i32.lt_u (local.get $nibble) (i32.const 10)))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $digit (i32.lt_u (local.get $i) (i32.const 8)))))
  (func $on (param $hook i32) (param $input i32) (param $length i32) (result i64)
    (call $hex (i32.const 256) (local.get $hook))
    (i32.store8 (i32.const 264) (i32.const 32))
    (call $hex (i32.const 265) (local.get $length))
    (i32.store8 (i32.const 273) (i32.const 32))
    (call $hex (i32.const 274)
      (select (i32.load8_u (local.get $input)) (i32.const 0) (i32.ge_u (local.get $length) (i32.const 1))))
    (call $log (i32.const 256) (i32.const 26))
{trap}{answer}    (i64.const 0))
{abi}
  (func (export "mod_call") (param $hook i32) (param $input i32) (param $length i32) (result i64)
    (call $on (local.get $hook) (local.get $input) (local.get $length)))
  (func (export "mod_job") (param i32 i32 i32)))"#
    );
    wat::parse_str(text).expect("valid text")
}

/// Writes the package of the wasm mod `id` with `capabilities` (a TOML list).
fn wasm_package(dir: &Path, id: &str, capabilities: &str, code: &[u8]) {
    let mods_dir = paths(dir).mods_dir;
    std::fs::create_dir_all(&mods_dir).expect("the folder is made");
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"wasm\"\ncapabilities = \
         {capabilities}\n"
    );
    let file = std::fs::File::create(mods_dir.join(format!("{id}.{PACKAGE_EXTENSION}"))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(MANIFEST_FILE, manifest.as_bytes()), (WASM_FILE, code)] {
        zip.start_file(entry, SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
}

/// Loads the native mods and the wasm guests `(id, capabilities, guest)`, every one on and trusted, and checks they
/// all run.
fn start(dir: &Path, linked: Vec<Linked>, guests: &[(&str, &str, Guest)], timing: Timing) -> Mods {
    let mut ids: Vec<&str> = linked.iter().map(|linked| linked.manifest.split('"').nth(1).expect("an id")).collect();
    for (id, capabilities, spec) in guests {
        wasm_package(dir, id, capabilities, &guest(spec));
        ids.push(id);
    }
    let mods = load_trusting(dir, linked, &ids, &ids, timing);
    for id in &ids {
        assert!(mods.is_running(id), "{id}: {:?}", mods.problems());
    }
    mods
}

/// The hook (first field) of each line a guest logged, in order.
fn logged(mods: &Mods, id: &str) -> Vec<String> {
    mods.log_lines(id).iter().filter(|line| line.len() == 26).map(|line| (*line).to_owned()).collect()
}

fn line(hook: u32, length: usize, first: u8) -> String {
    format!("{hook:08x} {length:08x} {first:08x}")
}

fn linked(id: &str, capabilities: &str, entry: fn() -> avenue_mod_api::NativeMod) -> Linked {
    Linked { locales: &[], manifest: native(id, capabilities, ""), entry }
}

#[derive(Default)]
struct ReadyNote;

impl Hooks for ReadyNote {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::CityReady);
    }
    fn city_ready(&self, _host: &mut dyn SimHost) {
        note("a_ready city_ready");
    }
}

#[derive(Default)]
struct OpenedNote;

impl Hooks for OpenedNote {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::CityOpened);
    }
    fn city_opened(&self, _host: &mut dyn SimHost) {
        note("b_quiet city_opened");
    }
}

/// Behaviour: `CityReady` reaches a native subscriber and a wasm subscriber once each, and a mod listening to
/// another lifecycle hook hears nothing. Why: the city-ready fixes (restored year-to-date income) run exactly once
/// per opened city, and native mods must not be left out of a lifecycle hook the guests get.
#[test]
fn city_ready_reaches_native_and_wasm_subscribers_once() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let natives = vec![linked("a_ready", "[]", entry::<ReadyNote>), linked("b_quiet", "[]", entry::<OpenedNote>)];
    let guests = [("c_guest", "[]", Guest { hooks: vec![Hook::CityReady], ..Guest::default() })];
    let mut mods = start(dir.path(), natives, &guests, Timing::Deterministic);
    take_journal();
    let mut out = Vec::new();
    mods.notify_city_ready(&Recorder::default(), &mut out);
    assert_eq!(take_journal(), ["a_ready city_ready"]);
    assert_eq!(logged(&mods, "c_guest"), [line(Hook::CityReady.wire_id(), 0, 0)]);
    assert!(out.is_empty());
}

#[derive(Default)]
struct SavedNote;

impl Hooks for SavedNote {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::CitySaved);
    }
    fn city_saved(&self, _host: &mut dyn SimHost, e: &mut avenue_mod_api::CitySavedEvent) {
        note(format!("saved {}", e.ok));
    }
}

fn lot_event() -> LotEvent {
    LotEvent {
        lot: ObjRef::from_raw(7),
        rect: CellRect { x0: 1, z0: 1, x1: 2, z1: 2 },
        zone: ZoneKind::ResidentialLow,
        lot_config: LotConfigId(3),
    }
}

/// Behaviour: before `CitySaved` goes out, a batching guest that does not listen to it gets the notice it had
/// gathered; the save's `ok` reaches a native and a wasm subscriber as false, then as true. Why: a save collects
/// what every mod did up to it, and an autosave mod must tell a failed save from a written one.
#[test]
fn city_saved_flushes_waiting_notices_first_and_carries_ok() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let natives = vec![linked("n_saved", "[]", entry::<SavedNote>)];
    let guests = [
        ("g_batch", "[\"sim-read\"]", Guest { hooks: vec![Hook::LotDeveloped], batching: true, ..Guest::default() }),
        ("h_saved", "[]", Guest { hooks: vec![Hook::CitySaved], ..Guest::default() }),
    ];
    let mut mods = start(dir.path(), natives, &guests, Timing::Deterministic);
    take_journal();
    let world = Recorder::default();
    let mut out = Vec::new();
    mods.lot_developed(&world, &mut lot_event(), &mut out);
    assert!(logged(&mods, "g_batch").is_empty(), "the notice waits in the guest's batch");
    mods.notify_city_saved(&world, false, &mut out);
    let batch = logged(&mods, "g_batch");
    assert_eq!(batch.len(), 1, "{batch:?}");
    assert!(batch[0].starts_with("ffffffff "), "{batch:?}");
    assert_eq!(take_journal(), ["saved false"]);
    mods.notify_city_saved(&world, true, &mut out);
    assert_eq!(take_journal(), ["saved true"]);
    let saved = Hook::CitySaved.wire_id();
    assert_eq!(logged(&mods, "h_saved"), [line(saved, 1, 0), line(saved, 1, 1)]);
    assert_eq!(logged(&mods, "g_batch").len(), 1, "nothing more was waiting");
}

#[derive(Default)]
struct Spender;

impl Hooks for Spender {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::BudgetRecalculating);
    }
    fn budget_recalculating(&self, host: &mut dyn SimHost, e: &mut BudgetRecalculatingEvent) {
        note(format!("recalculating {:?}", e.department));
        host.command(deposit(25));
    }
}

/// Behaviour: `BudgetRecalculating` is delivered inside the site's call: the deposit a subscriber sends is in the
/// orders when the call returns, while the same command from a mod without the `funds` capability is dropped with
/// the reason in its log. Why: the budget pass reads the books right after the hook, so what a mod changes must
/// already be there; a hook does not lift the capability check of what it sends.
#[test]
fn budget_recalculating_is_delivered_inside_the_call() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let natives = vec![linked("a_rich", "[\"funds\"]", entry::<Spender>), linked("b_poor", "[]", entry::<Spender>)];
    let mut mods = start(dir.path(), natives, &[], Timing::Deterministic);
    take_journal();
    let mut out = Vec::new();
    let mut event = BudgetRecalculatingEvent { date: Date::default(), department: Some(4) };
    mods.budget_recalculating(&Recorder::default(), &mut event, &mut out);
    assert_eq!(take_journal(), ["recalculating Some(4)", "recalculating Some(4)"]);
    assert_eq!(orders(&out), [("a_rich", &deposit(25))]);
    let wanted = "the economy command was dropped: the manifest does not list the capability \"funds\"";
    assert!(mods.log_lines("b_poor").contains(&wanted), "{:?}", mods.log_lines("b_poor"));
}

fn span() -> BridgeSpanEvent {
    BridgeSpanEvent { steps: Vec::new() }
}

/// Behaviour: of guests answering nothing, 5 and 3 in load order the far abutment is 5 and the third is never asked;
/// with only the guest that answers nothing the game keeps its own walk (`None`). Why: a bridge has one far
/// abutment, so the first mod in load order that places it decides.
#[test]
fn bridge_far_abutment_first_answer_wins_and_none_leaves_the_game() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let answering = |answer: Vec<u8>| Guest {
        hooks: vec![Hook::BridgeFarAbutment],
        answers: vec![(Hook::BridgeFarAbutment, answer)],
        ..Guest::default()
    };
    let guests = [
        ("a_none", "[]", answering(Vec::new())),
        ("b_five", "[]", answering(to_bytes(&5_u32))),
        ("c_three", "[]", answering(to_bytes(&3_u32))),
    ];
    let mut mods = start(dir.path(), Vec::new(), &guests, Timing::Deterministic);
    assert_eq!(mods.bridge_far_abutment(&Recorder::default(), &span()), Some(5));
    let calls = |mods: &Mods, id: &str| mods.stats(id).expect("loaded").calls;
    assert_eq!((calls(&mods, "a_none"), calls(&mods, "b_five"), calls(&mods, "c_three")), (1, 1, 0));

    let alone = tempfile::tempdir().expect("a temp folder");
    let mut mods = start(alone.path(), Vec::new(), &[("a_none", "[]", answering(Vec::new()))], Timing::Deterministic);
    assert_eq!(mods.bridge_far_abutment(&Recorder::default(), &span()), None);
    assert_eq!(calls(&mods, "a_none"), 1);
}

/// Registers the region button `BUTTON` when enabled and notes every press and answer it gets.
#[derive(Default)]
struct Buttons<const BUTTON: char>;

impl<const BUTTON: char> Hooks for Buttons<BUTTON> {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Enabled);
        r.subscribe(Hook::RegionButtonPressed);
        r.subscribe(Hook::ConfirmAnswered);
    }
    fn enabled(&self, host: &mut dyn SimHost) {
        let id = BUTTON.to_string();
        host.command(Command::Ui(UiCommand::RegisterRegionButton { id: id.clone(), label: id, enabled: true }));
        host.command(Command::Ui(UiCommand::ShowConfirm { id: format!("ask-{BUTTON}"), text: "Sure?".to_owned() }));
    }
    fn region_button_pressed(&self, _host: &mut dyn SimHost, e: &mut RegionButtonEvent) {
        note(format!("{BUTTON} pressed {}", e.id));
    }
    fn confirm_answered(&self, _host: &mut dyn SimHost, e: &mut ConfirmAnsweredEvent) {
        note(format!("{BUTTON} answered {} {}", e.id, e.yes));
    }
}

/// Two mods, `a` with button `a` and `b` with button `b`, both enabled.
fn two_owners(dir: &Path) -> Mods {
    let natives = vec![linked("a", "[\"ui\"]", entry::<Buttons<'a'>>), linked("b", "[\"ui\"]", entry::<Buttons<'b'>>)];
    let mut mods = start(dir, natives, &[], Timing::Play);
    mods.notify_enabled(&Recorder::default(), &mut Vec::new());
    assert_eq!(mods.ui_state().region_buttons().len(), 2);
    assert_eq!(mods.ui_state().pending_confirms().len(), 2);
    take_journal();
    mods
}

/// Behaviour: pressing `a`'s button reaches `a` only; the same button id named under owner `b`, or under a mod
/// that is not loaded, reaches nobody and is answered `false`. Why: a region button starts its owner's job (a whole
/// region conversion), so a press must never reach a mod that did not register it.
#[test]
fn region_button_reaches_only_its_owner() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = two_owners(dir.path());
    let world = Recorder::default();
    let mut out = Vec::new();
    let mut press = |mods: &mut Mods, owner: &str| {
        mods.region_button_pressed_to(&world, owner, &mut RegionButtonEvent { id: "a".to_owned() }, &mut out)
    };
    assert!(press(&mut mods, "a"));
    assert_eq!(take_journal(), ["a pressed a"]);
    assert!(!press(&mut mods, "b"), "b has no button a");
    assert!(!press(&mut mods, "ghost"));
    assert!(take_journal().is_empty());
}

/// Behaviour: answering `a`'s question reaches `a` once and takes it off the pending list; a second answer, or an
/// answer naming `b` as the owner of `a`'s question, is refused and reaches nobody, and `b`'s question stays.
/// Why: a question is answered once (a double click must not start two conversions), and only by its owner.
#[test]
fn a_confirm_is_answered_once() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = two_owners(dir.path());
    let world = Recorder::default();
    let mut out = Vec::new();
    let mut answer = |mods: &mut Mods, owner: &str, id: &str| {
        let mut event = ConfirmAnsweredEvent { id: id.to_owned(), yes: true };
        mods.confirm_answered_to(&world, owner, &mut event, &mut out)
    };
    assert!(!answer(&mut mods, "b", "ask-a"), "b does not own a's question");
    assert!(take_journal().is_empty());
    assert!(answer(&mut mods, "a", "ask-a"));
    assert_eq!(take_journal(), ["a answered ask-a true"]);
    let pending: Vec<(&str, &str)> =
        mods.ui_state().pending_confirms().iter().map(|c| (c.owner.as_str(), c.spec.id.as_str())).collect();
    assert_eq!(pending, [("b", "ask-b")]);
    assert!(!answer(&mut mods, "a", "ask-a"), "already answered");
    assert!(take_journal().is_empty());
}

/// Behaviour: the command line goes to the named mod only and its answer is the exit code; a mod that answers
/// nothing declines, one that does not listen is not subscribed, an unknown mod is not running, and a mod that traps
/// is faulted, its call cut like any trapped call. Why: `avenue --mod-run <id>` maps each case to its own exit code,
/// and a conversion must not start in every mod that has a command line.
#[test]
fn cli_command_goes_to_the_named_mod_with_its_exit_code() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let cli = |answers: Vec<(Hook, Vec<u8>)>, trap: Option<Hook>| Guest {
        hooks: vec![Hook::CliCommand],
        answers,
        trap,
        ..Guest::default()
    };
    let guests = [
        ("a_ok", "[]", cli(vec![(Hook::CliCommand, to_bytes(&3_i32))], None)),
        ("b_none", "[]", cli(Vec::new(), None)),
        ("c_trap", "[]", cli(Vec::new(), Some(Hook::CliCommand))),
        ("d_plain", "[]", Guest { hooks: vec![Hook::CityReady], ..Guest::default() }),
    ];
    let mut mods = start(dir.path(), Vec::new(), &guests, Timing::Play);
    let world = Recorder::default();
    let event = CliCommandEvent { args: vec!["convert".to_owned(), "r1".to_owned()] };
    let mut out = Vec::new();
    assert_eq!(mods.cli_command_to(&world, "a_ok", &event, &mut out), Ok(3));
    assert_eq!(mods.cli_command_to(&world, "b_none", &event, &mut out), Err(CliRefusal::Declined));
    assert_eq!(mods.cli_command_to(&world, "d_plain", &event, &mut out), Err(CliRefusal::NotSubscribed));
    assert_eq!(mods.cli_command_to(&world, "ghost", &event, &mut out), Err(CliRefusal::NotRunning));
    assert_eq!(mods.cli_command_to(&world, "c_trap", &event, &mut out), Err(CliRefusal::Faulted));
    assert_eq!(mods.stats("c_trap").expect("loaded").cuts, 1, "the trap is a cut call");
    assert!(mods.log_lines("c_trap").iter().any(|line| line.starts_with("a call was cut: it trapped")));
    let calls = |id: &str| mods.stats(id).expect("loaded").calls;
    assert_eq!((calls("a_ok"), calls("b_none"), calls("d_plain")), (1, 1, 0));
    let event_bytes = to_bytes(&event);
    assert_eq!(logged(&mods, "a_ok"), [line(Hook::CliCommand.wire_id(), event_bytes.len(), event_bytes[0])]);
}

/// Asks for a save when the city is ready and notes every receipt it gets.
#[derive(Default)]
struct Saver;

impl Hooks for Saver {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::CityReady);
        r.subscribe(Hook::CommandReceipt);
    }
    fn city_ready(&self, host: &mut dyn SimHost) {
        host.command(Command::Storage(StorageCommand::RequestAutoSave));
        host.command(deposit(9));
    }
    fn command_receipt(&self, _host: &mut dyn SimHost, e: &mut CommandReceiptEvent) {
        note(format!("receipt {} {:#06x} {:?} {:?}", e.system.0, e.command, e.status(), e.reason()));
    }
}

fn tick() -> TickEvent {
    TickEvent { date: Date::default(), speed: 1 }
}

/// Behaviour: in a deterministic run an autosave request is refused in the mod's call, and after the next step the
/// mod gets one `CommandReceipt` with system 0, the command's op id and the reason `LiveOnly`; the deposit it sent in
/// the same call is carried on and gets no receipt. Why: an autosave mod that never hears of the refusal would take
/// the player's next save for its own.
#[test]
fn a_refused_command_comes_back_as_a_receipt_with_its_reason() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let natives = vec![linked("saver", "[\"persistence\", \"funds\"]", entry::<Saver>)];
    let mut mods = start(dir.path(), natives, &[], Timing::Deterministic);
    take_journal();
    let world = Recorder::default();
    let mut out = Vec::new();
    mods.notify_city_ready(&world, &mut out);
    assert_eq!(orders(&out), [("saver", &deposit(9))]);
    assert!(take_journal().is_empty(), "the receipt waits for the step");
    mods.tick(&world, &mut tick(), f32::INFINITY, &mut out);
    let op = command_op(&Command::Storage(StorageCommand::RequestAutoSave));
    assert_eq!(op, 0x1002);
    assert_eq!(take_journal(), [format!("receipt 0 {op:#06x} Some(Refused) Some(LiveOnly)")]);
    mods.tick(&world, &mut tick(), f32::INFINITY, &mut out);
    assert!(take_journal().is_empty(), "a receipt is delivered once");
}

/// Behaviour: a command the game refuses with a reason the support table names (here `needs an open city`, as the
/// region view answers a city command) comes back to its sender as a `NoCity` receipt after the next step, through
/// the installed session; a refusal whose text names no reason only reaches the log. Why: the guest must be able to
/// react in code to the refusals it can expect, without parsing log text.
#[test]
fn a_game_refusal_with_a_known_reason_comes_back_as_a_receipt() {
    let _one = super::site::ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for (refusal, expected) in [(support::NEEDS_CITY, Some(ReceiptReason::NoCity)), ("the bond was refused", None)] {
        let dir = tempfile::tempdir().expect("a temp folder");
        let natives = vec![linked("saver", "[\"persistence\", \"funds\"]", entry::<Saver>)];
        let mods = start(dir.path(), natives, &[], Timing::Play);
        take_journal();
        site::install(Session { mods, world: Box::new(Recorder { refuse: Some(refusal), ..Recorder::default() }) });
        site::city_ready();
        site::tick(tick, f32::INFINITY);
        let session = site::uninstall().expect("installed");
        let receipts: Vec<String> = take_journal();
        match expected {
            Some(reason) => {
                let save = command_op(&Command::Storage(StorageCommand::RequestAutoSave));
                let deposit = command_op(&deposit(9));
                let wanted = [save, deposit].map(|op| format!("receipt 0 {op:#06x} Some(Refused) Some({reason:?})"));
                assert_eq!(receipts, wanted, "one receipt per refused command, in the order they were sent");
            }
            None => assert!(receipts.is_empty(), "{receipts:?}"),
        }
        let logged = format!("a command was not carried out: {refusal}");
        assert!(session.mods.log_lines("saver").contains(&logged.as_str()), "{:?}", session.mods.log_lines("saver"));
    }
}

/// Asks, in a budget pass, to remove a line of the power department, and notes every receipt it gets.
#[derive(Default)]
struct Trimmer;

const POWER_LINE: Command = Command::Economy(avenue_mod_api::EconomyCommand::RemoveLineItem { department: 3, item: 1 });

impl Hooks for Trimmer {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::BudgetRecalculating);
        r.subscribe(Hook::CommandReceipt);
    }
    fn budget_recalculating(&self, host: &mut dyn SimHost, _e: &mut BudgetRecalculatingEvent) {
        host.command(POWER_LINE);
    }
    fn command_receipt(&self, _host: &mut dyn SimHost, e: &mut CommandReceiptEvent) {
        note(format!("receipt {} {:#06x} status {} reason {}", e.system.0, e.command, e.status, e.reason));
    }
}

/// Behaviour: a `RemoveLineItem` the game refuses because the line is one a simulator keeps
/// ([`support::SIMULATOR_LINE`]) comes back to its sender after the next step as a refused receipt: system 0, op
/// `0x0607` (economy, variant 7), reason byte 12 (`SimulatorLine`). Why: a guest learns which lines it may not
/// remove from the receipt and stops asking for them, instead of sending the same refused command every budget pass.
#[test]
fn a_refused_line_removal_comes_back_as_a_simulator_line_receipt() {
    let _one = super::site::ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().expect("a temp folder");
    let natives = vec![linked("trimmer", "[\"sim-write\"]", entry::<Trimmer>)];
    let mods = start(dir.path(), natives, &[], Timing::Deterministic);
    take_journal();
    let world = Recorder { refuse: Some(support::SIMULATOR_LINE), ..Recorder::default() };
    site::install(Session { mods, world: Box::new(world) });
    site::budget_recalculating(|| BudgetRecalculatingEvent { date: Date::default(), department: Some(3) });
    assert!(take_journal().is_empty(), "the receipt waits for the step");
    site::tick(tick, f32::INFINITY);
    let session = site::uninstall().expect("installed");
    assert_eq!(command_op(&POWER_LINE), 0x0607);
    assert_eq!(take_journal(), ["receipt 0 0x0607 status 1 reason 12"]);
    let logged = format!("a command was not carried out: {}", support::SIMULATOR_LINE);
    assert!(session.mods.log_lines("trimmer").contains(&logged.as_str()), "{:?}", session.mods.log_lines("trimmer"));
}
