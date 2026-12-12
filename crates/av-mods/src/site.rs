//! The hook sites of the game: one function per wired hook, reachable from any crate without a handle.
//!
//! Deviation from the rewrite (which passed `Mods` through its `GameState`): the port has no such struct at the
//! sites, so the loaded runtime lives here as a [`Session`] in a thread-local, behind one `static ACTIVE` flag.
//! With no mod loaded a site costs one relaxed load and a branch, and the closure that would build the event
//! never runs (the same cost as the older `modapi::call`).
//!
//! Threading contract: `Mods` is `Send` and owned by the thread that runs the simulator; that thread calls
//! `install`. Sim hooks (`tick`, `month`, `vehicle_*`, `commute_trip`, `trip_goal_cost`, `edge_density`,
//! `traffic_network`) are only called from the sim thread. Draw hooks (`traffic_frame`, `traffic_draw`) are called
//! from the thread that runs `DoAnimationTick`, the same main thread today; when draw moves to another thread, the
//! draw side gets its own session and the API does not change. A thread without a session sees the defaults.
//!
//! A site takes the session out of the thread-local for the length of the call, so a call made from inside a hook
//! or from `WorldView::apply_command` finds nothing and gets the default. Commands a call queued are applied in
//! order, then the session is put back.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

use avenue_mod_api::{
    BridgeSpanEvent, BudgetRecalculatingEvent, CameraInputEvent, CarInstance, CliCommandEvent, Command,
    CommuteTripEvent, ConfirmAnsweredEvent, EdgeDensityEvent, Flow, Hook, MapColour, MonthEvent, ReceiptReason,
    RegionButtonEvent, TickEvent, TrafficDrawEvent, TrafficFrameEvent, TrafficNetworkEvent, TransportMapPaletteEvent,
    TripGoalCostEvent, VehicleDespawnEvent, VehiclePathEvent, VehicleReleaseEvent, VehicleSpawnEvent,
};
use avenue_mod_api::{CostDelta, RouteCommittedEvent, RouteCostTransformEvent};

use crate::id::ModId;
use crate::runtime::Mods;
pub use crate::runtime::jobs::{RegionJobHost, RegionJobReport};
use crate::thread_state::THREAD_STATE;
use crate::world::{Order, WorldView};

/// What the sites need: the runtime and the game, which it reads and which it carries the commands out in.
pub struct Session {
    pub mods: Mods,
    pub world: Box<dyn WorldView>,
}

impl Session {
    /// Hands the orders a call queued to the game, in order; why one failed goes in its mod's log, and a refusal
    /// whose text names a [`ReceiptReason`] also comes back to the mod as a `CommandReceipt`.
    fn carry_out(&mut self, orders: Vec<Order>) {
        for Order { owner, command } in orders {
            if let Err(why) = self.world.apply_command(&owner, &command) {
                if let Some(reason) = ReceiptReason::of_refusal(&why) {
                    self.mods.refuse_command(&owner, &command, reason);
                }
                self.mods.log_for(&owner, format!("a command was not carried out: {why}"));
            }
        }
    }
}

/// Why `avenue --mod-run <id>` got no exit code from the mod ([`cli_command`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliRefusal {
    /// No running mod has the id (not installed, off, or switched off by a fault).
    NotRunning,
    /// The mod runs but does not listen to `CliCommand`.
    NotSubscribed,
    /// The mod answered nothing: it has no command line, or not for these arguments.
    Declined,
    /// The mod's call failed: a wasm trap or deadline cuts the call like any other (the mod is switched off after
    /// too many cuts), a native panic switches the mod off.
    Faulted,
}

/// True while a session with at least one loaded mod is installed.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// The hooks any running mod of the installed session listens to, wire id `n` at bit `n % 64` of word `n / 64` (there
/// is no stable 128-bit atomic). A site reads it before it touches the thread-local session.
static SUBSCRIBED: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// Whether the site calls are timed ([`set_timing`]); the time and the count of timed calls.
static TIMING: AtomicBool = AtomicBool::new(false);
static NANOS: AtomicU64 = AtomicU64::new(0);
static CALLS: AtomicU32 = AtomicU32::new(0);

/// Whether any running mod listens to `hook`: one relaxed load, no thread-local.
#[inline]
#[must_use]
pub fn wants(hook: Hook) -> bool {
    let id = hook.wire_id() as usize;
    SUBSCRIBED[id / 64].load(Ordering::Relaxed) & (1 << (id % 64)) != 0
}

/// Mirrors the hooks `mods` listens to into [`SUBSCRIBED`].
fn publish(mods: &Mods) {
    let bits = mods.subscribed_bits();
    let low = u64::try_from(bits & u128::from(u64::MAX)).unwrap_or(u64::MAX);
    let high = u64::try_from(bits >> 64).unwrap_or(u64::MAX);
    SUBSCRIBED[0].store(low, Ordering::Relaxed);
    SUBSCRIBED[1].store(high, Ordering::Relaxed);
}

/// Turns the timing of site calls on or off (a live-only measurement; the caller decides when).
pub fn set_timing(on: bool) {
    TIMING.store(on, Ordering::Relaxed);
}

/// The nanoseconds spent in timed site calls and how many there were since the last take; both start again at 0.
#[must_use]
pub fn take_time() -> (u64, u32) {
    (NANOS.swap(0, Ordering::Relaxed), CALLS.swap(0, Ordering::Relaxed))
}

/// Installs the session on this thread; the sites are live only if a mod is loaded.
pub fn install(session: Session) {
    let loaded = !session.mods.load_order().is_empty();
    publish(&session.mods);
    THREAD_STATE.with(|tls| *tls.session.borrow_mut() = Some(Box::new(session)));
    ACTIVE.store(loaded, Ordering::Relaxed);
}

/// Takes the session back (quit, or a test).
pub fn uninstall() -> Option<Session> {
    ACTIVE.store(false, Ordering::Relaxed);
    for word in &SUBSCRIBED {
        word.store(0, Ordering::Relaxed);
    }
    THREAD_STATE.with(|tls| tls.session.borrow_mut().take()).map(|session| *session)
}

/// True while a mod is loaded.
#[must_use]
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Puts the session back; when the running set changed live meanwhile, `ACTIVE` is recomputed from it. The hooks it
/// listens to are published again either way.
fn put_back(mut session: Box<Session>) {
    if session.mods.take_live_changed() {
        ACTIVE.store(session.mods.has_running(), Ordering::Relaxed);
    }
    publish(&session.mods);
    THREAD_STATE.with(|tls| *tls.session.borrow_mut() = Some(session));
}

/// The runtime, for the Mods screen and the boot; `None` without a session on this thread.
pub fn with_mods<R>(f: impl FnOnce(&mut Mods) -> R) -> Option<R> {
    let mut session = THREAD_STATE.with(|tls| tls.session.borrow_mut().take())?;
    let result = f(&mut session.mods);
    put_back(session);
    Some(result)
}

/// The runtime with the world and the command queue, for the Mods screen's settings edits (they reach the mod through
/// `settings_changed`, whose commands the site applies in order). Not gated on a loaded mod: the screen also works when
/// every mod is off. `None` without a session on this thread.
pub fn with_session<R>(f: impl FnOnce(&mut Mods, &dyn WorldView, &mut Vec<Order>) -> R) -> Option<R> {
    let mut session = THREAD_STATE.with(|tls| tls.session.borrow_mut().take())?;
    let mut commands = Vec::new();
    let result = f(&mut session.mods, &*session.world, &mut commands);
    session.carry_out(commands);
    put_back(session);
    Some(result)
}

/// Tells the mods which screen the game is on (the city view or the region screen). From then on a frame, input or UI
/// hook only reaches the mods that run in it. No-op without a session.
pub fn enter_scope(scope: avenue_mod_api::Scope) {
    with_mods(|mods| mods.set_scope(scope));
}

/// Once per drawn frame, also while the city is paused: applies the queued `ModControl` requests (live enable,
/// disable, reload, settings file changed), delivers the gathered notices while the city is paused (no tick does),
/// recomputes `ACTIVE`, then sends `CameraInput` to its subscribers. Not
/// gated on a loaded mod: a request may enable the first one. No-op without a session.
pub fn frame(dt_secs: f32) {
    let Some(mut session) = THREAD_STATE.with(|tls| tls.session.borrow_mut().take()) else { return };
    let mut commands = Vec::new();
    session.mods.drain_control_in(&*session.world, &mut commands);
    session.mods.set_scope(session.world.scope());
    // A paused city has no tick to deliver the notices batching guests gathered: the frame does.
    if session.world.paused() {
        session.mods.flush_notices(&*session.world, &mut commands);
    }
    if session.mods.wants(Hook::CameraInput) {
        let paused = session.world.paused();
        let mut event = CameraInputEvent { seconds: dt_secs, paused, scope: session.mods.scope() };
        session.mods.camera_input(&*session.world, &mut event, &mut commands);
    }
    session.carry_out(commands);
    session.mods.take_live_changed();
    ACTIVE.store(session.mods.has_running(), Ordering::Relaxed);
    publish(&session.mods);
    THREAD_STATE.with(|tls| *tls.session.borrow_mut() = Some(session));
}

/// A city was opened with the mod records its save held (`Vec::new()` for a new city). Not gated on a loaded mod: the
/// records of disabled or absent mods are kept to be saved again unchanged. No-op without a session.
/// Then `CityOpened` goes to its subscribers.
pub fn city_opened(records: Vec<crate::SavedRecord>) {
    with_session(|mods, world, out| {
        mods.city_opened(records);
        mods.notify_city_opened(world, out);
    });
}

/// The mod records to save with the city, after `CitySaving` went to its subscribers. Empty without a session, and
/// with no loaded mod and no kept record, so a vanilla save gets no byte added. The stamp follows the open city's
/// size (see [`Mods::city_saving_sized`]).
#[must_use]
pub fn city_saving() -> Vec<crate::SavedRecord> {
    with_session(|mods, world, out| {
        mods.notify_city_saving(world, out);
        mods.city_saving_sized(world.city_cells())
    })
    .unwrap_or_default()
}

/// The city was closed: `CityClosed` goes to its subscribers, then no mod keeps anything of it. No-op without a
/// session.
pub fn city_closed() {
    with_session(|mods, world, out| {
        mods.notify_city_closed(world, out);
        mods.city_closed();
    });
}

/// The city is open and its simulation restored: `CityReady` goes to its subscribers. Called after the city's own init
/// (not from [`city_opened`], which runs before it), for a loaded and for a new city. Not gated on `ACTIVE`, like the
/// other lifecycle sites, so the event is never lost. No-op without a session.
pub fn city_ready() {
    with_session(|mods, world, out| mods.notify_city_ready(world, out));
}

/// A save finished, written or failed (`ok`): the mods' waiting notices, then `CitySaved` to its subscribers. Called
/// once per save attempt; a save that was never attempted (no city) sends nothing. No-op without a session.
pub fn city_saved(ok: bool) {
    with_session(|mods, world, out| mods.notify_city_saved(world, ok, out));
}

/// The region screen opened: `RegionOpened` to its subscribers. No-op without a session.
pub fn region_opened() {
    with_session(|mods, world, out| mods.notify_region_opened(world, out));
}

/// The region screen is about to close: `RegionClosed` to its subscribers. No-op without a session.
pub fn region_closed() {
    with_session(|mods, world, out| mods.notify_region_closed(world, out));
}

/// The player pressed `owner`'s region button `id`; `false` when `owner` has no such button to press, is not
/// running, or does not listen (see [`Mods::region_button_pressed_to`]), and without a session.
#[must_use]
pub fn region_button_pressed(owner: &str, id: &str) -> bool {
    with_session(|mods, world, out| {
        mods.region_button_pressed_to(world, owner, &mut RegionButtonEvent { id: id.to_owned() }, out)
    })
    .unwrap_or(false)
}

/// The player answered `owner`'s question `id` with `yes`; `false` when no such question of `owner` was waiting (see
/// [`Mods::confirm_answered_to`]), and without a session.
#[must_use]
pub fn confirm_answered(owner: &str, id: &str, yes: bool) -> bool {
    with_session(|mods, world, out| {
        mods.confirm_answered_to(world, owner, &mut ConfirmAnsweredEvent { id: id.to_owned(), yes }, out)
    })
    .unwrap_or(false)
}

/// `avenue --mod-run <owner> [args]`: the mod's exit code, or why there is none (see [`Mods::cli_command_to`]).
///
/// # Errors
/// The [`CliRefusal`]; `NotRunning` without a session.
pub fn cli_command(owner: &str, args: Vec<String>) -> Result<i32, CliRefusal> {
    with_session(|mods, world, out| mods.cli_command_to(world, owner, &CliCommandEvent { args }, out))
        .unwrap_or(Err(CliRefusal::NotRunning))
}

/// The game refused `owner`'s `command` for `reason` outside the mod's call (a save request dropped when the save
/// runs, a founding refused when the queue drains): the sender gets a `CommandReceipt` after the next step if it
/// listens. No-op without a session.
pub fn command_refused(owner: &str, command: &Command, reason: ReceiptReason) {
    with_mods(|mods| mods.refuse_command(owner, command, reason));
}

/// Once per drawn frame, on the region screen and in the city view alike: the region jobs' turn with `host` doing
/// the file work ([`Mods::pump_region_jobs`]): requests are packed and started, handed-back results published, and on
/// the region screen, where no tick runs, the due jobs are delivered as `JobDone` without a `Tick`. Gated on a loaded
/// mod: a vanilla game never touches the session. The region jobs that ended, in order.
pub fn pump_region_jobs(host: &mut dyn RegionJobHost) -> Vec<RegionJobReport> {
    run(Vec::new(), None, |mods, world, out| mods.pump_region_jobs(host, world, out))
}

/// The common path of every site. `hook` is the hook whose subscribers decide whether to call at all (`None`
/// for `tick`, which also runs jobs and systems); a hook nobody listens to returns before the thread-local is touched.
fn run<R>(default: R, hook: Option<Hook>, f: impl FnOnce(&mut Mods, &dyn WorldView, &mut Vec<Order>) -> R) -> R {
    if !ACTIVE.load(Ordering::Relaxed) || hook.is_some_and(|h| !wants(h)) {
        return default;
    }
    let started = TIMING.load(Ordering::Relaxed).then(Instant::now);
    let Some(mut session) = THREAD_STATE.with(|tls| tls.session.borrow_mut().take()) else {
        return default;
    };
    let mut commands = Vec::new();
    let result = f(&mut session.mods, &*session.world, &mut commands);
    session.carry_out(commands);
    publish(&session.mods);
    THREAD_STATE.with(|tls| *tls.session.borrow_mut() = Some(session));
    if let Some(started) = started {
        NANOS.fetch_add(u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX), Ordering::Relaxed);
        CALLS.fetch_add(1, Ordering::Relaxed);
    }
    result
}

/// One simulator tick. Gated on a loaded mod, not on `wants(Tick)`: jobs and systems run every tick.
pub fn tick(event: impl FnOnce() -> TickEvent, step_budget_ms: f32) {
    run((), None, |mods, world, out| mods.tick(world, &mut event(), step_budget_ms, out));
}

/// A month passed.
pub fn month(event: impl FnOnce() -> MonthEvent) {
    run((), Some(Hook::Month), |mods, world, out| mods.month(world, &mut event(), out));
}

/// A vehicle is about to spawn; `Cancel` stops it.
pub fn vehicle_spawn(event: impl FnOnce() -> VehicleSpawnEvent) -> Flow {
    run(Flow::Continue, Some(Hook::VehicleSpawn), |mods, world, out| mods.vehicle_spawn(world, &mut event(), out))
}

/// A mod's path for a vehicle, if one answers.
pub fn vehicle_path(event: impl FnOnce() -> VehiclePathEvent) -> Option<u32> {
    run(None, Some(Hook::VehiclePath), |mods, world, _| mods.vehicle_path(world, &event()))
}

/// True when a mod cancels the release (keeps the vehicle alive).
pub fn vehicle_keep_alive(event: impl FnOnce() -> VehicleReleaseEvent) -> bool {
    run(false, Some(Hook::VehicleKeepAlive), |mods, world, out| {
        mods.vehicle_keep_alive(world, &mut event(), out) == Flow::Cancel
    })
}

/// A vehicle leaves.
pub fn vehicle_despawn(event: impl FnOnce() -> VehicleDespawnEvent) {
    run((), Some(Hook::VehicleDespawn), |mods, world, out| mods.vehicle_despawn(world, &mut event(), out));
}

/// A commute trip was made.
pub fn commute_trip(event: impl FnOnce() -> CommuteTripEvent) {
    run((), Some(Hook::CommuteTrip), |mods, world, out| mods.commute_trip(world, &mut event(), out));
}

/// A mod's cost of a trip goal, if one answers.
pub fn trip_goal_cost(event: impl FnOnce() -> TripGoalCostEvent) -> Option<f32> {
    run(None, Some(Hook::TripGoalCost), |mods, world, _| mods.trip_goal_cost(world, &event()))
}

/// A mod's density for one (from, to) pair of an edge, if one answers.
pub fn edge_density(event: impl FnOnce() -> EdgeDensityEvent) -> Option<f32> {
    run(None, Some(Hook::EdgeDensity), |mods, world, _| mods.edge_density(world, &event()))
}

/// A mod's whole table of one cell (`table[from][to]`, already rounded), if one answers: the first complete table in
/// load order.
pub fn edge_table(event: impl FnOnce() -> avenue_mod_api::EdgeTableEvent) -> Option<[[u16; 4]; 4]> {
    run(None, Some(Hook::EdgeTable), |mods, world, _| mods.edge_table(world, &event()))
}

/// The budget is about to be recalculated (the monthly pass, or a department edit): `BudgetRecalculating` to its
/// subscribers, whose commands are carried out before this returns.
pub fn budget_recalculating(event: impl FnOnce() -> BudgetRecalculatingEvent) {
    run((), Some(Hook::BudgetRecalculating), |mods, world, out| mods.budget_recalculating(world, &mut event(), out));
}

/// The step of a bridge drag the far abutment goes on, if a mod answers: the first answer in load order. `None`
/// leaves the game's own walk; the event is never built when no running mod listens.
pub fn bridge_far_abutment(event: impl FnOnce() -> BridgeSpanEvent) -> Option<u32> {
    run(None, Some(Hook::BridgeFarAbutment), |mods, world, _| mods.bridge_far_abutment(world, &event()))
}

/// The traffic network changed.
pub fn traffic_network(event: impl FnOnce() -> TrafficNetworkEvent) {
    run((), Some(Hook::TrafficNetwork), |mods, world, out| mods.traffic_network(world, &mut event(), out));
}

/// A traffic frame starts; the subscribers may add cars to `cars`.
pub fn traffic_frame(event: impl FnOnce() -> TrafficFrameEvent, cars: &mut Vec<CarInstance>) {
    run((), Some(Hook::TrafficFrame), |mods, _, _| mods.traffic_frame(&event(), cars));
}

/// The cars of this frame are drawn; the subscribers may add cars to `cars`.
pub fn traffic_draw(event: impl FnOnce() -> TrafficDrawEvent, cars: &mut Vec<CarInstance>) {
    run((), Some(Hook::TrafficDraw), |mods, _, _| mods.traffic_draw(&event(), cars));
}

/// The transport map builds its palette: each subscriber's colours with its id, in load order (see
/// [`Mods::transport_map_palette`]). Empty when no running mod listens; the event is then never built.
pub fn transport_map_palette(event: impl FnOnce() -> TransportMapPaletteEvent) -> Vec<(ModId, Vec<MapColour>)> {
    run(Vec::new(), Some(Hook::TransportMapPalette), |mods, world, out| {
        mods.transport_map_palette(world, &event(), out)
    })
}

/// A route slot is about to publish a new inputs revision: every subscriber's cost adjustments with its id, in load
/// order (see [`Mods::route_cost_transform`]). Called on the game thread, never from the trip worker. Empty when no
/// running mod listens; the event is then never built.
pub fn route_cost_transform(event: impl FnOnce() -> RouteCostTransformEvent) -> Vec<(ModId, Vec<CostDelta>)> {
    run(Vec::new(), Some(Hook::RouteCostTransform), |mods, world, out| mods.route_cost_transform(world, &event(), out))
}

/// A provider's route was committed: the notice to its observers (see [`Mods::notify_route_committed`]). The event is
/// never built when no running mod listens.
pub fn route_committed(event: impl FnOnce() -> RouteCommittedEvent) {
    run((), Some(Hook::RouteCommitted), |mods, world, out| mods.notify_route_committed(world, &mut event(), out));
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use avenue_mod_api::{API, CellXZ, Date, Hooks, Money, NativeMod, ObjRef, Registrar, ZoneType};

    use super::*;
    use crate::thread_state::THREAD_STATE;
    use crate::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Timing, run_inline};

    /// The sites share process-wide flags, so these tests run one at a time.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    const MANIFEST: &str = "id = \"probe\"\nname = \"probe\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"traffic\", \"ui\"]\n[native]\nbuild = \"test\"\n";

    /// Listens to `Month` and to `RegionButtonPressed`, whose wire id is above 63.
    struct Probe;

    impl Hooks for Probe {
        fn register(&self, r: &mut dyn Registrar) {
            r.subscribe(Hook::Month);
            r.subscribe(Hook::RegionButtonPressed);
        }
    }

    fn entry() -> NativeMod {
        NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Probe) } }
    }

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

    /// Installs a session whose one mod, on and trusted, runs the probe; the folder is kept alive by the caller.
    fn install_probe() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temp folder");
        let paths = ModPaths { mods_dir: dir.path().join("mods"), settings_dir: dir.path().join("settings") };
        std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
        std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
        let mut choices = Choices::default();
        choices.set_enabled(ModId::new("probe").expect("a valid id"), true);
        choices.set_trusted("probe@1.0.0".to_owned(), true);
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
        let mods = Mods::load(LoadOptions {
            paths: Some(paths),
            linked: vec![Linked { locales: &[], manifest: MANIFEST, entry }],
            build: "test".to_owned(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        install(Session { mods, world: Box::new(World) });
        assert!(active(), "the probe runs");
        dir
    }

    fn density_event() -> avenue_mod_api::EdgeDensityEvent {
        avenue_mod_api::EdgeDensityEvent {
            cell: CellXZ { x: 1, z: 1 },
            from: avenue_mod_api::Edge::West,
            to: avenue_mod_api::Edge::East,
            travel: 0,
            both: false,
        }
    }

    /// Behaviour: a site whose hook no running mod listens to returns its default without touching the thread-local
    /// session, even while the session is borrowed elsewhere (where a take would panic). Why: an unsubscribed hook
    /// must cost one load and a branch, not a borrow, a move of the session and a put back.
    #[test]
    fn an_unsubscribed_site_does_not_touch_the_session() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _dir = install_probe();
        let built = std::cell::Cell::new(false);
        THREAD_STATE.with(|tls| {
            let _held = tls.session.borrow();
            let answer = edge_density(|| {
                built.set(true);
                density_event()
            });
            assert_eq!(answer, None);
        });
        assert!(!built.get(), "no event is built for a hook nobody listens to");
        assert!(uninstall().is_some());
    }

    /// Behaviour: a hook whose wire id is above 63 is mirrored into the second word and `wants` it; a hook nobody
    /// listens to is not wanted; after `uninstall` nothing is.
    #[test]
    fn wants_covers_ids_above_63() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _dir = install_probe();
        assert!(Hook::RegionButtonPressed.wire_id() >= 64);
        assert!(wants(Hook::RegionButtonPressed));
        assert!(wants(Hook::Month));
        assert_eq!(SUBSCRIBED[1].load(Ordering::Relaxed), 1 << (Hook::RegionButtonPressed.wire_id() - 64));
        assert_eq!(SUBSCRIBED[0].load(Ordering::Relaxed), 1 << Hook::Month.wire_id());
        assert!(!wants(Hook::ConfirmAnswered));
        assert!(!wants(Hook::EdgeDensity));
        assert!(uninstall().is_some());
        assert!(!wants(Hook::RegionButtonPressed) && !wants(Hook::Month));
    }

    /// Behaviour: with timing on, only the calls that pass the mask are counted (100 unsubscribed edge-density
    /// calls and 2 month calls count 2); taking the time starts it again at 0, and with timing off nothing counts.
    #[test]
    fn site_time_counts_only_subscribed_calls() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _dir = install_probe();
        let _ = take_time();
        set_timing(true);
        for _ in 0..100 {
            assert_eq!(edge_density(density_event), None);
        }
        month(|| avenue_mod_api::MonthEvent { date: Date::default() });
        month(|| avenue_mod_api::MonthEvent { date: Date::default() });
        let (nanos, calls) = take_time();
        assert_eq!(calls, 2);
        assert!(nanos > 0);
        assert_eq!(take_time(), (0, 0));
        set_timing(false);
        month(|| avenue_mod_api::MonthEvent { date: Date::default() });
        assert_eq!(take_time(), (0, 0));
        assert!(uninstall().is_some());
    }
}
