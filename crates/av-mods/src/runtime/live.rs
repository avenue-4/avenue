//! Live changes to the running set: unloading a mod cleanly, enabling, disabling and reloading one
//! without a restart, and the control queue other threads (the launcher's file watch, the Mods
//! screen) use to ask for them.
//!
//! This exists only in Avenue, since the original game has no mods. The rules:
//! - Unloading follows one order ([`Mods::unload`]): the `Disabling` notice, its jobs, its Parts,
//!   its systems, its share of the budget, then the instance; the saved state (attachments and
//!   generator) is kept aside for the city.
//! - A reload is all or nothing: the new code is compiled, started, checked against its manifest,
//!   the budget and the systems before the running instance is touched. Any failure leaves the old
//!   instance running and is recorded.
//! - Content mods change files the game mounted at start, so they still need a restart.
//! - In a live game the code of an enabled or reloaded wasm mod is compiled on the thread that asks for the change
//!   and kept in the compile cache, so the game thread only loads it ([`ModControlTx`]).

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, OnceLock};

use avenue_mod_api::{CellXZ, Date, Hook, Money, ObjRef, ZoneType};

use super::attachments::{Parked, record_key};
use super::call_sim;
use super::limits::Timing;
use super::mods::{BootContext, LoadedMod, Mods, boot, check_declarations, load_values};
use super::registration::DeclaredParts;
use super::slots::ModKey;
use super::state::ModStats;
use super::systems::{System, assign_systems};
use super::visuals::load_shaders;
use crate::choices::{ChoiceStore, Choices};
use crate::discovery::{Available, Source};
use crate::error::ModError;
use crate::id::ModId;
use crate::manifest::{Manifest, ModKind};
use crate::order::{LoadPlan, dependency_closure, resolve};
use crate::package::Package;
use crate::screen::ModStatus;
use crate::wasm::{AotCache, Engine, Precompiler};
use crate::world::{Order, WorldView};

/// How a change of a mod's enabled choice takes effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToggleMode {
    /// Applied while the game runs (wasm and native mods).
    Live,
    /// Applied at the next start (content mods: the game mounts their files once).
    Restart,
}

impl ModKind {
    /// Whether this kind of mod can be enabled, disabled and reloaded while the game runs.
    #[must_use]
    pub const fn toggle_mode(self) -> ToggleMode {
        match self {
            ModKind::Wasm | ModKind::Native => ToggleMode::Live,
            ModKind::Content => ToggleMode::Restart,
        }
    }
}

/// A request to change the running set, applied by [`Mods::drain_control`] on the thread that owns `Mods`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModControl {
    Enable(String),
    Disable(String),
    /// Load the mod's package again (new code) and swap it in, keeping its saved state.
    Reload(String),
    /// The mod's settings file changed on disk (the launcher wrote it): read it again and tell the mod.
    SettingsChanged(String),
}

impl ModControl {
    /// The id of the mod the request is about.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            ModControl::Enable(id)
            | ModControl::Disable(id)
            | ModControl::Reload(id)
            | ModControl::SettingsChanged(id) => id,
        }
    }
}

/// The sending side of the control queue. Cheap to clone; any thread may hold one.
///
/// In a live game, sending `Enable` or `Reload` of a wasm mod first compiles its code into the compile cache on the
/// sending thread, so the game thread applying the request only loads the compiled code. Such a `send` therefore
/// takes as long as the compile (a few hundred milliseconds for a large mod); the request is queued after it, so the
/// requests still apply in the order they were sent. A mod's dependencies are not compiled ahead.
#[derive(Clone)]
pub struct ModControlTx {
    tx: Sender<ModControl>,
    /// `None` in a deterministic run, or when the compile cache is off.
    ahead: Option<Arc<CompileAhead>>,
}

impl ModControlTx {
    /// Queues a request; `false` when the `Mods` it was made for is gone.
    pub fn send(&self, control: ModControl) -> bool {
        if let (Some(ahead), ModControl::Enable(id) | ModControl::Reload(id)) = (&self.ahead, &control) {
            ahead.compile(id);
        }
        self.tx.send(control).is_ok()
    }
}

impl fmt::Debug for ModControlTx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModControlTx").field("compiles_ahead", &self.ahead.is_some()).finish_non_exhaustive()
    }
}

/// Compiles the code of a wasm mod into the compile cache before its enable or reload is queued.
struct CompileAhead {
    /// The package of each wasm mod the host knows, by id.
    packages: HashMap<String, PathBuf>,
    /// The compile cache's folder.
    cache_dir: PathBuf,
    /// Made by the first compile; `None` when the cache or the engine could not be made.
    precompiler: OnceLock<Option<Precompiler>>,
}

impl CompileAhead {
    /// Compiles the code of mod `id` into the cache. A package that cannot be read or compiled is left to the game
    /// thread, which reports why.
    fn compile(&self, id: &str) {
        let Some(path) = self.packages.get(id) else {
            return;
        };
        let precompiler = self.precompiler.get_or_init(|| {
            let cache = AotCache::open(self.cache_dir.clone()).ok()?;
            Precompiler::new(cache).ok()
        });
        if let Some(precompiler) = precompiler
            && let Ok(package) = Package::open(path)
            && let Ok(code) = package.read_code()
        {
            let _ = precompiler.precompile(&code);
        }
    }
}

/// A control queue with no `Mods` behind it, for the tests of the senders (the file watch).
#[cfg(test)]
pub(crate) fn channel_for_tests() -> (ModControlTx, std::sync::mpsc::Receiver<ModControl>) {
    let (tx, rx) = std::sync::mpsc::channel();
    (ModControlTx { tx, ahead: None }, rx)
}

/// The world a live change sees when the caller has none (no city open): every read is empty, and the commands the
/// lifecycle notices queue are dropped with a line in the mod's log.
struct Detached;

impl WorldView for Detached {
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
        (0, 0)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn saved_id(&self, _object: ObjRef) -> Option<u64> {
        None
    }
}

/// What an unload leaves of a mod: its saved state, log and counters.
pub(crate) struct Unloaded {
    pub state: Option<Parked>,
    pub log: VecDeque<String>,
    pub stats: ModStats,
}

/// A mod built and checked, not yet in the running set.
struct Prepared {
    loaded: LoadedMod,
    declared: DeclaredParts,
    manifest: Manifest,
    /// The systems it binds, with a placeholder owner; `None` before the game gave its systems.
    systems: Option<(Vec<System>, Vec<String>)>,
}

fn live_error(id: &str, message: impl Into<String>) -> ModError {
    match ModId::new(id) {
        Ok(id) => ModError::Live { id, message: message.into() },
        Err(_) => ModError::UnknownMod(id.to_owned()),
    }
}

impl Mods {
    /// A sender for the control queue of this host; in a live game it compiles ahead (see [`ModControlTx`]).
    #[must_use]
    pub fn control(&self) -> ModControlTx {
        ModControlTx { tx: self.control_tx.clone(), ahead: self.compile_ahead().map(Arc::new) }
    }

    /// What a sender needs to compile ahead: the packages of the wasm mods and the compile cache's folder. `None` in a
    /// deterministic run, without a user folder, or with the cache switched off.
    fn compile_ahead(&self) -> Option<CompileAhead> {
        if self.session.timing != Timing::Play {
            return None;
        }
        let cache_dir = AotCache::dir_for(self.paths.as_ref()?)?;
        let packages = self
            .catalog
            .mods
            .iter()
            .filter_map(|available| match &available.source {
                Source::Archive(path) if available.manifest.kind == ModKind::Wasm => {
                    Some((available.manifest.id.as_str().to_owned(), path.clone()))
                }
                _ => None,
            })
            .collect();
        Some(CompileAhead { packages, cache_dir, precompiler: OnceLock::new() })
    }

    /// Makes a live game's wasm engine read the compile cache, where the senders of the control queue put the code
    /// they compiled ahead. A deterministic run never reads it.
    fn use_compile_cache(&mut self) {
        if self.session.timing != Timing::Play || self.engine.as_ref().is_some_and(Engine::has_aot) {
            return;
        }
        let Some(cache) = self.paths.as_ref().and_then(AotCache::for_paths) else {
            return;
        };
        match &mut self.engine {
            Some(engine) => engine.use_aot(cache),
            // An engine that cannot be made is made again, and reported, by the boot.
            None => self.engine = Engine::with_aot(Timing::Play, Some(cache)).ok(),
        }
    }

    /// Applies every queued [`ModControl`] in order with no world (no city open); returns how many were applied.
    pub fn drain_control(&mut self) -> usize {
        let mut applied = 0;
        while let Ok(control) = self.control_rx.try_recv() {
            applied += 1;
            let mut dropped = Vec::new();
            let id = control.id().to_owned();
            self.apply_control(&Detached, control, &mut dropped);
            self.report_dropped(&id, dropped.len());
        }
        applied
    }

    /// Applies every queued [`ModControl`] in order; the commands the lifecycle notices queue go to `out`, then the
    /// ones the runtime owes the game (a camera given back by a mod switched off meanwhile). A request that fails is
    /// recorded in `problems` and the running set stays as it was.
    pub fn drain_control_in(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) -> usize {
        let mut applied = 0;
        while let Ok(control) = self.control_rx.try_recv() {
            applied += 1;
            self.apply_control(world, control, out);
        }
        self.session.flush_pending(out);
        applied
    }

    /// One request. Each method records its own failure, so the queue goes on with the next request.
    fn apply_control(&mut self, world: &dyn WorldView, control: ModControl, out: &mut Vec<Order>) {
        let _ = match control {
            ModControl::Enable(id) => self.enable_live_in(world, &id, out).map(drop),
            ModControl::Disable(id) => self.disable_live_in(world, &id, out),
            ModControl::Reload(id) => self.reload_live_in(world, &id, out).map(drop),
            ModControl::SettingsChanged(id) => {
                self.reload_settings_in(world, &id, out);
                Ok(())
            }
        };
    }

    /// Whether the running set changed live since the last call (and clears the mark).
    pub(crate) fn take_live_changed(&mut self) -> bool {
        std::mem::take(&mut self.live_changed)
    }

    /// The slots ever used for loads (live and free): flat across unload/reload loops.
    #[must_use]
    pub fn slot_count(&self) -> usize {
        self.loaded.slot_count()
    }

    /// The background jobs still queued, across mods.
    #[must_use]
    pub fn queued_jobs(&self) -> usize {
        self.session.jobs.len()
    }

    /// Records a problem once (a request repeated by a file watch does not grow the list).
    fn record(&mut self, error: ModError) {
        let text = error.to_string();
        if !self.problems.iter().any(|known| known.to_string() == text) {
            self.problems.push(error);
        }
    }

    /// Says where the commands a lifecycle notice queued with no city went: the mod's log, or `problems` when the mod
    /// is gone (a disable).
    fn report_dropped(&mut self, id: &str, dropped: usize) {
        if dropped == 0 {
            return;
        }
        let line = format!("{dropped} commands of a lifecycle notice were dropped: no city is open");
        match self.find(id).map(|(key, _)| key).and_then(|key| self.loaded.get_mut(key)) {
            Some(loaded) => loaded.push_log(line),
            None => self.record(live_error(id, line)),
        }
    }

    /// Unloads one load of a mod, in this order: (1) the `Disabling` notice, best effort and
    /// bounded by the call limits; (2) its queued jobs; (3) its Parts; (4) its systems; (5) its
    /// share of the budget; (6) the instance (the wasm store and instance, or the native object) is
    /// dropped, its attachments and generator kept aside; (7) the subscriptions are rebuilt and
    /// `site` is told to recompute its `ACTIVE` flag. `None` for a dead key.
    ///
    /// Fallback of the free camera, which exists only in Avenue: when the mod going away turned the
    /// free camera on, the game's camera is turned back on (`WorldCommand::SetCameraMode(Classic)`
    /// at the end of `out`), and its shader parameters go back to zero. Its in-game UI, cheat
    /// codes, pending toasts and cursor capture are removed (`Mods::ui_state`), and so are its
    /// ground shapes (`Mods::ground_shapes`). The render hints it still holds leave `Mods::render_hints`, and for
    /// the kinds the renderer applies (sharpening, anisotropy) the renderer's own value goes to `out` (before the
    /// camera's order) as a `SetRenderHint` of the mod, so the view does not keep a look nobody asks for.
    /// A running ruleset that pinned a slot to the mod pauses ([`Mods::pause_ruleset_without_provider`]).
    pub(crate) fn unload(&mut self, key: ModKey, world: &dyn WorldView, out: &mut Vec<Order>) -> Option<Unloaded> {
        let unloaded = self.unload_inner(key, world, out, true);
        self.recheck_ruleset_live(world, out);
        unloaded
    }

    /// After a live change of who owns the game's systems: a running ruleset whose pinned provider lost its slot
    /// pauses, with a diagnostic in `problems`; a ruleset paused that way whose pinned slots are owned by the mods it
    /// names again is enabled live again (its parked state comes back with it).
    fn recheck_ruleset_live(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        for diagnostic in self.pause_ruleset_without_provider() {
            self.record(diagnostic);
        }
        for package in self.paused_rulesets_ready() {
            let _ = self.enable_live_in(world, package.as_str(), out);
        }
    }

    /// [`Mods::unload`]; `release` false keeps the mod's camera and shader parameters (a reload, whose new load takes
    /// them over under the same id). The ground shapes are released either way.
    fn unload_inner(
        &mut self,
        key: ModKey,
        world: &dyn WorldView,
        out: &mut Vec<Order>,
        release: bool,
    ) -> Option<Unloaded> {
        let loaded = self.loaded.get_mut(key)?;
        if loaded.registration.subscribed.contains(Hook::Disabling) {
            call_sim(
                &mut self.session,
                key,
                loaded,
                world,
                Some(Hook::Disabling),
                &[],
                out,
                |hooks, host| hooks.disabling(host),
                |_| (),
            );
        }
        self.session.jobs.drop_owner(key);
        self.parts.drop_owner(key);
        self.systems.retain(|system| system.owner != key);
        self.session.budget.release(key);
        let gone = self.loaded.remove(key)?;
        self.order.retain(|kept| *kept != key);
        self.order_revision += 1;
        let was_loaded = matches!(gone.status, ModStatus::Loaded(_));
        // The ground shapes go even on a reload: the new code numbers its own and paints them again.
        self.session.ground.release(&gone.id);
        self.session.domain.release(&gone.id);
        self.session.rules.release(&gone.id);
        // The render hints it still holds go, and the renderer gets its own values back for the kinds it applies;
        // a reload keeps them (same id), as it keeps the camera.
        if release {
            for hint in self.session.render_hints.release(&gone.id) {
                out.push(Order::new(
                    gone.id.as_str(),
                    avenue_mod_api::Command::Camera(avenue_mod_api::CameraCommand::SetRenderHint(hint)),
                ));
            }
        }
        if release && self.session.visuals.release(&gone.id) {
            out.push(Order::new(
                gone.id.as_str(),
                avenue_mod_api::Command::Camera(avenue_mod_api::CameraCommand::SetMode(
                    avenue_mod_api::CameraMode::Classic,
                )),
            ));
        }
        // This exists only in Avenue: the mod's declarative UI, cheat codes, toasts and cursor capture go
        // with it; a reload
        // keeps them (same id), as it keeps the camera.
        if release {
            self.session.ui.release(&gone.id);
        }
        let LoadedMod { store, generator, log, stats, instance, .. } = gone;
        drop(instance);
        self.refresh_subscribed();
        self.live_changed = true;
        Some(Unloaded { state: was_loaded.then_some(Parked { store, generator }), log, stats })
    }

    /// Enables a mod live with no world (no city open). See [`Mods::enable_live_in`].
    pub fn enable_live(&mut self, id: &str) -> Result<ModKey, ModError> {
        let mut dropped = Vec::new();
        let result = self.enable_live_in(&Detached, id, &mut dropped);
        self.report_dropped(id, dropped.len());
        result
    }

    /// Enables a wasm or native mod live: it is built, checked and admitted as at the start, put at its place in the
    /// load order, given the saved state it had in this city, sent `Enabled`, and the choice is saved. A mod already
    /// running is left alone. A load that was refused, failed or switched off is replaced. The mods that depend on it
    /// and went off for want of it (their choice stayed on) come back after it, in load order.
    pub fn enable_live_in(
        &mut self,
        world: &dyn WorldView,
        id: &str,
        out: &mut Vec<Order>,
    ) -> Result<ModKey, ModError> {
        let result = self.try_enable(world, id, out);
        if let Err(error) = &result {
            self.record(live_error(id, format!("could not be enabled: {error}")));
        }
        result
    }

    fn try_enable(&mut self, world: &dyn WorldView, id: &str, out: &mut Vec<Order>) -> Result<ModKey, ModError> {
        let manifest = self.catalog.get(id).ok_or_else(|| ModError::UnknownMod(id.to_owned()))?.manifest.clone();
        if manifest.kind.toggle_mode() == ToggleMode::Restart {
            return Err(live_error(id, "a content mod is enabled at the next start"));
        }
        let previous = self.find(id).map(|(key, loaded)| (key, loaded.is_active()));
        if let Some((key, true)) = previous {
            return Ok(key);
        }
        // The load order with this mod and the dependencies it brings on: refused when it would be skipped or would push
        // a running mod out.
        let needed = dependency_closure(self.catalog.mods.iter().map(|available| &available.manifest), id);
        let mut wanted = self.applied.clone();
        for dependency in &needed {
            wanted.set_enabled(dependency.clone(), true);
        }
        wanted.set_enabled(manifest.id.clone(), true);
        let plan = resolve(self.catalog.mods.iter().map(|available| &available.manifest), &wanted);
        self.check_plan(id, &manifest.id, &plan, "enabling")?;
        // The dependencies that are not running come on first, in load order.
        for dependency in plan.order.iter().filter(|planned| needed.contains(planned)) {
            if !self.is_running(dependency.as_str()) {
                self.try_enable(world, dependency.as_str(), out).map_err(|error| {
                    live_error(id, format!("its dependency {dependency} could not be enabled: {error}"))
                })?;
            }
        }
        // A dependency that came on brings back its dependents whose choice is on, this mod among them when it was.
        let previous = self.find(id).map(|(key, loaded)| (key, loaded.is_active()));
        if let Some((key, true)) = previous {
            return Ok(key);
        }
        let replacing = previous.map(|(key, _)| key);
        let prepared = self.prepare(id, replacing)?;
        // A wasm mod's manifest was read again from its package: its dependencies and pins are planned as they are now.
        let plan = self.plan_with(&prepared.manifest, &wanted);
        self.check_plan(id, &manifest.id, &plan, "enabling")?;
        self.plan = plan;
        let key = self.commit(world, prepared, replacing, out);
        self.apply_choice(&manifest, true);
        self.bring_back_dependents(world, &manifest.id, out);
        self.recheck_ruleset_live(world, out);
        Ok(key)
    }

    /// The load order of `wanted` with `fresh` in place of the catalog's manifest of the same mod.
    fn plan_with(&self, fresh: &Manifest, wanted: &Choices) -> LoadPlan {
        let manifests = self
            .catalog
            .mods
            .iter()
            .map(|available| if available.manifest.id == fresh.id { fresh } else { &available.manifest });
        resolve(manifests, wanted)
    }

    /// Refuses a live change of `mod_id` when `plan` leaves the mod out or pushes a running mod out of the load order.
    fn check_plan(&self, id: &str, mod_id: &ModId, plan: &LoadPlan, doing: &str) -> Result<(), ModError> {
        if let Some(reason) = plan.skipped.get(mod_id) {
            return Err(live_error(id, format!("the load order leaves it out: {reason}")));
        }
        if let Some(pushed) = self.load_order().into_iter().find(|running| !plan.order.contains(running)) {
            return Err(live_error(id, format!("{doing} it would leave {pushed} out of the load order")));
        }
        Ok(())
    }

    /// After `id` came on live, the mods the plan now loads that depend on it, directly or through others, and have no
    /// load come on too, in load order, through the same path as any live enable: their choice stayed on while `id`
    /// was off. A content mod among them cannot come on live; [`Mods::needs_restart_for`] reports it. A dependent that
    /// fails to come on is recorded in `problems` and the others go on.
    fn bring_back_dependents(&mut self, world: &dyn WorldView, id: &ModId, out: &mut Vec<Order>) {
        let mut needing = vec![id.clone()];
        let mut back = Vec::new();
        for planned in &self.plan.order {
            let Some(available) = self.catalog.get(planned.as_str()) else { continue };
            if available.manifest.dependencies.iter().any(|dependency| needing.contains(&dependency.id)) {
                needing.push(planned.clone());
                if available.manifest.kind.toggle_mode() == ToggleMode::Live && self.find(planned.as_str()).is_none() {
                    back.push(planned.clone());
                }
            }
        }
        for dependent in back {
            let _ = self.enable_live_in(world, dependent.as_str(), out);
        }
    }

    /// Disables a mod live with no world (no city open). See [`Mods::disable_live_in`].
    pub fn disable_live(&mut self, id: &str) -> Result<(), ModError> {
        let mut dropped = Vec::new();
        let result = self.disable_live_in(&Detached, id, &mut dropped);
        self.report_dropped(id, dropped.len());
        result
    }

    /// Disables a wasm or native mod live ([`Mods::unload`]); its saved state stays with the city and comes back when
    /// it is enabled again. The running mods that depend on it go off with it, last-loaded first; their choice stays
    /// on, so the load order shows them skipped for want of it. Refused while a running content mod depends on it (a
    /// content mod goes off only at the next start). A mod that is not loaded is left alone.
    pub fn disable_live_in(&mut self, world: &dyn WorldView, id: &str, out: &mut Vec<Order>) -> Result<(), ModError> {
        let result = self.try_disable(world, id, out);
        if let Err(error) = &result {
            self.record(live_error(id, format!("could not be disabled: {error}")));
        }
        result
    }

    fn try_disable(&mut self, world: &dyn WorldView, id: &str, out: &mut Vec<Order>) -> Result<(), ModError> {
        let manifest = self.catalog.get(id).ok_or_else(|| ModError::UnknownMod(id.to_owned()))?.manifest.clone();
        if manifest.kind.toggle_mode() == ToggleMode::Restart {
            return Err(live_error(id, "a content mod is disabled at the next start"));
        }
        let dependents = self.running_dependents(&manifest.id);
        let content = dependents.iter().find(|dependent| {
            self.catalog
                .get(dependent.as_str())
                .is_some_and(|other| other.manifest.kind.toggle_mode() == ToggleMode::Restart)
        });
        if let Some(content) = content {
            return Err(live_error(id, format!("{content} depends on it and goes off only at the next start")));
        }
        // A ruleset that pins a slot to this mod needs it, so it goes off with the dependents; it is told why.
        let paused = self.rulesets_pinning(&manifest.id);
        for dependent in dependents.iter().rev() {
            self.park(world, dependent, out);
        }
        self.park(world, &manifest.id, out);
        self.apply_choice(&manifest, false);
        self.plan = resolve(self.catalog.mods.iter().map(|available| &available.manifest), &self.applied);
        self.apply_pins(world, out);
        for (package, ruleset, refused) in paused {
            let message = format!("its ruleset {ruleset} is paused until {} is back: {refused}", manifest.id);
            self.record(ModError::Live { id: package, message });
        }
        Ok(())
    }

    /// The running mods that depend on `id`, directly or through others, in load order (a dependency loads before
    /// its dependents, so one pass finds them all).
    fn running_dependents(&self, id: &ModId) -> Vec<ModId> {
        let mut going = vec![id.clone()];
        let mut dependents = Vec::new();
        for running in self.load_order() {
            let needs = self.catalog.get(running.as_str()).is_some_and(|other| {
                other.manifest.dependencies.iter().any(|dependency| going.contains(&dependency.id))
            });
            if needs {
                going.push(running.clone());
                dependents.push(running);
            }
        }
        dependents
    }

    /// Unloads the load of `id`, if any, and keeps its state of the city for when it comes back.
    fn park(&mut self, world: &dyn WorldView, id: &ModId, out: &mut Vec<Order>) {
        if let Some((key, _)) = self.find(id.as_str())
            && let Some(unloaded) = self.unload(key, world, out)
            && let Some(state) = unloaded.state
        {
            self.parked.insert(id.clone(), state);
        }
    }

    /// Hands each load the pins of the plan and tells the running mods whose pinned settings changed, through
    /// `settings_changed`.
    fn apply_pins(&mut self, world: &dyn WorldView, out: &mut Vec<Order>) {
        for key in self.sync_pins() {
            if self.loaded.get(key).is_some_and(LoadedMod::is_active) {
                self.notify_settings_changed(world, key, out);
            }
        }
    }

    /// Reloads a mod live with no world (no city open). See [`Mods::reload_live_in`].
    pub fn reload_live(&mut self, id: &str) -> Result<ModKey, ModError> {
        let mut dropped = Vec::new();
        let result = self.reload_live_in(&Detached, id, &mut dropped);
        self.report_dropped(id, dropped.len());
        result
    }

    /// Reloads a loaded wasm or native mod: a wasm mod's package is read again from disk. All or nothing: the new code
    /// is built and checked first, and the new manifest's dependencies and pins are planned (a pin the dependency does
    /// not allow, or one that pushes a running mod out, refuses the reload); if anything fails, the running instance
    /// stays untouched and serving its hooks,
    /// and the failure goes to `problems` and the mod's log. On success the old load gets `Disabling` and is unloaded,
    /// the new one takes its place in the load order with its saved state, log and counters, and gets `Enabled`.
    pub fn reload_live_in(
        &mut self,
        world: &dyn WorldView,
        id: &str,
        out: &mut Vec<Order>,
    ) -> Result<ModKey, ModError> {
        let result = self.try_reload(world, id, out);
        if let Err(error) = &result {
            let line = format!("the reload failed, the running instance is kept: {error}");
            if let Some(loaded) = self.find(id).map(|(key, _)| key).and_then(|key| self.loaded.get_mut(key)) {
                loaded.push_log(line.clone());
            }
            self.record(live_error(id, line));
        }
        result
    }

    fn try_reload(&mut self, world: &dyn WorldView, id: &str, out: &mut Vec<Order>) -> Result<ModKey, ModError> {
        let kind = self.catalog.get(id).ok_or_else(|| ModError::UnknownMod(id.to_owned()))?.manifest.kind;
        if kind.toggle_mode() == ToggleMode::Restart {
            return self.reload_content_shaders(id);
        }
        let (old, _) = self.find(id).ok_or_else(|| live_error(id, "it is not loaded; enable it instead"))?;
        let prepared = self.prepare(id, Some(old))?;
        // The new manifest's dependencies and pins are planned before the running load is touched.
        let mut wanted = self.applied.clone();
        wanted.set_enabled(prepared.manifest.id.clone(), true);
        let plan = self.plan_with(&prepared.manifest, &wanted);
        let mod_id = prepared.manifest.id.clone();
        self.check_plan(id, &mod_id, &plan, "reloading")?;
        self.plan = plan;
        let key = self.commit(world, prepared, Some(old), out);
        self.recheck_ruleset_live(world, out);
        Ok(key)
    }

    /// A content mod's files were mounted at start, so a reload cannot change them; its `[[shader]]` files are not
    /// mounted, though, and are read again (from the package on disk, or the unpacked folder) so a shader edit shows
    /// at once. A content mod without shaders is still reloaded at the next start.
    fn reload_content_shaders(&mut self, id: &str) -> Result<ModKey, ModError> {
        let (key, _) = self.find(id).ok_or_else(|| live_error(id, "it is not loaded; enable it instead"))?;
        let available = self.catalog.get(id).ok_or_else(|| ModError::UnknownMod(id.to_owned()))?.clone();
        // The manifest and package are read again: the shader list itself may have changed.
        let package = match &available.source {
            Source::Archive(path) => Some(Package::open(path)?),
            Source::Linked(_) => None,
        };
        let manifest = package.as_ref().map_or_else(|| available.manifest.clone(), |p| p.manifest().clone());
        if manifest.id != available.manifest.id || manifest.kind != available.manifest.kind {
            return Err(live_error(id, "the package on disk is now another mod or kind"));
        }
        if manifest.shaders.is_empty() && available.manifest.shaders.is_empty() {
            return Err(live_error(id, "a content mod is reloaded at the next start"));
        }
        let paths = self.paths.clone();
        let loaded = self.loaded.get_mut(key).ok_or_else(|| live_error(id, "it is not loaded"))?;
        if package.is_some() {
            loaded.package = package;
        }
        load_shaders(loaded, &manifest, paths.as_ref());
        if let Some(entry) = self.catalog.mods.iter_mut().find(|a| a.manifest.id == manifest.id) {
            entry.manifest = manifest;
        }
        self.refresh_shaders();
        Ok(key)
    }

    /// Reads the mod's settings file again (the launcher wrote it) and hands the values to the mod. A change the
    /// player made in game and that is not saved yet wins: the file is older than it, and reading it would put the
    /// old values back (the next save then wrote them over the new ones).
    pub(crate) fn reload_settings_in(&mut self, world: &dyn WorldView, id: &str, out: &mut Vec<Order>) {
        let Some((key, _)) = self.find(id).filter(|(_, loaded)| loaded.is_active()) else {
            // A mod that is not running reads its file when it is enabled.
            return;
        };
        if self.loaded.get(key).is_some_and(|loaded| loaded.settings_dirty) {
            return;
        }
        let mut problems = Vec::new();
        if let Some(loaded) = self.loaded.get_mut(key) {
            load_values(loaded, self.paths.as_ref(), &mut problems);
        }
        for problem in problems {
            self.record(problem);
        }
        self.notify_settings_changed(world, key, out);
    }

    /// Builds and checks a mod without touching the running set. `replacing` is the load it would replace (its share
    /// and systems count as free).
    fn prepare(&mut self, id: &str, replacing: Option<ModKey>) -> Result<Prepared, ModError> {
        let available = self.catalog.get(id).ok_or_else(|| ModError::UnknownMod(id.to_owned()))?.clone();
        // A wasm mod is read again from its package, so a reload picks up the new code and manifest.
        let manifest = match &available.source {
            Source::Archive(path) if available.manifest.kind == ModKind::Wasm => {
                let fresh = Package::open(path)?.manifest().clone();
                if fresh.id != available.manifest.id || fresh.kind != ModKind::Wasm {
                    return Err(live_error(id, "the package on disk is now another mod or kind"));
                }
                fresh
            }
            _ => available.manifest.clone(),
        };
        if manifest.kind == ModKind::Wasm {
            self.use_compile_cache();
        }
        let key = record_key(id);
        let collision = self.loaded.iter().find(|(other, loaded)| {
            Some(*other) != replacing
                && loaded.id.as_str() != id
                && matches!(loaded.status, ModStatus::Loaded(_))
                && record_key(loaded.id.as_str()) == key
        });
        if let Some((_, with)) = collision {
            return Err(live_error(id, format!("its save-record key {key:#010x} is already taken by {}", with.id)));
        }
        let mut problems = Vec::new();
        let booted = {
            let mut context = BootContext {
                linked: &self.linked,
                archives: &self.catalog.linked_archives,
                build: &self.build,
                choices: &self.choices,
                timing: self.session.timing,
                paths: self.paths.as_ref(),
                engine: &mut self.engine,
                problems: &mut problems,
            };
            boot(&mut context, &Available { manifest: manifest.clone(), source: available.source.clone() })
        };
        let booted = match booted {
            Ok(booted) => booted,
            Err(status) => {
                let message = match &status {
                    ModStatus::Failed(text) => text.clone(),
                    ModStatus::Refused(refused) => refused.to_string(),
                    other => format!("{other:?}"),
                };
                return Err(live_error(id, message));
            }
        };
        let mut loaded =
            LoadedMod::new(manifest.id.clone(), booted.instance, booted.registration, booted.status, booted.package);
        loaded.capabilities = manifest.effective_capabilities().into_iter().collect();
        let mut warnings = Vec::new();
        check_declarations(&mut loaded, &manifest, &mut problems, &mut warnings);
        self.session
            .budget
            .check(replacing, loaded.registration.share)
            .map_err(|refused| live_error(id, refused.to_string()))?;
        let systems = self
            .bind_live(&loaded, &manifest, replacing)
            .transpose()
            .map_err(|refused| live_error(id, refused.to_string()))?;
        load_values(&mut loaded, self.paths.as_ref(), &mut problems);
        load_shaders(&mut loaded, &manifest, self.paths.as_ref());
        for problem in problems {
            self.record(problem);
        }
        for warning in warnings {
            if !self.warnings.contains(&warning) {
                self.warnings.push(warning);
            }
        }
        Ok(Prepared { loaded, declared: booted.parts, manifest, systems })
    }

    /// Puts a prepared mod in the running set, replacing `replacing` (unloaded first, its state carried over).
    fn commit(
        &mut self,
        world: &dyn WorldView,
        prepared: Prepared,
        replacing: Option<ModKey>,
        out: &mut Vec<Order>,
    ) -> ModKey {
        let Prepared { mut loaded, declared, manifest, systems } = prepared;
        let position = replacing.and_then(|old| self.order.iter().position(|key| *key == old));
        let carried = replacing.and_then(|old| self.unload_inner(old, world, out, false));
        let state = match carried {
            Some(Unloaded { state, log, stats }) => {
                loaded.log = log;
                loaded.stats = stats;
                // A load that was refused or failed had no state of the city; the parked or saved one is used then.
                state.or_else(|| self.restore_state(manifest.id.as_str()))
            }
            None => self.restore_state(manifest.id.as_str()),
        };
        if let Some(Parked { store, generator }) = state {
            loaded.store = store;
            loaded.generator = generator;
        }
        let share = loaded.registration.share;
        loaded.share = Some(share.unwrap_or(super::limits::DEFAULT_SHARE));
        let enabled = loaded.registration.subscribed.contains(Hook::Enabled);
        let key = self.loaded.insert(loaded);
        // Checked in `prepare` against the same entries, so it is admitted.
        if let Err(refused) = self.session.budget.admit(key, share)
            && let Some(loaded) = self.loaded.get_mut(key)
        {
            loaded.status = ModStatus::Refused(refused);
        }
        match position {
            Some(at) => self.order.insert(at.min(self.order.len()), key),
            None => self.order.push(key),
        }
        self.sort_order();
        self.order_revision += 1;
        if let Some((mut bound, _claims)) = systems {
            for system in &mut bound {
                system.owner = key;
            }
            if let Some(loaded) = self.loaded.get_mut(key) {
                assign_systems(loaded, &bound);
            }
            self.systems.extend(bound);
        }
        self.parts.add(key, declared);
        let order = self.order.clone();
        self.parts.sort_by_rank(|owner| order.iter().position(|key| *key == owner).unwrap_or(usize::MAX));
        if let Some(available) = self.catalog.mods.iter_mut().find(|available| available.manifest.id == manifest.id) {
            available.manifest = manifest;
        }
        self.refresh_subscribed();
        self.live_changed = true;
        // The new load reads its pins from its first hook on; a running mod whose pins it changed is told after.
        let repinned = self.sync_pins();
        if enabled && let Some(loaded) = self.loaded.get_mut(key) {
            call_sim(
                &mut self.session,
                key,
                loaded,
                world,
                Some(Hook::Enabled),
                &[],
                out,
                |hooks, host| hooks.enabled(host),
                |_| (),
            );
            self.refresh_if_dirty();
        }
        // A mod with object handlers learns the objects already standing, as after a city opened.
        self.objects_restored_live(world, key, out);
        for other in repinned.into_iter().filter(|other| *other != key) {
            if self.loaded.get(other).is_some_and(LoadedMod::is_active) {
                self.notify_settings_changed(world, other, out);
            }
        }
        key
    }

    /// Sorts the load order by the plan (a stable sort: loads the plan does not name keep their place at the end).
    fn sort_order(&mut self) {
        let rank = |id: &ModId| self.plan.order.iter().position(|planned| planned == id).unwrap_or(usize::MAX);
        let mut ranked: Vec<(usize, ModKey)> = self
            .order
            .iter()
            .map(|key| (self.loaded.get(*key).map_or(usize::MAX, |loaded| rank(&loaded.id)), *key))
            .collect();
        ranked.sort_by_key(|(rank, _)| *rank);
        self.order = ranked.into_iter().map(|(_, key)| key).collect();
    }

    /// Records a live enable or disable in the applied choices and the saved ones, and writes the choices file
    /// (a failed write is recorded; the live change stands).
    fn apply_choice(&mut self, manifest: &Manifest, on: bool) {
        self.applied.set_enabled(manifest.id.clone(), on);
        let trusted = self.choices.is_trusted(&manifest.trust_key());
        self.applied.set_trusted(manifest.trust_key(), trusted);
        if self.choices.is_enabled(manifest.id.as_str()) == on {
            return;
        }
        self.choices.set_enabled(manifest.id.clone(), on);
        if let Some(paths) = &self.paths
            && let Err(error) = ChoiceStore::in_folder(&paths.settings_dir).save(&self.choices)
        {
            self.record(error);
        }
    }
}
