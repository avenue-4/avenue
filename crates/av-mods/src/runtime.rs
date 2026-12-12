//! The runtime: what happens when the game hands a mod a call. The steps of one call are [`call_sim`] and
//! [`call_draw`]; the files below hold the pieces around it.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

use avenue_mod_api::{CarInstance, Command, Hook, HookKind, Hooks, Wire};

use crate::manifest::Capability;
use avenue_mod_api::CameraCommand;

pub(crate) mod attachments;
pub(crate) mod batch;
pub(crate) mod budget;
#[cfg(test)]
mod call_tests;
#[cfg(test)]
mod capability_tests;
pub(crate) mod commands;
pub(crate) mod decide;
pub(crate) mod dispatch;
pub(crate) mod domain;
pub(crate) mod generator;
pub(crate) mod grid_pages;
pub(crate) mod ground;
#[cfg(test)]
mod ground_tests;
pub(crate) mod host;
pub(crate) mod interfaces;
pub(crate) mod jobs;
pub(crate) mod limits;
pub(crate) mod live;
#[cfg(test)]
mod live_tests;
pub(crate) mod mods;
pub(crate) mod object_ids;
pub(crate) mod objects;
pub(crate) mod parts;
pub(crate) mod registration;
pub(crate) mod render;
pub(crate) mod scratch;
pub(crate) mod site_index;
pub(crate) mod slot_call;
pub(crate) mod slots;
pub(crate) mod state;
pub(crate) mod support;
pub(crate) mod systems;
pub(crate) mod ui;
#[cfg(test)]
mod ui_theme_tests;
pub(crate) mod visuals;

pub use attachments::{CompatEntry, ORIGINAL_MAX_CITY_CELLS, SavedRuleset, compat_stamp_key, encode_compat_stamp};
pub use attachments::{RECORD_TYPE, RECORD_VERSION, SavedRecord, record_key};
pub use commands::quota_per_frame;
pub use dispatch::GATHER_ITEMS;
pub use domain::{EXPORT_SESSION_BYTES, GridOverlayRef};
pub use ground::GroundShapeRef;
pub use limits::{
    ANSWER_BYTES, ATTACHMENT_BYTES, CALL_DEADLINE_US, CALL_FUEL, CODE_BYTES, COMMAND_BYTES, CUT_LIMIT,
    CUT_WINDOW_TICKS, DECLARATION_BYTES, EPOCH_DEADLINE_TICKS, EPOCH_TICK_US, JOB_FUEL, JOB_INPUT_BYTES, JOBS_PER_MOD,
    Job, LARGE_COMMAND_BYTES, LOG_LINE_BYTES, LOG_LINES, MEMORY_LIMIT, SHARE_CAP, STEP_DOWN_CLEAN_STEPS, Spawn,
    TABLE_ELEMENTS_LIMIT, Timing, run_inline,
};
pub use limits::{
    JOB_BOUNDS, JobBounds, REGION_JOB_BOUNDS, REGION_JOB_INPUT_BYTES, REGION_JOB_OUTPUT_BYTES, REGION_JOB_STORE_BYTES,
};
pub use live::{ModControl, ModControlTx, ToggleMode};
pub use mods::{LoadOptions, Mods, UNWIRED_HOOKS, is_wired};
pub use render::RenderHints;
pub use slots::ModKey;
pub use state::{Disabled, DispatchCounters, HookSet, ModStats, Refused, RunState};
pub use systems::added_system_id;
pub use ui::{CheatSpec, ConfirmSpec, Owned, RegionButtonSpec, RegionProgress, TabWidgets, Toast, UiInput, UiState};
pub use visuals::{ActiveShader, ActiveShaders, SHADER_BYTES, slot_number};

use self::host::{DrawHostImpl, Lender, SimHostImpl, ViewImpl};
use self::jobs::Jobs;
use self::mods::{Instance, LoadedMod};
use self::scratch::Scratch;
use crate::screen::ModStatus;
use crate::wasm::{Cut, CutCause};
use crate::world::{Order, WorldView};

/// The state every call of one session shares.
pub(crate) struct Session {
    pub scratch: Scratch,
    pub jobs: Jobs,
    /// Ticks since the load.
    pub step: u64,
    /// The step budget the previous `tick` was given, in milliseconds.
    pub budget_ms: f32,
    /// The time shares the loaded mods hold. A mod's share is given back when it is unloaded and when it is
    /// switched off ([`disable`]), so toggling mods never leaks it.
    pub budget: budget::Budget,
    pub timing: Timing,
    /// The screen the game is on: the frame, input and UI hooks of a mod that does not run in it are not called.
    pub scope: avenue_mod_api::Scope,
    /// A mod was switched off since the subscriptions were last rebuilt.
    pub dirty: bool,
    /// Moves on every change a cached reader of the mods must see ([`crate::Mods::revision`]).
    pub revision: u64,
    /// The render hints the mods set, checked and clamped.
    pub render_hints: RenderHints,
    /// The free camera's owner and the shader parameters the mods set.
    pub visuals: visuals::Visuals,
    /// The mods' declarative UI, cheat codes, toasts and cursor capture.
    pub ui: UiState,
    /// The shapes the mods painted on the ground.
    pub ground: ground::GroundStore,
    /// The v0.2 stores: data view overlays, silenced sounds and where exports go.
    pub domain: domain::DomainState,
    /// The rule values the mods set, and their merged snapshot.
    pub rules: crate::rules::RuleStore,
    /// Commands the runtime itself owes the game from where no command queue is at hand (a mod switched off by the
    /// budget, a failed job or a draw call gives the free camera back): they go out with the next queue a call,
    /// a tick or the frame's control drain fills ([`Session::flush_pending`]).
    pub pending: Vec<Order>,
    /// The encoded event of the dispatch in progress: one buffer reused call after call, taken while a dispatch
    /// runs ([`EventWire`]).
    pub wire: Vec<u8>,
    /// The notices gathered for the mods that take them batched, delivered at the next flush.
    pub mailbox: batch::Mailbox,
    /// The bytes of the batch being delivered: one buffer reused flush after flush.
    pub batch: Vec<u8>,
    /// What the dispatch loops walked and called ([`crate::Mods::dispatch_counters`]).
    pub counters: state::DispatchCounters,
    /// The messages on the mods' versioned interfaces, waiting for the next tick boundary.
    pub interfaces: interfaces::Interfaces,
    /// The maps the mods read, watched for the grid page notice.
    pub grid_pages: grid_pages::GridPages,
}

impl Session {
    /// Moves the [`pending`](Session::pending) commands to the end of `out`.
    pub(crate) fn flush_pending(&mut self, out: &mut Vec<Order>) {
        out.append(&mut self.pending);
    }
}

/// The event of one dispatch as a wasm guest reads it: encoded at most once per dispatch, and only once a call to a
/// guest is sure to happen. Every later guest of the same dispatch reads the same bytes, until a native mod, which
/// may change the event, makes them stale ([`EventWire::invalidate`]).
pub(crate) struct EventWire {
    bytes: Vec<u8>,
    fresh: bool,
}

impl EventWire {
    /// Takes the session's buffer for one dispatch; [`EventWire::put_back`] returns it.
    pub(crate) fn take(session: &mut Session) -> EventWire {
        EventWire { bytes: std::mem::take(&mut session.wire), fresh: false }
    }

    pub(crate) fn put_back(self, session: &mut Session) {
        session.wire = self.bytes;
    }

    /// The event's bytes, encoded now if they are not yet.
    pub(crate) fn encoded<E: Wire>(&mut self, event: &E) -> &[u8] {
        if !self.fresh {
            self.bytes.clear();
            event.encode(&mut self.bytes);
            self.fresh = true;
        }
        &self.bytes
    }

    /// The bytes `loaded` gets: the event for a wasm guest, nothing for a native mod (it gets the event itself).
    pub(crate) fn input_for<E: Wire>(&mut self, loaded: &LoadedMod, event: &E) -> &[u8] {
        if matches!(loaded.instance, Instance::Wasm { .. }) { self.encoded(event) } else { &[] }
    }

    /// The event may have changed: the next guest gets it encoded again.
    pub(crate) fn invalidate(&mut self) {
        self.fresh = false;
    }
}

/// How a call ended.
enum Outcome<T> {
    Done {
        value: T,
        fuel: Option<u64>,
    },
    Panicked(String),
    Cut(Cut),
    /// The call never ran.
    Skipped,
}

/// The message of a panic payload (stays `dyn Any`: std's panic payload is an open set of types).
pub(crate) fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_owned()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic with no message".to_owned()
    }
}

/// Switches a mod off for the rest of the session.
pub(crate) fn disable(session: &mut Session, key: ModKey, loaded: &mut LoadedMod, why: Disabled) {
    loaded.push_log(format!("switched off: {why}"));
    loaded.status = ModStatus::Loaded(RunState::Disabled(why));
    session.jobs.drop_owner(key);
    // The notices it had waiting are not delivered: it no longer runs.
    session.mailbox.drop_key(key);
    // A switched-off mod no longer runs, so its declared share is given back to the ones still running.
    session.budget.release(key);
    // A switched-off mod's panels, HUD, buttons, bindings, cheats and cursor capture are removed with it.
    // This exists only in Avenue.
    session.ui.release(&loaded.id);
    // So is what it painted on the ground.
    session.ground.release(&loaded.id);
    // Its data view overlays and silenced sounds too.
    session.domain.release(&loaded.id);
    // And its rule values: the merged snapshot drops them at the next publish.
    session.rules.release(&loaded.id);
    // Its shader parameters are reset to zero. If it held the free camera, the game's camera is switched back on,
    // as it is on a live disable (`Mods::unload`). Otherwise the view would stay in a camera nobody drives. This
    // exists only in Avenue.
    if session.visuals.release(&loaded.id) {
        session.pending.push(Order::new(
            loaded.id.as_str(),
            Command::Camera(CameraCommand::SetMode(avenue_mod_api::CameraMode::Classic)),
        ));
    }
    session.dirty = true;
}

/// The hooks the game calls per drawn frame or per input event (camera, mouse, keys, the traffic frame and draw),
/// not per sim tick. They keep coming while the sim is paused, when the step does not move, so the step clock and
/// the step's share do not apply to them: their time is not charged against the share
/// ([`budget`](self::budget) compares the share with one sim step), and their throttle and cut window count
/// [`frame_clock`] instead of the step. Each call is still bounded by [`CALL_DEADLINE_US`] and [`CALL_FUEL`].
fn is_frame_hook(hook: Option<Hook>) -> bool {
    matches!(hook, Some(Hook::CameraInput | Hook::MouseInput | Hook::Key | Hook::TrafficFrame | Hook::TrafficDraw))
}

/// The nominal frame of [`frame_clock`]: 60 frames a second.
const FRAME_US: u64 = 16_667;

/// The clock of the frame hooks' throttle and cut window. In `Play`, nominal frames since the process started (wall
/// time, which moves while the sim is paused and orbiting the camera calls the hooks every frame); in
/// `Deterministic`, the step, so a recorded scenario sees the same calls on every run.
fn frame_clock(session: &Session) -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    match session.timing {
        Timing::Deterministic => session.step,
        Timing::Play => {
            let elapsed = START.get_or_init(Instant::now).elapsed().as_micros();
            u64::try_from(elapsed).unwrap_or(u64::MAX) / FRAME_US
        }
    }
}

/// The clock a hook's throttle and cuts count: [`frame_clock`] for a frame hook, the step otherwise.
fn clock_of(session: &Session, hook: Option<Hook>) -> u64 {
    if is_frame_hook(hook) { frame_clock(session) } else { session.step }
}

/// Whether the mod may be called now; clears the scratch when it may.
fn begin(session: &mut Session, loaded: &LoadedMod, hook: Option<Hook>) -> bool {
    if !may_call(session, loaded, hook) {
        return false;
    }
    session.scratch.clear();
    true
}

/// Whether the mod may be called now: running, on its throttle beat (a lifecycle hook is never skipped by throttling:
/// it comes once per event), not content, and on one of its screens for a scoped hook.
pub(crate) fn may_call(session: &Session, loaded: &LoadedMod, hook: Option<Hook>) -> bool {
    match &loaded.status {
        ModStatus::Loaded(RunState::Running) => {}
        ModStatus::Loaded(RunState::Throttled(every)) => {
            let notice = hook.is_none_or(|hook| hook.kind() == HookKind::Notice && !hook.is_lifecycle());
            if notice && !clock_of(session, hook).is_multiple_of(u64::from(*every).max(1)) {
                return false;
            }
        }
        _ => return false,
    }
    if matches!(loaded.instance, Instance::Content) {
        return false;
    }
    !(hook.is_some_and(Hook::is_scoped) && !loaded.scopes.contains(&session.scope))
}

/// Hands the lines a guest logged under a read-only view lend to the host the view was lent from: a view has no
/// log of its own, and a native mod's `log` in the same hook is kept too.
fn keep_view_log(guest: &mut crate::wasm::WasmInstance, host: &mut impl Lender) {
    for line in guest.take_view_log() {
        host.keep_log(&line);
    }
}

/// Runs the mod's hook: native inside `catch_unwind`, wasm through its instance.
fn execute<H: Lender, T>(
    instance: &mut Instance,
    hook: Option<Hook>,
    input: &[u8],
    host: &mut H,
    native: impl FnOnce(&dyn Hooks, &mut H) -> T,
    decode: impl FnOnce(&[u8]) -> T,
) -> Outcome<T> {
    match instance {
        Instance::Native(hooks) => {
            let hooks: &dyn Hooks = &**hooks;
            match catch_unwind(AssertUnwindSafe(|| native(hooks, host))) {
                Ok(value) => Outcome::Done { value, fuel: None },
                Err(payload) => Outcome::Panicked(panic_message(&*payload)),
            }
        }
        Instance::Wasm { instance: guest, .. } => {
            let Some(hook) = hook else { return Outcome::Skipped };
            let result = guest.call_with(hook, input, host.lend(hook), decode);
            keep_view_log(guest, host);
            match result {
                Ok((value, fuel_used)) => Outcome::Done { value, fuel: Some(fuel_used) },
                Err(cut) => Outcome::Cut(cut),
            }
        }
        Instance::Content => Outcome::Skipped,
    }
}

/// One call of one mod on the sim thread. `hook` is `None` for a Part's method. The answer is `None` when the
/// call did not happen or did not succeed.
pub(crate) fn call_sim<T>(
    session: &mut Session,
    key: ModKey,
    loaded: &mut LoadedMod,
    world: &dyn WorldView,
    hook: Option<Hook>,
    input: &[u8],
    out: &mut Vec<Order>,
    native: impl FnOnce(&dyn Hooks, &mut SimHostImpl<'_>) -> T,
    decode: impl FnOnce(&[u8]) -> T,
) -> Option<T> {
    // What the mod has waiting happened before this call: it is delivered first.
    if !session.mailbox.is_empty() {
        flush_mod(session, key, loaded, world, out);
    }
    if !begin(session, loaded, hook) {
        return None;
    }
    let started = Instant::now();
    let sim_read = loaded.allows(Capability::SimRead);
    let camera = loaded.allows(Capability::Camera);
    let mut answered = 0;
    let outcome = {
        let LoadedMod { id, instance, values, shown, store, registration, generator, .. } = &mut *loaded;
        let shown = shown.as_ref().unwrap_or(&*values);
        let mut host = SimHostImpl {
            view: ViewImpl {
                world,
                values: shown,
                store: &*store,
                sim_read,
                camera,
                owner: id.as_str(),
                read_models: &session.interfaces.models,
                grid_pages: &session.grid_pages,
            },
            registration: &*registration,
            generator,
            scratch: &mut session.scratch,
            next_job: &mut session.jobs.next_id,
        };
        let decode = |bytes: &[u8]| {
            answered = bytes.len();
            decode(bytes)
        };
        execute(instance, hook, input, &mut host, native, decode)
    };
    count_call(&mut session.counters, &outcome, input.len(), answered);
    let answer = finish(session, key, loaded, Some(world), hook, outcome, started, out);
    session.flush_pending(out);
    answer
}

/// Delivers the notices `key` has waiting as one call; nothing when none wait. The call is checked, timed, charged
/// and settled like the notice it delivers; a mod that may not be called now loses them, as it would the notices.
pub(crate) fn flush_mod(
    session: &mut Session,
    key: ModKey,
    loaded: &mut LoadedMod,
    world: &dyn WorldView,
    out: &mut Vec<Order>,
) {
    let Some(gathered) = session.mailbox.take(key) else { return };
    let hook = gathered.first_hook();
    if hook.is_some() && begin(session, loaded, hook) {
        let started = Instant::now();
        let mut batch = std::mem::take(&mut session.batch);
        gathered.write_batch(&mut batch);
        let sim_read = loaded.allows(Capability::SimRead);
        let camera = loaded.allows(Capability::Camera);
        let outcome = {
            let LoadedMod { id, instance, values, shown, store, registration, generator, .. } = &mut *loaded;
            let shown = shown.as_ref().unwrap_or(&*values);
            let mut host = SimHostImpl {
                view: ViewImpl {
                    world,
                    values: shown,
                    store: &*store,
                    sim_read,
                    camera,
                    owner: id.as_str(),
                    read_models: &session.interfaces.models,
                    grid_pages: &session.grid_pages,
                },
                registration: &*registration,
                generator,
                scratch: &mut session.scratch,
                next_job: &mut session.jobs.next_id,
            };
            execute_batch(instance, &gathered, &batch, &mut host)
        };
        count_call(&mut session.counters, &outcome, batch.len(), 0);
        session.batch = batch;
        finish(session, key, loaded, Some(world), hook, outcome, started, out);
        session.flush_pending(out);
    }
    session.mailbox.recycle(gathered);
}

/// Runs a batch: a native mod decodes it into its notice methods, as a v2 guest does inside; a wasm guest that takes
/// batches gets it in one `mod_call2(BATCH_HOOK, length)`; any other wasm guest gets its records one call each, in
/// order, until one is cut.
fn execute_batch(
    instance: &mut Instance,
    gathered: &batch::Gathered,
    batch: &[u8],
    host: &mut SimHostImpl<'_>,
) -> Outcome<()> {
    match instance {
        Instance::Native(hooks) => {
            let hooks: &dyn Hooks = &**hooks;
            match catch_unwind(AssertUnwindSafe(|| avenue_mod_api::abi::deliver_batch(hooks, &mut *host, batch))) {
                Ok(Ok(_)) => Outcome::Done { value: (), fuel: None },
                Ok(Err(error)) => {
                    host.scratch.push_log(format!("a batch of notices was cut short: {error}"));
                    Outcome::Done { value: (), fuel: None }
                }
                Err(payload) => Outcome::Panicked(panic_message(&*payload)),
            }
        }
        Instance::Wasm { instance: guest, .. } if guest.batches_notices() => {
            // One crossing for the whole batch. The guest gets the sim host unless every record is a view-only hook.
            let view_only = gathered.records().all(|(hook, _)| hook.is_view_only());
            let lend = if view_only { crate::wasm::Lend::View(&*host) } else { crate::wasm::Lend::Sim(host) };
            let result = guest.call_batch(batch, lend);
            keep_view_log(guest, host);
            match result {
                Ok(fuel) => Outcome::Done { value: (), fuel: Some(fuel) },
                Err(cut) => Outcome::Cut(cut),
            }
        }
        Instance::Wasm { instance: guest, .. } => {
            let mut fuel = 0u64;
            for (hook, record) in gathered.records() {
                let result = guest.call_with(hook, record, host.lend(hook), |_| ());
                keep_view_log(guest, host);
                match result {
                    Ok(((), used)) => fuel = fuel.saturating_add(used),
                    Err(mut cut) => {
                        cut.fuel_used = cut.fuel_used.saturating_add(fuel);
                        return Outcome::Cut(cut);
                    }
                }
            }
            Outcome::Done { value: (), fuel: Some(fuel) }
        }
        Instance::Content => Outcome::Skipped,
    }
}

/// One call of one mod while the city is drawn; its cars are appended to `cars`.
pub(crate) fn call_draw<T>(
    session: &mut Session,
    key: ModKey,
    loaded: &mut LoadedMod,
    hook: Hook,
    input: &[u8],
    cars: &mut Vec<CarInstance>,
    native: impl FnOnce(&dyn Hooks, &mut DrawHostImpl<'_>) -> T,
    decode: impl FnOnce(&[u8]) -> T,
) -> Option<T> {
    if !begin(session, loaded, Some(hook)) {
        return None;
    }
    let started = Instant::now();
    let mut answered = 0;
    let outcome = {
        let mut host = DrawHostImpl { scratch: &mut session.scratch };
        let decode = |bytes: &[u8]| {
            answered = bytes.len();
            decode(bytes)
        };
        execute(&mut loaded.instance, Some(hook), input, &mut host, native, decode)
    };
    count_call(&mut session.counters, &outcome, input.len(), answered);
    let answer = finish(session, key, loaded, None, Some(hook), outcome, started, &mut Vec::new());
    if answer.is_some() {
        cars.append(&mut session.scratch.cars);
    }
    answer
}

/// Adds a call that ran to the dispatch counters: `input` bytes went in, `answered` came back. A call that never ran
/// adds nothing.
fn count_call<T>(counters: &mut state::DispatchCounters, outcome: &Outcome<T>, input: usize, answered: usize) {
    if matches!(outcome, Outcome::Skipped) {
        return;
    }
    counters.calls += 1;
    counters.bytes_in += u64::try_from(input).unwrap_or(u64::MAX);
    counters.bytes_out += u64::try_from(answered).unwrap_or(u64::MAX);
}

/// Measures, charges and settles a call that ran. A frame hook's time is not charged to the step's share
/// ([`is_frame_hook`]).
#[allow(clippy::too_many_arguments, reason = "the call's context, as call_sim gets it")]
fn finish<T>(
    session: &mut Session,
    key: ModKey,
    loaded: &mut LoadedMod,
    world: Option<&dyn WorldView>,
    hook: Option<Hook>,
    outcome: Outcome<T>,
    started: Instant,
    out: &mut Vec<Order>,
) -> Option<T> {
    let fuel = match &outcome {
        Outcome::Skipped => return None,
        Outcome::Done { fuel, .. } => *fuel,
        Outcome::Cut(cut) => Some(cut.fuel_used),
        Outcome::Panicked(_) => None,
    };
    let elapsed_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    loaded.stats.calls += 1;
    loaded.stats.time_us = loaded.stats.time_us.saturating_add(elapsed_us);
    loaded.stats.max_call_us = loaded.stats.max_call_us.max(u32::try_from(elapsed_us).unwrap_or(u32::MAX));
    if !is_frame_hook(hook) {
        budget::charge(session, key, loaded, budget::charge_of(session.timing, elapsed_us, fuel));
    }
    match outcome {
        Outcome::Done { value, .. } => {
            settle(session, key, loaded, world, hook, out);
            Some(value)
        }
        Outcome::Panicked(message) => {
            session.scratch.clear();
            disable(session, key, loaded, Disabled::Panicked(message));
            None
        }
        Outcome::Cut(cut) => {
            session.scratch.clear();
            let at = clock_of(session, hook);
            cut_call(session, key, loaded, &cut.cause, at);
            None
        }
        Outcome::Skipped => None,
    }
}

/// A cut call is void and the instance is rebuilt. The mod is switched off when its [`CUT_LIMIT`]th cut lands
/// within [`CUT_WINDOW_TICKS`] ticks of the first one it still remembers, or when the rebuild fails; cuts spread
/// wider than that cost the mod only the cut calls. `at` is the cut's time on the hook's clock ([`clock_of`]): a
/// frame hook's cuts while the sim is paused are spread over the frames, not stacked on one frozen step.
fn cut_call(session: &mut Session, key: ModKey, loaded: &mut LoadedMod, cause: &CutCause, at: u64) {
    loaded.stats.cuts += 1;
    loaded.clean_steps = 0;
    let text = match cause {
        CutCause::Fuel => "it ran out of fuel".to_owned(),
        CutCause::Epoch => "it ran past its deadline".to_owned(),
        CutCause::Trap(message) => format!("it trapped: {message}"),
    };
    loaded.push_log(format!("a call was cut: {text}"));
    let recent = loaded.cuts.record(at);
    if recent >= CUT_LIMIT {
        disable(session, key, loaded, Disabled::TooManyCuts { cuts: recent, ticks: CUT_WINDOW_TICKS });
        return;
    }
    let rebuilt = match &mut loaded.instance {
        Instance::Wasm { instance, .. } => instance.rebuild().is_ok(),
        _ => false,
    };
    if !rebuilt {
        disable(session, key, loaded, Disabled::RebuildFailed);
    }
}

/// Moves what a successful call produced out of the scratch.
fn settle(
    session: &mut Session,
    key: ModKey,
    loaded: &mut LoadedMod,
    world: Option<&dyn WorldView>,
    hook: Option<Hook>,
    out: &mut Vec<Order>,
) {
    for line in session.scratch.log.drain(..) {
        loaded.push_log(line);
    }
    let mut dropped = 0usize;
    // Drained, not taken: the buffers keep their capacity for the next call.
    for request in session.scratch.jobs.drain(..) {
        if session.jobs.queued(key) >= JOBS_PER_MOD {
            dropped += 1;
        } else {
            session.jobs.submit(key, request, session.step, &loaded.instance);
        }
    }
    if dropped > 0 {
        let line = format!("{}: {JOBS_PER_MOD} jobs are queued already; {dropped} dropped", loaded.id);
        loaded.push_log(line);
    }
    let mut call = commands::Call::new(hook);
    let mut commands = std::mem::take(&mut session.scratch.commands);
    for command in commands.drain(..) {
        commands::apply(session, loaded, world, &mut call, command, out);
    }
    // Back with its capacity, unless applying them queued new ones.
    if session.scratch.commands.is_empty() {
        session.scratch.commands = commands;
    }
}

#[cfg(test)]
mod frame_hook_tests {
    use avenue_mod_api::{CellXZ, Date, Money, ObjRef, ZoneType};

    use super::*;
    use crate::id::ModId;
    use crate::runtime::mods::Mods;
    use crate::runtime::registration::Registration;

    struct World;

    impl WorldView for World {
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

    /// A running native mod asking for 1% of a 10 ms step (100 us), timed by the wall clock (`Play`).
    fn camera_mod() -> (Mods, ModKey) {
        let mut mods = Mods::none();
        mods.session.timing = Timing::Play;
        let hooks: std::sync::Arc<dyn Hooks> = std::sync::Arc::new(Nothing);
        let mut loaded = LoadedMod::new(
            ModId::new("modern_camera").expect("a valid id"),
            Instance::Native(hooks),
            Registration::default(),
            ModStatus::Loaded(RunState::Running),
            None,
        );
        loaded.share = Some(0.01);
        let key = mods.push_loaded(loaded);
        mods.session.budget_ms = 10.0;
        (mods, key)
    }

    /// One call of `hook` that takes about 2 ms (twenty times the share of a step).
    fn slow_call(mods: &mut Mods, key: ModKey, hook: Hook) {
        let loaded = mods.loaded.get_mut(key).expect("the mod");
        let ran = call_sim(
            &mut mods.session,
            key,
            loaded,
            &World,
            Some(hook),
            &[],
            &mut Vec::new(),
            |_, _| {
                std::thread::sleep(std::time::Duration::from_millis(2));
            },
            |_| (),
        );
        assert!(ran.is_some());
    }

    fn status(mods: &Mods, key: ModKey) -> ModStatus {
        mods.loaded.get(key).expect("the mod").status.clone()
    }

    /// Behaviour: orbiting the camera while the city is paused calls `CameraInput` every frame with no sim step in
    /// between; that time is not the step's, so the next step's share check does not throttle (and, repeated, switch
    /// off) the mod. The same time spent in a sim hook does count.
    #[test]
    fn frame_hooks_are_not_charged_against_the_step_share() {
        let (mut mods, key) = camera_mod();
        for _ in 0..30 {
            slow_call(&mut mods, key, Hook::CameraInput);
            slow_call(&mut mods, key, Hook::MouseInput);
        }
        mods.settle_step(10.0);
        assert_eq!(status(&mods, key), ModStatus::Loaded(RunState::Running));
        slow_call(&mut mods, key, Hook::Tick);
        mods.settle_step(10.0);
        assert_eq!(status(&mods, key), ModStatus::Loaded(RunState::Throttled(2)), "a sim hook's time is the step's");
    }

    /// Behaviour: the frame hooks' clock is the step in a deterministic run (the same calls on every run) and the
    /// sim hooks' clock is always the step.
    #[test]
    fn the_frame_clock_is_the_step_when_deterministic() {
        let (mut mods, _) = camera_mod();
        mods.session.timing = Timing::Deterministic;
        mods.session.step = 41;
        assert_eq!(clock_of(&mods.session, Some(Hook::CameraInput)), 41);
        mods.session.timing = Timing::Play;
        assert_eq!(clock_of(&mods.session, Some(Hook::Tick)), 41);
        assert!(is_frame_hook(Some(Hook::TrafficDraw)) && !is_frame_hook(Some(Hook::Month)) && !is_frame_hook(None));
    }
}
