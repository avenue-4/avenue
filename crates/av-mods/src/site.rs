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
    CameraInputEvent, CarInstance, CommuteTripEvent, EdgeDensityEvent, Flow, Hook, MapColour, MonthEvent, TickEvent,
    TrafficDrawEvent, TrafficFrameEvent, TrafficNetworkEvent, TransportMapPaletteEvent, TripGoalCostEvent,
    VehicleDespawnEvent, VehiclePathEvent, VehicleReleaseEvent, VehicleSpawnEvent,
};

use crate::id::ModId;
use crate::runtime::Mods;
use crate::thread_state::THREAD_STATE;
use crate::world::{Order, WorldView};

/// What the sites need: the runtime and the game, which it reads and which it carries the commands out in.
pub struct Session {
    pub mods: Mods,
    pub world: Box<dyn WorldView>,
}

impl Session {
    /// Hands the orders a call queued to the game, in order; why one failed goes in its mod's log.
    fn carry_out(&mut self, orders: Vec<Order>) {
        for Order { owner, command } in orders {
            if let Err(why) = self.world.apply_command(&owner, &command) {
                self.mods.log_for(&owner, format!("a command was not carried out: {why}"));
            }
        }
    }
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
