//! Boots the mod system (docs/ARCHITECTURE.md, "Mods"; docs/MODDING.md).
//! [`boot`] runs in PreFrameWorkInit, on the game thread, after the user folders are known and before code plugins are added. It finds the mods (the compiled-in code mods of the `mods` crate and the `.citymod` packages in the mods folder: `AVENUE_MODS`, or the OS's per-user folder), reads the choices, orders them, registers the mods (`av_mods::Mods::load`) and installs the session the hook sites use (`av_mods::site`). Then SetupResources registers the folders of the loaded mods' content after the Plugins folders ([`register_data_mod_folders`]), in load order, so a later mod overrides as plugins do.
//! While the game runs, [`start_live_watcher`] polls the mod folders (`av_mods::LiveWatcher`): changes to `choices.toml` and `<id>.toml`, and a rebuilt `.citymod`, reach the running set as `ModControl` requests, applied at the next drawn frame. Automated and deterministic runs never start it.
//! Nothing here panics or stops the game: every problem is logged (`[mods] ...` on standard error) and listed on the Mods screen. With no mod loaded the sites stay on their one-atomic fast path and the game runs unchanged.

use std::ffi::OsString;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use av_mods::provider::{ModsRoutePort, ProviderCache, ProviderLimits};
use av_mods::site::{self, Session};
use av_mods::{
    Linked, LiveWatcher, LoadOptions, ModControlTx, ModError, ModPaths, Mods, ModsProfile, Spawn, Timing, run_inline,
};

/// The folder an automated run takes its mod folders from, when one set it ([`isolate`]).
static ISOLATED: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The decision mask last handed to the engine ([`sync_decision_mask`]).
static DECISION_MASK: AtomicU64 = AtomicU64::new(0);
/// The pure decision mask last handed to the engine ([`sync_decision_mask`]).
static PURE_DECISION_MASK: AtomicU64 = AtomicU64::new(0);
/// The runtime's revision ([`Mods::revision`]) the engine's memo of pure answers was last valid for.
static DECISION_REVISION: AtomicU64 = AtomicU64::new(0);

/// The running file watch, if one was started ([`start_live_watcher`]).
static WATCHER: Mutex<Option<LiveWatcher>> = Mutex::new(None);

/// This exists only in Avenue. It starts the live file watch of `paths`, replacing a running one,
/// sending its requests through `tx`. Returns whether a watch runs. Not in an automated run
/// (`AVENUE_BACKGROUND` / `AVENUE_AUTOMATED`) nor in deterministic mode: there a run must not
/// depend on files changing under it.
pub fn start_live_watcher(paths: ModPaths, tx: ModControlTx) -> bool {
    if framework::vanilla::vanilla() || crate::platform::automated_run() || framework::clock::deterministic() {
        return false;
    }
    stop_live_watcher();
    match LiveWatcher::start(paths, tx, av_mods::POLL_INTERVAL) {
        Ok(watcher) => {
            *WATCHER.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(watcher);
            true
        }
        Err(error) => {
            crate::log_line!("[mods] the live file watch did not start: {error}");
            false
        }
    }
}

/// This exists only in Avenue. It stops the live file watch and waits for its thread;
/// nothing when none runs.
pub fn stop_live_watcher() {
    let watcher = WATCHER.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    if let Some(watcher) = watcher {
        watcher.stop();
    }
}

/// This exists only in Avenue, for tooling. An automated run never reads the owner's mods. From now
/// on, unless `AVENUE_MODS` / `AVENUE_MODS_SETTINGS` say otherwise, this process's mods folder is
/// `root/Mods` and its settings folder `root/ModSettings` (empty, or missing, so every mod is off).
/// The test kernel (`av_test::Kernel::boot`) calls it with a folder of its own user dir; the game
/// binary does it by itself in an automated run ([`crate::platform::automated_run`]);
/// tools/sc4kit's runner sets both variables for every run it starts. Without it a kernel test, the
/// scenario bank, the crawler or the gate read `enabled.toml` in the owner's `ModSettings` and
/// ran his mods.
pub fn isolate(root: &Path) {
    *ISOLATED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(root.to_path_buf());
    release_engine_hooks();
}

/// The engine's decision handler ([`framework::extension::decide::install`]): the running mods' fold of the game's
/// answer at `site` (`Mods::decide`). The game's own answer when no session is on this thread (another thread, or a
/// mod call under way) or the mod API has no such site.
fn decide_with_mods(site: framework::extension::decide::Site, args: [i64; 4], current: i64) -> i64 {
    let Some(site) = avenue_mod_api::DecisionSite::from_id(u32::from(site.id())) else { return current };
    site::with_mods(|mods| mods.decide(site, args, current)).unwrap_or(current)
}

/// Hands the engine the decision sites the running mods answer and those it may memoise
/// ([`Mods::pure_decision_mask`]), when they changed since the last call. When only the runtime's `revision` moved
/// (a setting written, a mod reloaded with the same sites) the memo of pure answers is dropped instead.
pub fn sync_decision_mask(mask: u64, pure_mask: u64, revision: u64) {
    let mask_moved = DECISION_MASK.swap(mask, Ordering::Relaxed) != mask;
    let pure_moved = PURE_DECISION_MASK.swap(pure_mask, Ordering::Relaxed) != pure_mask;
    let revision_moved = DECISION_REVISION.swap(revision, Ordering::Relaxed) != revision;
    if mask_moved || pure_moved {
        framework::extension::decide::set_masks(mask, pure_mask);
    } else if revision_moved {
        framework::extension::decide::invalidate_memo();
    }
    if mask_moved || pure_moved || revision_moved {
        // The mods or their settings changed: the transport map asks for its palette again at its next build.
        av_networks::extension_hooks::bump_map_palette_revision();
    }
}

/// [`sync_decision_mask`] with what `mods` answers now, and the network tool's seams with the hooks they listen to
/// ([`sync_engine_seams`]).
pub fn sync_decisions_of(mods: &Mods) {
    sync_decision_mask(mods.decision_mask(), mods.pure_decision_mask(), mods.revision());
    sync_engine_seams(mods);
}

/// Registers the far-abutment seam of the network tool while a running mod listens to `BridgeFarAbutment`, and
/// removes it otherwise, so a drag nobody answers computes no step facts. Changes the slot only when it must.
fn sync_engine_seams(mods: &Mods) {
    use av_networks::extension_hooks::{
        bridge_far_abutment_hooked, register_bridge_far_abutment_hook, unregister_bridge_far_abutment_hook,
    };
    let wanted = mods.wants(avenue_mod_api::Hook::BridgeFarAbutment);
    if wanted && !bridge_far_abutment_hooked() {
        register_bridge_far_abutment_hook(crate::mod_world::bridge::far_abutment_hook);
    } else if !wanted && bridge_far_abutment_hooked() {
        unregister_bridge_far_abutment_hook();
    }
    retire_route_owners(mods);
}

/// The replaceable game system the trip search runs through, as `(slot, major)`.
const ROUTE_SLOT: (&str, u16) = ("traffic.routes", 1);

thread_local! {
    /// The route provider factories of this session ([`ProviderCache`]): made when a city first opens with the slot
    /// claimed, then kept, so a reopened city reuses the compiled provider.
    static ROUTE_PROVIDERS: std::cell::RefCell<Option<ProviderCache>> = const { std::cell::RefCell::new(None) };
}

/// This exists only in Avenue. At city open: offers the new city's simulator the route port of the mod holding
/// `traffic.routes@1` ([`av_mods::provider::offer_route_port`]), or withdraws any offer when nothing holds it. A slot
/// claimed by a provider that cannot run (refused factory, owner switched off or gone this session) gets a paused
/// port: the claimed work pauses, the game's own search does not silently resume. A vanilla session makes nothing.
pub(crate) fn offer_route_provider(mods: &Mods) {
    let (slot, major) = ROUTE_SLOT;
    let port = ROUTE_PROVIDERS.with(|cell| {
        let mut cell = cell.borrow_mut();
        let owner = mods.route_provider_owner(slot, major);
        if cell.is_none() && owner.is_none() {
            return None;
        }
        let timing = if framework::clock::deterministic() { Timing::Deterministic } else { Timing::Play };
        let cache = cell.get_or_insert_with(|| ProviderCache::new(timing, ProviderLimits::default()));
        match cache.route_port(mods, slot, major)? {
            Ok(port) => Some(port),
            Err(fault) => {
                crate::log_line!("[mods] the route provider cannot run, its work pauses: {fault}");
                owner.map(|owner| ModsRoutePort::paused(owner.system))
            }
        }
    });
    av_mods::provider::offer_route_port(port);
}

/// Pauses the route ports of an owner that was reloaded, disabled, unloaded or switched off since its port was made
/// ([`ProviderCache::sync`]). Nothing to do in a session that never claimed the slot.
fn retire_route_owners(mods: &Mods) {
    ROUTE_PROVIDERS.with(|cell| {
        if let Some(cache) = cell.borrow_mut().as_mut()
            && cache.sync(mods) > 0
        {
            crate::log_line!("[mods] the route provider's owner changed; its work pauses");
        }
    });
}

/// This exists only in Avenue. The opened city (loaded or new) finished its init: the route provider offered to its
/// simulator ([`offer_route_provider`]), then `CityReady` to the mods that listen to it. Nothing is called when none
/// does.
pub fn city_ready() {
    site::with_mods(|mods| offer_route_provider(mods));
    if site::wants(avenue_mod_api::Hook::CityReady) {
        site::city_ready();
    }
}

/// This exists only in Avenue. A save of the open city was attempted and `ok` says whether it was written:
/// `CitySaved` to the mods that listen to it. Nothing is called when none does.
pub fn city_saved(ok: bool) {
    if site::wants(avenue_mod_api::Hook::CitySaved) {
        site::city_saved(ok);
    }
}

/// Points the engine's decision sites and rules at a freshly loaded runtime.
fn hook_engine(mods: &Mods) {
    crate::mod_world::rules::forget_session();
    crate::mod_world::rules::sync_session(mods);
    crate::mod_world::rules::publish_current();
    let mask = mods.decision_mask();
    let pure_mask = mods.pure_decision_mask();
    DECISION_MASK.store(mask, Ordering::Relaxed);
    PURE_DECISION_MASK.store(pure_mask, Ordering::Relaxed);
    DECISION_REVISION.store(mods.revision(), Ordering::Relaxed);
    framework::extension::decide::install(decide_with_mods, mask, pure_mask);
    av_networks::extension_hooks::register_map_palette_hook(crate::mod_world::map_palette::palette_hook);
    sync_engine_seams(mods);
}

/// One test at a time installs a handler at the engine's decision sites: they are the process's.
#[cfg(test)]
pub(crate) fn decide_turn() -> std::sync::MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Takes the engine's decision sites and rules back to the original game: no handler, no mod rule.
pub fn release_engine_hooks() {
    DECISION_MASK.store(0, Ordering::Relaxed);
    PURE_DECISION_MASK.store(0, Ordering::Relaxed);
    framework::extension::decide::uninstall();
    av_networks::extension_hooks::unregister_map_palette_hook();
    av_networks::extension_hooks::unregister_bridge_far_abutment_hook();
    crate::mod_world::rules::forget_session();
    crate::mod_world::rules::publish_current();
}

/// The folders of an isolated run (see [`isolate`]): each variable that is set (and not empty)
/// wins, the other folder is under `root`.
pub fn isolated_paths(mods_env: Option<OsString>, settings_env: Option<OsString>, root: &Path) -> ModPaths {
    let set = |v: Option<OsString>| v.filter(|v| !v.is_empty()).map(PathBuf::from);
    ModPaths {
        mods_dir: set(mods_env).unwrap_or_else(|| root.join("Mods")),
        settings_dir: set(settings_env).unwrap_or_else(|| root.join("ModSettings")),
    }
}

/// This exists only in Avenue: the folders of a `--vanilla` run, both under `root` and never the owner's, whatever
/// `AVENUE_MODS` and `AVENUE_MODS_SETTINGS` say, so no mod of the owner's is found.
pub fn vanilla_paths(root: &Path) -> ModPaths {
    ModPaths { mods_dir: root.join("Mods"), settings_dir: root.join("ModSettings") }
}

/// The folders of this run: an isolated run's ([`isolate`], or the binary's automated run under the
/// temporary folder), else the environment's; in this crate's unit tests none (every mod off).
fn paths() -> Result<ModPaths, ModError> {
    if framework::vanilla::vanilla() {
        let root = std::env::temp_dir().join(format!("sc4port-vanilla-mods-{}", std::process::id()));
        return Ok(vanilla_paths(&root));
    }
    if cfg!(test) {
        return Err(ModError::NoUserFolder);
    }
    let root = ISOLATED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().or_else(|| {
        crate::platform::automated_run()
            .then(|| std::env::temp_dir().join(format!("sc4port-automated-mods-{}", std::process::id())))
    });
    match root {
        Some(root) => {
            let p = isolated_paths(
                std::env::var_os(av_mods::names::MODS_ENV),
                std::env::var_os(av_mods::names::SETTINGS_ENV),
                &root,
            );
            crate::log_line!(
                "[mods] automated run: mods {}, settings {} (AVENUE_MODS / AVENUE_MODS_SETTINGS choose others)",
                p.mods_dir.display(),
                p.settings_dir.display()
            );
            Ok(p)
        }
        None => ModPaths::from_env(),
    }
}

/// Boots the mod system (no compiled-in mods; WASM and data mods come from the folders of the environment), then
/// starts the live file watch (a player's run only, [`start_live_watcher`]).
pub fn boot() {
    // `--vanilla`: no compiled-in mod is even listed, and no file watch looks at the folders.
    if framework::vanilla::vanilla() {
        let _ = boot_with(Vec::new(), paths());
    } else if let Some((paths, tx)) = boot_with(Vec::new(), paths()) {
        start_live_watcher(paths, tx);
    }
}

/// This exists only in Avenue: how jobs reach a worker. Play: a bounded pool of threads shared by every mod
/// ([`JobPool`]); Deterministic: on the caller, so a run repeats.
fn spawner(timing: Timing) -> Spawn {
    match timing {
        Timing::Deterministic => run_inline(),
        Timing::Play => {
            let pool = JobPool::shared();
            Box::new(move |job| pool.submit(job))
        }
    }
}

/// The most worker threads all mods' jobs may use at once: the machine's parallelism, kept between 2 and 8.
fn worker_limit() -> usize {
    std::thread::available_parallelism().map_or(4, std::num::NonZeroUsize::get).clamp(2, 8)
}

/// A bounded set of worker threads shared by every mod. A mod that asks for hundreds of jobs at once (even one
/// with no capabilities) queues them behind the limit instead of starting a thread each.
struct JobPool {
    limit: usize,
    state: Mutex<PoolState>,
}

#[derive(Default)]
struct PoolState {
    running: usize,
    queue: std::collections::VecDeque<av_mods::Job>,
}

impl JobPool {
    /// The pool every mod's jobs go through.
    fn shared() -> std::sync::Arc<JobPool> {
        static POOL: std::sync::OnceLock<std::sync::Arc<JobPool>> = std::sync::OnceLock::new();
        POOL.get_or_init(|| std::sync::Arc::new(JobPool::new(worker_limit()))).clone()
    }

    fn new(limit: usize) -> JobPool {
        JobPool { limit: limit.max(1), state: Mutex::new(PoolState::default()) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, PoolState> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Runs the job on a free worker, or queues it until one is free.
    fn submit(self: &std::sync::Arc<Self>, job: av_mods::Job) {
        {
            let mut st = self.lock();
            if st.running >= self.limit {
                st.queue.push_back(job);
                return;
            }
            st.running += 1;
        }
        let pool = self.clone();
        let spawned = std::thread::Builder::new().name("mod-job".into()).spawn(move || {
            let mut next = Some(job);
            while let Some(job) = next.take() {
                // A panicking job ends that job only; the worker goes on to the queue.
                let _ = catch_unwind(AssertUnwindSafe(job));
                let mut st = pool.lock();
                next = st.queue.pop_front();
                if next.is_none() {
                    st.running -= 1;
                }
            }
        });
        if let Err(e) = spawned {
            // The OS refused a new thread: give the worker slot back instead of leaking it.
            let mut st = self.lock();
            st.running -= 1;
            crate::log_line!("mod job pool: could not start a worker thread: {e}");
        }
    }
}

/// [`boot`] with the code mods and folders given. Installs the session (also with no mod loaded, so the Mods
/// screen reaches the runtime through `site::with_mods`); if the host itself panicked (a bug in av_mods,
/// logged) the game runs with no session and so no mod. Returns the folders and the control queue a live file
/// watch needs, when there are folders.
pub fn boot_with(linked: Vec<Linked>, paths: Result<ModPaths, ModError>) -> Option<(ModPaths, ModControlTx)> {
    boot_with_profile(linked, paths, profile_from_env())
}

/// The mods profile `AVENUE_MODS_PROFILE` chooses (the launcher sets it from its own setting); the default
/// (compatibility) one when it is unset, or, logged, when it names no profile.
fn profile_from_env() -> ModsProfile {
    ModsProfile::from_env().unwrap_or_else(|why| {
        crate::log_line!("[mods] {why}; the {} profile is used", ModsProfile::default().name());
        ModsProfile::default()
    })
}

/// [`boot_with`] under the mods `profile`: a profile that refuses native code leaves every native package, and every
/// package that needs one, off before any of it is built or loaded, each with a problem on the Mods screen.
pub fn boot_with_profile(
    linked: Vec<Linked>,
    paths: Result<ModPaths, ModError>,
    profile: ModsProfile,
) -> Option<(ModPaths, ModControlTx)> {
    let timing = if framework::clock::deterministic() { Timing::Deterministic } else { Timing::Play };
    let options = LoadOptions {
        paths: paths.ok(),
        linked,
        build: env!("CARGO_PKG_VERSION").into(),
        timing,
        spawn: spawner(timing),
    };
    if profile != ModsProfile::default() {
        crate::log_line!("[mods] mods profile: {} (native packages are refused)", profile.name());
    }
    let Ok(mut mods) = catch_unwind(AssertUnwindSafe(|| av_mods::with_profile(profile, || Mods::load(options)))) else {
        crate::log_line!("[mods] the mod system failed to start; every mod is off");
        site::uninstall();
        release_engine_hooks();
        return None;
    };
    for p in mods.problems() {
        crate::log_line!("[mods] {p}");
    }
    let order = mods.load_order();
    if !order.is_empty() {
        let ids: Vec<&str> = order.iter().map(av_mods::ModId::as_str).collect();
        crate::log_line!("[mods] loaded in order: {}", ids.join(", "));
    }
    // The mods own their systems (added and replaced, against the game's catalogue) before their first hook.
    mods.bind_base_catalogue();
    let mut boot_orders = Vec::new();
    mods.notify_enabled(&crate::mod_world::CityWorld, &mut boot_orders);
    let watch = mods.paths().cloned().map(|paths| (paths, mods.control()));
    hook_engine(&mods);
    let world = crate::mod_world::CityWorld;
    for order in &boot_orders {
        if matches!(order.command, avenue_mod_api::Command::Camera(avenue_mod_api::CameraCommand::SetRenderHint(_))) {
            let _ = av_mods::WorldView::apply_command(&world, order.owner.as_str(), &order.command);
        }
    }
    site::install(Session { mods, world: Box::new(world) });
    watch
}

/// The folders of the loaded mods' content, in load order, as the plugin loader takes a directory (with the
/// trailing separator). Each mod's content is unpacked under `<settings folder>/content/<id>`.
pub fn data_mod_folders() -> Vec<String> {
    let found = site::with_mods(|mods| {
        let root = mods.paths().map(|p| p.settings_dir.join("content"))?;
        Some(mods.extract_content(&root))
    })
    .flatten();
    let Some((folders, problems)) = found else { return Vec::new() };
    for p in &problems {
        crate::log_line!("[mods] {p}");
    }
    folders
        .into_iter()
        .map(|d| {
            let mut s = d.to_string_lossy().into_owned();
            if !s.ends_with(std::path::MAIN_SEPARATOR) && !s.ends_with('/') {
                s.push(std::path::MAIN_SEPARATOR);
            }
            s
        })
        .collect()
}

/// `SetupResources`' plugin steps for each mod content folder (after the user Plugins folder): every
/// non-".dat" file of the tree that `IsDatabaseFile` accepts, then the folder as a multi-packed
/// segment. Registration is `push_front`, so the last folder wins, as the original's plugin order.
pub fn register_data_mod_folders() {
    for dir in data_mod_folders() {
        let mut list = Vec::new();
        crate::res::read_directory_file_entries_recursive(&dir, "*", &mut list);
        for f in &list {
            if !crate::res::get_path_extension(f).eq_ignore_ascii_case(".dat") {
                crate::app::reg::setup_plugin_file_segment(f);
            }
        }
        crate::app::reg::setup_packed_file_segment(&dir, true, false);
    }
}

#[cfg(test)]
mod tests_decision_sites;

#[cfg(test)]
mod tests {
    use super::*;

    /// Many jobs never run on more threads than the pool's limit, and every one of them still runs.
    #[test]
    fn job_pool_bounds_concurrent_workers() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, mpsc};
        let pool = Arc::new(JobPool::new(3));
        let (live, peak) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (tx, rx) = mpsc::channel();
        for _ in 0..64 {
            let (live, peak, tx) = (live.clone(), peak.clone(), tx.clone());
            pool.submit(Box::new(move || {
                let now = live.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(2));
                live.fetch_sub(1, Ordering::SeqCst);
                tx.send(()).unwrap();
            }));
        }
        for _ in 0..64 {
            rx.recv_timeout(std::time::Duration::from_secs(10)).expect("every queued job runs");
        }
        assert!(peak.load(Ordering::SeqCst) <= 3, "peak {}", peak.load(Ordering::SeqCst));
    }

    /// A panicking job does not take the pool's accounting with it.
    #[test]
    fn job_pool_survives_a_panicking_job() {
        use std::sync::{Arc, mpsc};
        let pool = Arc::new(JobPool::new(1));
        pool.submit(Box::new(|| panic!("job panic (expected by the test)")));
        let (tx, rx) = mpsc::channel();
        pool.submit(Box::new(move || tx.send(()).unwrap()));
        rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the next job runs");
    }

    #[test]
    fn worker_limit_is_between_2_and_8() {
        assert!((2..=8).contains(&worker_limit()));
    }

    fn paths(root: &std::path::Path) -> ModPaths {
        ModPaths { mods_dir: root.join("Mods"), settings_dir: root.join("Settings") }
    }

    /// Behaviour: an isolated run's folders are under its own root unless a variable names one.
    /// Why: port-only tooling; automated runs must not read the owner's choices.
    #[test]
    fn isolated_runs_use_their_own_folders_unless_the_caller_named_them() {
        let root = std::path::Path::new("/run");
        let p = isolated_paths(None, Some("".into()), root);
        assert_eq!(p, ModPaths { mods_dir: "/run/Mods".into(), settings_dir: "/run/ModSettings".into() });
        let p = isolated_paths(Some("/m".into()), None, root);
        assert_eq!(p, ModPaths { mods_dir: "/m".into(), settings_dir: "/run/ModSettings".into() });
    }

    /// Behaviour: a unit test sees no user folder, so every mod is off and no site is live.
    /// Why: port-only; the original has no mods, and with none loaded the game must be the original.
    #[test]
    fn unit_tests_see_no_user_mods() {
        assert!(matches!(super::paths(), Err(ModError::NoUserFolder)));
        boot();
        assert!(!site::active(), "no mod loaded: the sites stay on the default path");
        assert!(data_mod_folders().is_empty());
        let listed = site::with_mods(|m| m.rows().len()).unwrap();
        assert_eq!(listed, 0, "no compiled-in mod is listed");
        assert!(site::with_mods(|m| m.load_order().is_empty()).unwrap());
        site::uninstall();
    }

    /// The example `monthly_report` (examples/mods), which the game does not link.
    fn with_monthly_report() -> Vec<Linked> {
        let mut all = Vec::new();
        all.push(Linked {
            locales: &[],
            manifest: include_str!("../../../examples/mods/monthly_report/mod.toml"),
            entry: monthly_report::mod_entry,
        });
        all
    }

    /// An enabled code mod is loaded and its month hook runs through the site.
    /// The site is the single path from the time-passage simulation to a mod.
    #[test]
    fn an_enabled_code_mod_gets_the_month() {
        let dir = tempfile::tempdir().unwrap();
        let mut mods = Mods::load(LoadOptions {
            paths: Some(paths(dir.path())),
            linked: with_monthly_report(),
            build: env!("CARGO_PKG_VERSION").into(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        mods.set_enabled("monthly_report", true).unwrap();
        // Native code runs only once the player trusts it (av_mods boot_native: NeedsTrust).
        mods.set_trusted("monthly_report", true).unwrap();
        drop(mods);
        let _ = boot_with(with_monthly_report(), Ok(paths(dir.path())));
        assert!(site::active());
        let date = avenue_mod_api::Date { day_number: 1, day: 1, month: 3, year: 2001 };
        site::month(|| avenue_mod_api::MonthEvent { date });
        let lines =
            site::with_mods(|m| m.log_lines("monthly_report").iter().map(|l| (*l).to_owned()).collect::<Vec<_>>());
        let lines = lines.unwrap();
        assert!(lines.last().is_some_and(|l| l.ends_with("3/2001")), "{lines:?}");
        site::uninstall();
    }

    /// Behaviour: in vanilla mode the mod folders are the run's own empty ones whatever `AVENUE_MODS*` say, no mod loads
    /// (no hook site is live), and no live watch starts.
    /// Why: port-only; `--vanilla` is the original, even with a mods folder that enables mods.
    #[test]
    fn vanilla_ignores_the_mod_environment_and_loads_nothing() {
        let _g = framework::vanilla::force_vanilla(true);
        let root = std::path::Path::new("/vanilla");
        assert_eq!(
            vanilla_paths(root),
            ModPaths { mods_dir: "/vanilla/Mods".into(), settings_dir: "/vanilla/ModSettings".into() }
        );
        let p = super::paths().expect("vanilla always has its own folders");
        assert!(p.mods_dir.starts_with(std::env::temp_dir()) && p.settings_dir.starts_with(std::env::temp_dir()));
        boot();
        let (order, listed) = site::with_mods(|m| (m.load_order(), m.rows().len())).unwrap();
        let active = site::active();
        site::uninstall();
        assert!(order.is_empty() && listed == 0, "{order:?} {listed}");
        assert!(!active);
        let dir = tempfile::tempdir().unwrap();
        let (_, tx) = boot_with(Vec::new(), Ok(vanilla_paths(dir.path()))).expect("folders");
        site::uninstall();
        assert!(!start_live_watcher(vanilla_paths(dir.path()), tx));
        assert!(WATCHER.lock().unwrap().is_none());
    }

    /// Behaviour: a boot on empty mod folders (an automated run's) loads no mod and installs no hook.
    /// Why: port-only; the original has no mods, so a game with nothing enabled must be exactly the original.
    #[test]
    fn empty_folders_load_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let _ = boot_with(Vec::new(), Ok(paths(dir.path())));
        let seen = site::with_mods(|m| (m.load_order(), m.rows().len()));
        let active = site::active();
        site::uninstall();
        let (order, listed) = seen.unwrap();
        assert!(order.is_empty(), "loaded with nothing enabled: {order:?}");
        assert_eq!(listed, 0, "no compiled-in mod is listed");
        assert!(!active, "no mod enabled: no hook site is live");
        assert!(!dir.path().join("Settings").join("choices.toml").exists(), "the boot writes no choice");
    }

    /// Behaviour: a broken choices file is reported, not fatal, and no mod loads.
    /// Why: port-only; a bad file in the user's folder must never stop the game.
    #[test]
    fn a_broken_settings_folder_is_reported_not_fatal() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Settings")).unwrap();
        std::fs::write(dir.path().join("Settings").join("choices.toml"), "this is = not [toml").unwrap();
        let _ = boot_with(Vec::new(), Ok(paths(dir.path())));
        assert!(!site::active());
        assert!(!site::with_mods(|m| m.problems().is_empty()).unwrap());
        site::uninstall();
    }

    /// Behaviour: a boot with folders hands back what a live watch needs, and a deterministic run never starts one.
    /// Why: port-only; a deterministic or automated run must not depend on files changing under it.
    #[test]
    fn a_deterministic_run_starts_no_live_watch() {
        let dir = tempfile::tempdir().unwrap();
        let watch = boot_with(Vec::new(), Ok(paths(dir.path())));
        let (folders, tx) = watch.expect("folders were given");
        assert_eq!(folders, paths(dir.path()));
        let was = framework::clock::deterministic();
        framework::clock::set_deterministic(true);
        assert!(!start_live_watcher(folders, tx));
        framework::clock::set_deterministic(was);
        assert!(WATCHER.lock().unwrap().is_none());
        site::uninstall();
    }

    /// A code mod that adds the system `counter`; when enabled it sends a command to it, and it logs every step.
    struct CounterTest;

    impl avenue_mod_api::Hooks for CounterTest {
        fn register(&self, r: &mut dyn avenue_mod_api::Registrar) {
            r.system(avenue_mod_api::SystemSpec { name: "counter", replaces: None });
            r.subscribe(avenue_mod_api::Hook::Enabled);
            r.subscribe(avenue_mod_api::Hook::SystemStep);
        }

        fn enabled(&self, host: &mut dyn avenue_mod_api::SimHost) {
            let own = av_mods::added_system_id(&av_mods::ModId::new("counter_test").unwrap(), "counter");
            host.command(avenue_mod_api::Command::System { system: own, command: 1, arguments: vec![] });
        }

        fn system_step(&self, host: &mut dyn avenue_mod_api::SimHost, e: &mut avenue_mod_api::SystemStepEvent) {
            host.log(&format!("step {}", e.system.0));
        }
    }

    /// Behaviour: the boot binds the mods' systems against the game's catalogue before they hear `Enabled`: a
    /// command sent from `Enabled` to the mod's own system is refused as unhandled (not as "does not own"), and one
    /// tick steps the added system exactly once. Why: contract section 3 item 6; a mod owns its systems from its
    /// first hook on, and an added system steps.
    #[test]
    fn boot_binds_systems_before_enabled() {
        let dir = tempfile::tempdir().unwrap();
        let text = format!(
            "id = \"counter_test\"\nname = \"counter test\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"native\"\n\
             [native]\nbuild = \"{}\"\n",
            env!("CARGO_PKG_VERSION")
        );
        let manifest: &'static str = Box::leak(text.into_boxed_str());
        let linked = || {
            vec![Linked {
                locales: &[],
                manifest,
                entry: || avenue_mod_api::NativeMod {
                    api: avenue_mod_api::API,
                    create: || -> Box<dyn avenue_mod_api::Hooks> { Box::new(CounterTest) },
                },
            }]
        };
        let mut mods = Mods::load(LoadOptions {
            paths: Some(paths(dir.path())),
            linked: linked(),
            build: env!("CARGO_PKG_VERSION").into(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        mods.set_enabled("counter_test", true).unwrap();
        mods.set_trusted("counter_test", true).unwrap();
        drop(mods);
        let _ = boot_with(linked(), Ok(paths(dir.path())));
        let date = avenue_mod_api::Date { day_number: 1, day: 1, month: 1, year: 2001 };
        site::tick(|| avenue_mod_api::TickEvent { date, speed: 1 }, 10.0);
        let lines =
            site::with_mods(|m| m.log_lines("counter_test").iter().map(|l| (*l).to_owned()).collect::<Vec<_>>());
        site::uninstall();
        let lines = lines.unwrap();
        let own = av_mods::added_system_id(&av_mods::ModId::new("counter_test").unwrap(), "counter");
        assert!(!lines.iter().any(|l| l.contains("does not own")), "bound after Enabled: {lines:?}");
        assert!(lines.iter().any(|l| l.contains(avenue_mod_api::support::NO_SYSTEM)), "{lines:?}");
        let steps = lines.iter().filter(|l| **l == format!("step {}", own.0)).count();
        assert_eq!(steps, 1, "{lines:?}");
    }

    /// How many times the entry of the `native_profile_test` mod ran: each run is the native loader calling its code.
    static PROFILE_ENTRIES: AtomicU64 = AtomicU64::new(0);

    struct Silent;

    impl avenue_mod_api::Hooks for Silent {
        fn register(&self, r: &mut dyn avenue_mod_api::Registrar) {
            r.subscribe(avenue_mod_api::Hook::Month);
        }
    }

    fn profile_test_linked() -> Vec<Linked> {
        let text = format!(
            "id = \"native_profile_test\"\nname = \"native profile test\"\nversion = \"1.0.0\"\napi = \"1.1\"\n\
             kind = \"native\"\n[native]\nbuild = \"{}\"\n",
            env!("CARGO_PKG_VERSION")
        );
        let manifest: &'static str = Box::leak(text.into_boxed_str());
        vec![Linked {
            locales: &[],
            manifest,
            entry: || {
                PROFILE_ENTRIES.fetch_add(1, Ordering::SeqCst);
                avenue_mod_api::NativeMod {
                    api: avenue_mod_api::API,
                    create: || -> Box<dyn avenue_mod_api::Hooks> { Box::new(Silent) },
                }
            },
        }]
    }

    /// Behaviour: a boot under the wasm-only profile never calls an enabled, trusted native mod's entry, loads nothing,
    /// installs no live hook and lists why the mod is off; the same boot under the compatibility profile runs the entry
    /// once and loads the mod. Why: Avenue-only (WASM modding plan, packet 7); a WASM-only install must never run
    /// native code, and the player must see why.
    #[test]
    fn a_wasm_only_boot_refuses_native_code_before_it_runs() {
        let dir = tempfile::tempdir().unwrap();
        let mut choices = av_mods::Choices::default();
        choices.set_enabled(av_mods::ModId::new("native_profile_test").unwrap(), true);
        choices.set_trusted("native_profile_test@1.0.0".to_owned(), true);
        av_mods::ChoiceStore::in_folder(&paths(dir.path()).settings_dir).save(&choices).unwrap();

        let _ = boot_with_profile(profile_test_linked(), Ok(paths(dir.path())), ModsProfile::WasmOnly);
        let seen = site::with_mods(|m| (m.load_order(), m.problems().iter().map(ToString::to_string).collect()));
        let active = site::active();
        site::uninstall();
        let (order, problems): (Vec<av_mods::ModId>, Vec<String>) = seen.unwrap();
        assert_eq!(PROFILE_ENTRIES.load(Ordering::SeqCst), 0, "the native entry never ran");
        assert!(order.is_empty() && !active, "{order:?}");
        assert!(
            problems.iter().any(|p| p.starts_with("native_profile_test:") && p.contains("wasm-only")),
            "{problems:?}"
        );

        let _ = boot_with_profile(profile_test_linked(), Ok(paths(dir.path())), ModsProfile::Compatibility);
        let order = site::with_mods(|m| m.load_order()).unwrap();
        site::uninstall();
        assert_eq!(PROFILE_ENTRIES.load(Ordering::SeqCst), 1, "the compatibility profile runs it once");
        assert_eq!(order, [av_mods::ModId::new("native_profile_test").unwrap()]);
    }

    /// A code mod that answers the cursor site: the game's cursor plus one.
    struct CursorTest;

    impl avenue_mod_api::Hooks for CursorTest {
        fn register(&self, r: &mut dyn avenue_mod_api::Registrar) {
            r.decide(&[avenue_mod_api::DecisionSite::CursorType]);
        }

        fn decide(&self, _site: avenue_mod_api::DecisionSite, _args: [i64; 4], current: i64) -> i64 {
            current + 1
        }
    }

    /// Behaviour: once a mod that answers a decision site boots, the engine's site asks it, through the runtime;
    /// another site keeps the game's answer, and with the hooks released (an isolated run) every site is the game's
    /// again. Why: port-only (docs/MODDING.md, decision sites): the engine reads its sites through
    /// `framework::extension::decide`, which the host points at the running mods.
    #[test]
    fn a_booted_mod_answers_the_engine_decision_sites() {
        use framework::extension::decide::{Site, decide};
        let _turn = decide_turn();
        let dir = tempfile::tempdir().unwrap();
        let text = format!(
            "id = \"cursor_test\"\nname = \"cursor test\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"native\"\n\
             [native]\nbuild = \"{}\"\n",
            env!("CARGO_PKG_VERSION")
        );
        let manifest: &'static str = Box::leak(text.into_boxed_str());
        let linked = || {
            vec![Linked {
                locales: &[],
                manifest,
                entry: || avenue_mod_api::NativeMod {
                    api: avenue_mod_api::API,
                    create: || -> Box<dyn avenue_mod_api::Hooks> { Box::new(CursorTest) },
                },
            }]
        };
        let mut mods = Mods::load(LoadOptions {
            paths: Some(paths(dir.path())),
            linked: linked(),
            build: env!("CARGO_PKG_VERSION").into(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        mods.set_enabled("cursor_test", true).unwrap();
        mods.set_trusted("cursor_test", true).unwrap();
        drop(mods);
        let _ = boot_with(linked(), Ok(paths(dir.path())));
        let answered = decide(Site::CursorType, [-1, 0, 0, 0], 5);
        let other = decide(Site::FerryCanPass, [0; 4], 1);
        site::uninstall();
        let without_session = decide(Site::CursorType, [-1, 0, 0, 0], 5);
        release_engine_hooks();
        let released = decide(Site::CursorType, [-1, 0, 0, 0], 5);
        assert_eq!((answered, other), (6, 1), "the mod answers its site only");
        assert_eq!(without_session, 5, "no session on the thread: the game's answer");
        assert_eq!(released, 5);
        assert!(!framework::extension::decide::has_subscriber(Site::CursorType));
    }
    /// A code mod that logs `CityReady` and `CitySaved` and listens to the far abutment (declining it).
    #[derive(Default)]
    struct LifeTest;

    impl avenue_mod_api::Hooks for LifeTest {
        fn register(&self, r: &mut dyn avenue_mod_api::Registrar) {
            r.subscribe(avenue_mod_api::Hook::CityReady);
            r.subscribe(avenue_mod_api::Hook::CitySaved);
            r.subscribe(avenue_mod_api::Hook::BridgeFarAbutment);
        }

        fn city_ready(&self, host: &mut dyn avenue_mod_api::SimHost) {
            host.log("ready");
        }

        fn city_saved(&self, host: &mut dyn avenue_mod_api::SimHost, e: &mut avenue_mod_api::CitySavedEvent) {
            host.log(&format!("saved {}", e.ok));
        }
    }

    /// Boots the native mod `id` of hooks `H`, on and trusted, in `dir`.
    fn boot_native<H: avenue_mod_api::Hooks + Default + 'static>(dir: &std::path::Path, id: &str) {
        let text = format!(
            "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"native\"\n[native]\n\
             build = \"{}\"\n",
            env!("CARGO_PKG_VERSION")
        );
        let manifest: &'static str = Box::leak(text.into_boxed_str());
        let linked = || {
            vec![Linked {
                locales: &[],
                manifest,
                entry: || avenue_mod_api::NativeMod {
                    api: avenue_mod_api::API,
                    create: || -> Box<dyn avenue_mod_api::Hooks> { Box::new(H::default()) },
                },
            }]
        };
        let mut choices = av_mods::Choices::default();
        choices.set_enabled(av_mods::ModId::new(id).unwrap(), true);
        choices.set_trusted(format!("{id}@1.0.0"), true);
        av_mods::ChoiceStore::in_folder(&paths(dir).settings_dir).save(&choices).unwrap();
        let _ = boot_with(linked(), Ok(paths(dir)));
        assert!(site::with_mods(|m| m.is_running(id)).unwrap(), "{id} runs");
    }

    impl Default for Silent {
        fn default() -> Silent {
            Silent
        }
    }

    /// Behaviour: with a mod that listens, `city_ready` and each `city_saved` reach it once, in order and with the
    /// save's outcome, and the boot registers the far-abutment seam, which the released hooks remove; with a running
    /// mod that listens to none of them, nothing reaches it and no seam is registered. Why: the game calls these
    /// once per opened city and per save attempt; a bridge drag nobody answers must stay the original game's walk.
    #[test]
    fn the_city_hooks_and_the_bridge_seam_follow_the_listening_mods() {
        use av_networks::extension_hooks::bridge_far_abutment_hooked;
        let _turn = decide_turn();
        let dir = tempfile::tempdir().unwrap();
        boot_native::<LifeTest>(&dir.path().join("life"), "life_test");
        assert!(bridge_far_abutment_hooked(), "a listening mod: the seam is registered");
        city_ready();
        city_saved(false);
        city_saved(true);
        let lines = site::with_mods(|m| m.log_lines("life_test").iter().map(|l| (*l).to_owned()).collect::<Vec<_>>());
        release_engine_hooks();
        let released = bridge_far_abutment_hooked();
        site::uninstall();
        assert_eq!(lines.unwrap(), ["ready", "saved false", "saved true"]);
        assert!(!released, "released hooks remove the seam");

        boot_native::<Silent>(&dir.path().join("silent"), "silent_test");
        let hooked = bridge_far_abutment_hooked();
        city_ready();
        city_saved(true);
        let calls = site::with_mods(|m| m.stats("silent_test").unwrap().calls).unwrap();
        release_engine_hooks();
        site::uninstall();
        assert!(!hooked, "nobody answers the far abutment: no seam");
        assert_eq!(calls, 0);
    }

    /// Takes over `traffic.routes@1` from native code: it holds the slot, but its provider cannot run as a metered
    /// wasm instance.
    #[derive(Default)]
    struct RouteClaim;

    impl avenue_mod_api::Hooks for RouteClaim {
        fn register(&self, r: &mut dyn avenue_mod_api::Registrar) {
            r.system(avenue_mod_api::SystemSpec { name: "router", replaces: Some("traffic.routes@1") });
        }
    }

    /// Boots the trusted native mod `id` of type `H` with its grant and provider row for the route slot.
    fn boot_route_claim(dir: &std::path::Path, id: &str) {
        let text = format!(
            "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"native\"\n\
             capabilities = [\"replace-traffic-routes\"]\n[[providers]]\nname = \"router\"\n\
             replaces = \"traffic.routes@1\"\n[native]\nbuild = \"{}\"\n",
            env!("CARGO_PKG_VERSION")
        );
        let manifest: &'static str = Box::leak(text.into_boxed_str());
        let linked = vec![Linked {
            locales: &[],
            manifest,
            entry: || avenue_mod_api::NativeMod {
                api: avenue_mod_api::API,
                create: || -> Box<dyn avenue_mod_api::Hooks> { Box::new(RouteClaim) },
            },
        }];
        let mut choices = av_mods::Choices::default();
        choices.set_enabled(av_mods::ModId::new(id).unwrap(), true);
        choices.set_trusted(format!("{id}@1.0.0"), true);
        av_mods::ChoiceStore::in_folder(&paths(dir).settings_dir).save(&choices).unwrap();
        let _ = boot_with(linked, Ok(paths(dir)));
        assert!(site::with_mods(|m| m.is_running(id)).unwrap(), "{id} runs");
    }

    /// Behaviour: a vanilla city open offers the simulator no route port; a city opened while a mod holds
    /// `traffic.routes@1` is offered a port for that game system, and one whose provider cannot run is a paused port,
    /// never none; after the owner is disabled the next city open is still offered the paused port, and the session's
    /// factories are not made again. Why: the seam is bound only for a claimed slot, and a claimed slot whose
    /// provider cannot run pauses instead of silently running the game's own search (integrator decision for 3A/5A).
    #[test]
    fn city_open_offers_a_port_only_for_a_claimed_route_slot_and_never_falls_back() {
        let _turn = decide_turn();
        let dir = tempfile::tempdir().unwrap();
        boot_native::<Silent>(&dir.path().join("silent"), "silent_test");
        av_mods::provider::offer_route_port(Some(ModsRoutePort::paused(1)));
        city_ready();
        let vanilla = av_mods::provider::take_route_port();
        release_engine_hooks();
        site::uninstall();
        assert!(vanilla.is_none(), "a vanilla city open withdraws any offer and makes nothing");
        assert!(ROUTE_PROVIDERS.with(|cell| cell.borrow().is_none()), "no cache in a vanilla session");

        boot_route_claim(&dir.path().join("claim"), "router_test");
        let system = site::with_mods(|m| m.route_provider_owner("traffic.routes", 1).map(|owner| owner.system));
        city_ready();
        let offered = av_mods::provider::take_route_port();
        site::with_mods(|m| m.disable_live("router_test").unwrap());
        frame_sync();
        city_ready();
        let reopened = av_mods::provider::take_route_port();
        release_engine_hooks();
        site::uninstall();
        let offered = offered.expect("the claimed slot is offered a port");
        assert_eq!(Some(offered.system()), system.flatten(), "the port drives the claimed game system");
        assert!(offered.is_paused(), "a native holder's provider cannot run: paused, not vanilla");
        let reopened = reopened.expect("the owner went away: the slot stays paused");
        assert!(reopened.is_paused());
        assert_eq!(ROUTE_PROVIDERS.with(|cell| cell.borrow().as_ref().map(ProviderCache::factories_made)), Some(0));
    }

    /// One drawn frame's mod sync, as `mod_world::frame_services` runs it.
    fn frame_sync() {
        site::with_mods(|mods| sync_decisions_of(mods));
    }
}
