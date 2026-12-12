//! One call of one mod ([`call_sim`], [`call_draw`]): who is called at all (running, not content, on its screen,
//! on its throttle beat), what a panic of any payload does to the mod and to the free camera it held, and how a wasm
//! call that is cut is logged, rebuilt from scratch and counted towards [`CUT_LIMIT`].

use std::panic::panic_any;
use std::sync::Arc;

use avenue_mod_api::{CameraMode, CarInstance, CellXZ, Date, DrawHost, Flow, Money, ObjRef, Scope, SimHost, ZoneType};

use super::*;
use crate::id::ModId;
use crate::runtime::mods::Mods;
use crate::runtime::registration::Registration;
use crate::wasm::Engine;

struct City;

impl WorldView for City {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(0)
    }
    fn residential_population(&self) -> u32 {
        0
    }
    fn city_cells(&self) -> (u32, u32) {
        (64, 64)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn saved_id(&self, _object: ObjRef) -> Option<u64> {
        None
    }
}

struct Nothing;

impl Hooks for Nothing {
    fn register(&self, _r: &mut dyn avenue_mod_api::Registrar) {}
}

fn deposit() -> Command {
    Command::Economy(avenue_mod_api::EconomyCommand::Deposit(Money(1)))
}

/// A host with one loaded mod, `probe`, that holds every capability the tests use.
struct Probe {
    mods: Mods,
    key: ModKey,
    /// Keeps a wasm guest's engine for as long as its instance.
    _engine: Option<Engine>,
}

impl Probe {
    fn with(instance: Instance, registration: Registration, engine: Option<Engine>) -> Probe {
        let mut mods = Mods::none();
        let mut loaded = LoadedMod::new(
            ModId::new("probe").expect("a valid id"),
            instance,
            registration,
            ModStatus::Loaded(RunState::Running),
            None,
        );
        loaded.capabilities = [Capability::Funds, Capability::SimRead, Capability::Camera].into_iter().collect();
        let key = mods.push_loaded(loaded);
        Probe { mods, key, _engine: engine }
    }

    fn native() -> Probe {
        Probe::with(Instance::Native(Arc::new(Nothing)), Registration::default(), None)
    }

    /// A wasm guest whose `mod_call` runs `body`.
    fn wasm(body: &str) -> Probe {
        let text = format!(
            r#"(module
  (memory (export "memory") 1)
  (global $calls (mut i32) (i32.const 0))
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x10000))
  (func (export "mod_register"))
  (func (export "mod_call") (param i32 i32 i32) (result i64) {body} (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32)))"#
        );
        let engine = Engine::new(Timing::Deterministic).expect("the engine is made");
        let module = engine.compile(&wat::parse_str(text).expect("valid text")).expect("it compiles");
        let (instance, registration) = crate::wasm::WasmInstance::start(&module).expect("the guest starts");
        let instance = Instance::Wasm { module, instance: Box::new(instance) };
        Probe::with(instance, registration, Some(engine))
    }

    fn loaded(&mut self) -> &mut LoadedMod {
        self.mods.loaded.get_mut(self.key).expect("the mod")
    }

    fn status(&mut self) -> ModStatus {
        self.loaded().status.clone()
    }

    /// One sim call of `hook` whose native body is `body`; the answer and the orders that left.
    fn call<T>(
        &mut self,
        hook: Option<Hook>,
        body: impl FnOnce(&dyn Hooks, &mut host::SimHostImpl<'_>) -> T,
    ) -> (Option<T>, Vec<Order>) {
        let mut out = Vec::new();
        let loaded = self.mods.loaded.get_mut(self.key).expect("the mod");
        let answer = call_sim(&mut self.mods.session, self.key, loaded, &City, hook, &[], &mut out, body, |_| {
            panic!("only a wasm answer is decoded")
        });
        (answer, out)
    }

    /// One wasm sim call of `Tick` at `step`.
    fn wasm_tick(&mut self, step: u64) -> Option<()> {
        self.mods.session.step = step;
        let loaded = self.mods.loaded.get_mut(self.key).expect("the mod");
        let mut out = Vec::new();
        call_sim(&mut self.mods.session, self.key, loaded, &City, Some(Hook::Tick), &[], &mut out, |_, _| (), |_| ())
    }
}

fn payload_of(body: impl FnOnce() + std::panic::UnwindSafe) -> String {
    let payload = std::panic::catch_unwind(body).expect_err("it panics");
    panic_message(&*payload)
}

/// Behaviour: a panic's message is read from a `&str` or a `String` payload; any other payload is named as a panic
/// with no message rather than lost.
#[test]
fn a_panic_message_is_read_from_text_payloads_only() {
    assert_eq!(payload_of(|| panic!("plain")), "plain");
    assert_eq!(payload_of(|| panic!("made {}", 7)), "made 7");
    assert_eq!(payload_of(|| panic_any(7_u32)), "a panic with no message");
    assert_eq!(payload_of(|| panic_any(String::from("owned"))), "owned");
}

/// Behaviour: a native hook that panics, whatever its payload, ends its call with no answer: the commands it sent
/// before the panic are void, the mod is switched off with the reason in its log, the call is still counted, and the
/// mod is never called again.
#[test]
fn a_panic_of_any_payload_voids_the_call_and_switches_the_mod_off() {
    let mut probe = Probe::native();
    let (answer, out) = probe.call(Some(Hook::Tick), |_, host| -> u8 {
        host.command(deposit());
        panic_any(42_u64)
    });
    assert_eq!(answer, None);
    assert!(out.is_empty(), "a command of a panicked call does not go out");
    let why = Disabled::Panicked("a panic with no message".to_owned());
    assert_eq!(probe.status(), ModStatus::Loaded(RunState::Disabled(why.clone())));
    assert_eq!(probe.loaded().log.back().map(String::as_str), Some(format!("switched off: {why}").as_str()));
    assert_eq!(probe.loaded().stats.calls, 1);
    let mut ran = false;
    let (answer, _) = probe.call(Some(Hook::Tick), |_, _| ran = true);
    assert_eq!((answer, ran), (None, false));
    assert_eq!(probe.loaded().stats.calls, 1);
}

/// Behaviour: when the mod that holds the free camera panics, the game's own camera is switched back on in the same
/// call's orders, sent as the mod's, so the view is not left in a camera nobody drives.
#[test]
fn the_free_camera_goes_back_to_the_game_when_its_owner_panics() {
    let mut probe = Probe::native();
    probe.mods.session.visuals.camera_owner = Some(ModId::new("probe").expect("a valid id"));
    let (_, out) = probe.call(Some(Hook::Tick), |_, _| panic!("lost the camera"));
    assert_eq!(out, [Order::new("probe", Command::Camera(CameraCommand::SetMode(CameraMode::Classic)))]);
    assert_eq!(probe.mods.camera_owner(), None);
    assert!(probe.mods.session.pending.is_empty(), "the order owed is flushed with the call");

    let mut bystander = Probe::native();
    bystander.mods.session.visuals.camera_owner = Some(ModId::new("other").expect("a valid id"));
    let (_, out) = bystander.call(Some(Hook::Tick), |_, _| panic!("not the camera's owner"));
    assert!(out.is_empty(), "a mod that did not hold the camera gives nothing back");
    assert_eq!(bystander.mods.camera_owner().map(ModId::as_str), Some("other"));
}

/// Behaviour: a content mod has no code and a switched-off mod no longer runs: neither is called, and neither call
/// is counted.
#[test]
fn content_and_switched_off_mods_are_never_called() {
    let mut content = Probe::with(Instance::Content, Registration::default(), None);
    let mut ran = false;
    assert_eq!(content.call(Some(Hook::Tick), |_, _| ran = true).0, None);
    assert!(!ran);
    assert_eq!(content.loaded().stats.calls, 0);

    let mut off = Probe::native();
    off.loaded().status = ModStatus::Loaded(RunState::Disabled(Disabled::Overrun));
    assert_eq!(off.call(Some(Hook::Tick), |_, _| ran = true).0, None);
    assert!(!ran);
    assert_eq!(off.loaded().stats.calls, 0);
}

/// Behaviour: the input, camera and UI hooks of a mod reach it only on the screens it runs on; the sim hooks reach
/// it whatever the screen.
#[test]
fn scoped_hooks_reach_a_mod_only_on_its_screens() {
    let mut probe = Probe::native();
    assert_eq!(probe.loaded().scopes, [Scope::City]);
    probe.mods.session.scope = Scope::Region;
    for hook in [Hook::Key, Hook::MouseInput, Hook::CameraInput, Hook::UiAction] {
        assert_eq!(probe.call(Some(hook), |_, _| ()).0, None, "{}", hook.name());
    }
    assert_eq!(probe.call(Some(Hook::Tick), |_, _| ()).0, Some(()), "a sim hook is not scoped");
    probe.loaded().scopes.push(Scope::Region);
    assert_eq!(probe.call(Some(Hook::Key), |_, _| ()).0, Some(()));
    assert_eq!(probe.loaded().stats.calls, 2);
}

/// Behaviour: a throttled mod gets its plain notices (and its parts' calls) only on every `n`th step, but a lifecycle
/// notice comes once per event and an answering hook decides something, so neither is ever skipped.
#[test]
fn a_throttled_mod_skips_only_plain_notices_off_its_beat() {
    let mut probe = Probe::native();
    probe.loaded().status = ModStatus::Loaded(RunState::Throttled(4));
    probe.mods.session.step = 5;
    assert_eq!(probe.call(Some(Hook::Tick), |_, _| ()).0, None);
    assert_eq!(probe.call(None, |_, _| ()).0, None, "a part's call is a notice too");
    for hook in [Hook::CityOpened, Hook::Disabling, Hook::Key, Hook::OrdinanceMonthly] {
        assert_eq!(probe.call(Some(hook), |_, _| ()).0, Some(()), "{}", hook.name());
    }
    probe.mods.session.step = 8;
    assert_eq!(probe.call(Some(Hook::Tick), |_, _| ()).0, Some(()), "on the beat");
    assert_eq!(probe.call(None, |_, _| ()).0, Some(()));
}

fn car(id: u32) -> CarInstance {
    CarInstance { id, x: 1.0, z: 2.0, lift: 0.0, heading: [1.0, 0.0], style: 0, parked: false, tint: 0 }
}

/// Behaviour: the cars a draw call adds reach the frame only when the call succeeds; a draw that panics after adding
/// cars adds none, and its mod is switched off like a sim call's.
#[test]
fn a_draw_calls_cars_reach_the_frame_only_when_it_succeeds() {
    let mut probe = Probe::native();
    let mut cars = vec![car(1)];
    let loaded = probe.mods.loaded.get_mut(probe.key).expect("the mod");
    let ok = call_draw(
        &mut probe.mods.session,
        probe.key,
        loaded,
        Hook::TrafficDraw,
        &[],
        &mut cars,
        |_, host| host.car(&car(2)),
        |_| (),
    );
    assert_eq!(ok, Some(()));
    assert_eq!(cars, [car(1), car(2)]);

    let loaded = probe.mods.loaded.get_mut(probe.key).expect("the mod");
    let failed = call_draw(
        &mut probe.mods.session,
        probe.key,
        loaded,
        Hook::TrafficDraw,
        &[],
        &mut cars,
        |_, host| {
            host.car(&car(3));
            panic!("a broken draw")
        },
        |_| (),
    );
    assert_eq!(failed, None);
    assert_eq!(cars, [car(1), car(2)], "a failed draw adds no car");
    assert!(probe.mods.session.scratch.cars.is_empty(), "nor does it leave one for the next draw");
    assert!(probe.loaded().is_disabled());
}

/// Behaviour: a wasm call that traps is cut: it answers nothing, the cause is in the mod's log, and the instance is
/// rebuilt from scratch, so what the cut call changed in the guest's state is gone (here the guest traps on its
/// first call only, and keeps trapping because every rebuilt instance starts again). The [`CUT_LIMIT`]th cut within
/// [`CUT_WINDOW_TICKS`] switches the mod off.
#[test]
fn a_trapping_guest_is_rebuilt_from_scratch_and_switched_off_at_the_cut_limit() {
    let mut probe = Probe::wasm(
        "(global.set $calls (i32.add (global.get $calls) (i32.const 1))) \
         (if (i32.eq (global.get $calls) (i32.const 1)) (then unreachable))",
    );
    for cut in 1..CUT_LIMIT {
        assert_eq!(probe.wasm_tick(10), None);
        assert_eq!(probe.status(), ModStatus::Loaded(RunState::Running), "cut {cut} only voids the call");
        assert_eq!(usize::try_from(probe.loaded().stats.cuts), Ok(cut));
    }
    let log: Vec<String> = probe.loaded().log.iter().cloned().collect();
    assert_eq!(log.len(), CUT_LIMIT - 1);
    assert!(log.iter().all(|line| line.starts_with("a call was cut: it trapped: ")), "{log:?}");
    assert_eq!(probe.wasm_tick(10), None);
    let why = Disabled::TooManyCuts { cuts: CUT_LIMIT, ticks: CUT_WINDOW_TICKS };
    assert_eq!(probe.status(), ModStatus::Loaded(RunState::Disabled(why)));
}

/// Behaviour: cuts spread wider than [`CUT_WINDOW_TICKS`] never add up: each costs only its own call.
#[test]
fn cuts_spread_wider_than_the_window_cost_only_their_calls() {
    let mut probe = Probe::wasm("unreachable");
    for round in 0..(CUT_LIMIT as u64 + 2) {
        assert_eq!(probe.wasm_tick(round * CUT_WINDOW_TICKS), None);
    }
    assert_eq!(probe.status(), ModStatus::Loaded(RunState::Running));
    assert_eq!(usize::try_from(probe.loaded().stats.cuts), Ok(CUT_LIMIT + 2));
}

/// Behaviour: a guest that never returns is cut when its fuel runs out, and the log says so.
#[test]
fn a_guest_that_never_returns_is_cut_when_its_fuel_runs_out() {
    let mut probe = Probe::wasm("(loop $forever (br $forever))");
    assert_eq!(probe.wasm_tick(0), None);
    assert_eq!(probe.loaded().log.back().map(String::as_str), Some("a call was cut: it ran out of fuel"));
    assert_eq!(probe.status(), ModStatus::Loaded(RunState::Running));
}

/// Behaviour: a successful wasm call's answer is decoded from the bytes the guest returned, and the call is counted.
#[test]
fn a_returning_guest_is_counted_and_keeps_running() {
    let mut probe = Probe::wasm("");
    assert_eq!(probe.wasm_tick(0), Some(()));
    assert_eq!(probe.loaded().stats.calls, 1);
    assert_eq!(probe.loaded().stats.cuts, 0);
    assert!(probe.loaded().log.is_empty());
}

thread_local! {
    /// How many times a [`Counted`] event was encoded on this thread.
    static ENCODES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// An event that counts its encodings; its one byte is its value.
struct Counted(u8);

impl avenue_mod_api::Wire for Counted {
    fn encode(&self, out: &mut Vec<u8>) {
        ENCODES.with(|count| count.set(count.get() + 1));
        out.push(self.0);
    }
    fn decode(input: &mut &[u8]) -> Result<Self, avenue_mod_api::wire::WireError> {
        u8::decode(input).map(Counted)
    }
}

fn encodes() -> u32 {
    ENCODES.with(std::cell::Cell::take)
}

/// A wasm guest subscribed to `hook` whose `mod_call` logs the first byte of its event as a line of its own.
fn recording_guest(hook: Hook) -> (Instance, Registration, Engine) {
    let text = r#"(module
  (import "host" "log" (func $log (param i32 i32)))
  (memory (export "memory") 1)
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x10000))
  (func (export "mod_register"))
  (func (export "mod_call") (param i32 i32 i32) (result i64)
    (call $log (local.get 1) (i32.const 1))
    (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32)))"#;
    let engine = Engine::new(Timing::Deterministic).expect("the engine is made");
    let module = engine.compile(&wat::parse_str(text).expect("valid text")).expect("it compiles");
    let (instance, mut registration) = crate::wasm::WasmInstance::start(&module).expect("the guest starts");
    registration.subscribed.insert(hook);
    (Instance::Wasm { module, instance: Box::new(instance) }, registration, engine)
}

/// Adds a running mod named `id` to the probe's host.
fn add(probe: &mut Probe, id: &str, instance: Instance, registration: Registration) -> ModKey {
    let loaded = LoadedMod::new(
        ModId::new(id).expect("a valid id"),
        instance,
        registration,
        ModStatus::Loaded(RunState::Running),
        None,
    );
    let key = probe.mods.push_loaded(loaded);
    probe.mods.refresh_subscribed();
    key
}

/// Behaviour: a dispatch whose only wasm subscriber is throttled off its beat never encodes the event.
/// Why: the encoding is the per-call cost; a call that does not happen must not pay it (w372 H1).
#[test]
fn throttled_mods_do_not_encode() {
    let mut probe = Probe::native();
    let (instance, registration, _engine) = recording_guest(Hook::CommuteTrip);
    let key = add(&mut probe, "guest", instance, registration);
    probe.mods.loaded.get_mut(key).expect("the guest").status = ModStatus::Loaded(RunState::Throttled(4));
    probe.mods.session.step = 5;
    encodes();
    let mut out = Vec::new();
    probe.mods.notice(&City, Hook::CommuteTrip, &mut Counted(1), &mut out, |_, _, _| ());
    assert_eq!(encodes(), 0, "off its beat: no call, no encoding");
    probe.mods.session.step = 8;
    probe.mods.notice(&City, Hook::CommuteTrip, &mut Counted(1), &mut out, |_, _, _| ());
    assert_eq!(encodes(), 1, "on its beat it is called");
    assert_eq!(probe.mods.loaded.get(key).expect("the guest").stats.calls, 1);
}

/// Behaviour: three wasm subscribers of one replacement site share one encoding of the event, and each is called.
#[test]
fn one_encode_per_dispatch_for_many_wasm_mods() {
    let mut probe = Probe::native();
    let mut keys = Vec::new();
    let mut engines = Vec::new();
    for id in ["first", "second", "third"] {
        let (instance, registration, engine) = recording_guest(Hook::EdgeDensity);
        keys.push(add(&mut probe, id, instance, registration));
        engines.push(engine);
    }
    encodes();
    let answer: Option<f32> =
        probe.mods.replacement(&City, Hook::EdgeDensity, None, &Counted(3), &mut Vec::new(), |_, _, _| None);
    assert_eq!(answer, None);
    assert_eq!(encodes(), 1);
    for key in keys {
        assert_eq!(probe.mods.loaded.get(key).expect("a guest").stats.calls, 1);
    }
}

/// Behaviour: a native mod that changes a notice's event makes the encoding stale, so a later wasm mod gets the
/// event as changed; two wasm mods before it share the first encoding.
#[test]
fn a_native_mutation_reencodes_for_later_wasm_mods() {
    let mut probe = Probe::native();
    probe.mods.loaded.get_mut(probe.key).expect("the native mod").registration.subscribed.insert(Hook::CommuteTrip);
    let (first, registration, _first_engine) = recording_guest(Hook::CommuteTrip);
    let first = add(&mut probe, "before", first, registration);
    // The order is: native probe, then the guests; put one guest before the native mod.
    probe.mods.order.retain(|key| *key != first);
    probe.mods.order.insert(0, first);
    let (later, registration, _later_engine) = recording_guest(Hook::CommuteTrip);
    let later = add(&mut probe, "after", later, registration);
    encodes();
    let mut event = Counted(b'a');
    probe.mods.notice(&City, Hook::CommuteTrip, &mut event, &mut Vec::new(), |_, _, event| event.0 += 1);
    assert_eq!(event.0, b'b');
    assert_eq!(encodes(), 2, "encoded for the first guest, then again after the native mod changed it");
    assert_eq!(probe.mods.log_lines("before"), vec!["a"]);
    assert_eq!(probe.mods.log_lines("after"), vec!["b"]);
    assert!(first != later);
}

#[test]
fn a_native_mutation_reencodes_for_later_wasm_mods_of_a_cancellable_hook() {
    let mut probe = Probe::native();
    probe.mods.loaded.get_mut(probe.key).expect("the native mod").registration.subscribed.insert(Hook::PlaceLot);
    let (first, registration, _first_engine) = recording_guest(Hook::PlaceLot);
    let first = add(&mut probe, "before", first, registration);
    probe.mods.order.retain(|key| *key != first);
    probe.mods.order.insert(0, first);
    let (later, registration, _later_engine) = recording_guest(Hook::PlaceLot);
    add(&mut probe, "after", later, registration);
    encodes();
    let mut event = Counted(b'a');
    let flow = probe.mods.cancellable(&City, Hook::PlaceLot, &mut event, &mut Vec::new(), |_, _, event| {
        event.0 += 1;
        Flow::Continue
    });
    assert_eq!((flow, event.0), (Flow::Continue, b'b'));
    assert_eq!(encodes(), 2, "encoded for the first guest, then again after the native mod changed it");
    assert_eq!(probe.mods.log_lines("before"), vec!["a"]);
    assert_eq!(probe.mods.log_lines("after"), vec!["b"]);
}

/// Behaviour: a wasm guest's log line written from a view-only hook (lent only a read-only view, here
/// `RouteCommitted`) reaches the mod's log, as a native mod's `host.log` in the same hook does.
/// Why: gap G1: the line was silently dropped under a view lend, so a wasm observer could not log at all.
#[test]
fn a_view_only_hooks_log_line_reaches_the_mod_log() {
    assert!(Hook::RouteCommitted.is_view_only());
    let (instance, registration, engine) = recording_guest(Hook::RouteCommitted);
    let mut probe = Probe::with(instance, registration, Some(engine));
    let key = probe.key;
    let loaded = probe.mods.loaded.get_mut(key).expect("the mod");
    let mut out = Vec::new();
    let hook = Some(Hook::RouteCommitted);
    let answer = call_sim(&mut probe.mods.session, key, loaded, &City, hook, b"v", &mut out, |_, _| (), |_| ());
    assert_eq!(answer, Some(()));
    assert_eq!(probe.loaded().log.iter().map(String::as_str).collect::<Vec<_>>(), ["v"]);
    assert!(out.is_empty(), "a view lend still queues no command");
}
