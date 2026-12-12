//! `Mods`: everything the host holds for one run, and the load sequence that builds it.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use avenue_mod_api::{Holder, Hook, Hooks, SettingDef};

use super::Session;
use super::attachments::{HolderTag, Parked, SavedRecord, Store, compat_stamp_key, holder_key, record_key};
use super::budget::Budget;
use super::commands::Quota;
use super::domain::DomainState;
use super::generator::Generator;
use super::ground::GroundStore;
use super::jobs::Jobs;
use super::limits::{CutWindow, LOG_LINES, Spawn, Timing, run_inline};
use super::live::ModControl;
use super::panic_message;
use super::parts::Parts;
use super::registration::{Collector, DeclaredParts, Registration};
use super::render::RenderHints;
use super::scratch::Scratch;
use super::site_index::SiteIndex;
use super::slots::{ModKey, SlotVec};
use super::state::{DispatchCounters, HookSet, ModStats, Refused, RunState};
use super::systems::{OwnedBase, System};
use super::ui::UiState;
use super::visuals::{ActiveShader, ActiveShaders, Visuals, load_shaders};
use crate::choices::{ChoiceStore, Choices};
use crate::discovery::{Available, Catalog, Linked, Source, discover};
use crate::error::{ModError, ModWarning, WasmError};
use crate::id::ModId;
use crate::manifest::{Capability, DeterministicMode, Manifest, ModKind, NetworkPolicy, SERVED};
use crate::order::{LoadPlan, Pins, SkipReason, resolve};
use crate::package::Package;
use crate::paths::ModPaths;
use crate::screen::ModStatus;
use crate::settings::{Schema, SettingsSource, Values, field_of, unified_settings};
use crate::wasm::{AotCache, Engine, Module, WasmInstance};
use crate::world::WorldView;

// The hooks the game has no call site for, derived from the API's support table. `CameraInput` is raised by the
// app's frame (`site::frame`), `Key`, `MouseInput` and the key bindings' `UiAction` by the app's input (avenue
// `mod_world::input`), and the other `UiAction`s by the windows the app draws from the mods' UI (avenue
// `mod_world::ui`); `CheatCode` is raised by the cheat box and `CitySaveBegin` / `CitySaveEnd` around a save.
pub use super::support::{UNWIRED_HOOKS, is_wired};

/// The capability a subscription to a v0.2 `hook` needs.
fn v2_hook_capability(hook: Hook) -> Option<Capability> {
    match hook {
        Hook::LotDeveloped
        | Hook::LotAbandoned
        | Hook::LotDemolished
        | Hook::BuildingPlaced
        | Hook::ZoneChanged
        | Hook::NetworkChanged
        | Hook::DisasterStarted
        | Hook::BudgetClosed
        | Hook::OrdinanceChanged
        | Hook::QueryOpened
        | Hook::ObjectChanged
        | Hook::GridPagesChanged => Some(Capability::SimRead),
        Hook::GrowthCandidate | Hook::OrdinanceMonthly | Hook::OrdinanceAvailable => Some(Capability::SimWrite),
        Hook::QueryLines | Hook::BuildMenuItems | Hook::TransportMapPalette => Some(Capability::Ui),
        Hook::ExemplarLoaded | Hook::ResourceOverride => Some(Capability::Resources),
        Hook::PlacementConflict => Some(Capability::WorldWrite),
        Hook::NetworkTilePair => Some(Capability::Networks),
        _ => None,
    }
}

/// The hooks a mod needs the `traffic` capability for.
const TRAFFIC_HOOKS: [Hook; 11] = [
    Hook::VehicleDespawn,
    Hook::CommuteTrip,
    Hook::TrafficNetwork,
    Hook::VehicleSpawn,
    Hook::VehicleKeepAlive,
    Hook::EdgeDensity,
    Hook::EdgeTable,
    Hook::TripGoalCost,
    Hook::VehiclePath,
    Hook::TrafficFrame,
    Hook::TrafficDraw,
];

/// The mod that already holds the save-record `key`: one loaded earlier, or the host itself when the key is the one
/// its compatibility stamp is saved under (no mod may overwrite or forge the stamp).
fn taken_record_key(loaded: &BTreeMap<u32, ModId>, key: u32) -> Option<ModId> {
    if key == compat_stamp_key() {
        return Some(ModId::host_stamp());
    }
    loaded.get(&key).cloned()
}

/// Why a mod of the load order did not load, as one phrase: what a mod that needs it is told.
fn why_not_loaded(status: &ModStatus) -> String {
    match status {
        ModStatus::Refused(refused) => format!("refused: {refused}"),
        ModStatus::Failed(message) => format!("failed to start: {message}"),
        ModStatus::Skipped(reason) => format!("skipped: {reason}"),
        ModStatus::Off => "it is off".to_owned(),
        ModStatus::Loaded(_) => "it loaded".to_owned(),
    }
}

/// The capability a subscription to `hook` needs, `None` for the hooks open to every mod.
fn hook_capability(hook: Hook) -> Option<Capability> {
    match hook {
        Hook::Key | Hook::MouseInput => Some(Capability::Input),
        Hook::CameraInput => Some(Capability::Camera),
        _ if TRAFFIC_HOOKS.contains(&hook) => Some(Capability::Traffic),
        Hook::RouteCommitted => Some(Capability::Traffic),
        Hook::RouteCostTransform => Some(Capability::TransformTrafficCosts),
        _ => v2_hook_capability(hook),
    }
}

/// The files that make a folder of a package a HUD theme (a `templates/` folder does too).
const THEME_FILES: [&str; 5] = ["theme.toml", "tokens.css", "tokens.scss", "theme.css", "theme.scss"];

/// What the game gives `Mods::load`.
pub struct LoadOptions {
    /// The mods and settings folders; `None` when the user folder could not be found.
    pub paths: Option<ModPaths>,
    /// The native mods linked into the game, in list order.
    pub linked: Vec<Linked>,
    /// The tag a native mod's build must carry.
    pub build: String,
    pub timing: Timing,
    /// Hands a job to a worker.
    pub spawn: Spawn,
}

impl fmt::Debug for LoadOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoadOptions")
            .field("paths", &self.paths)
            .field("linked", &self.linked.len())
            .field("build", &self.build)
            .field("timing", &self.timing)
            .finish_non_exhaustive()
    }
}

/// What runs a mod's hooks.
pub(crate) enum Instance {
    Native(Arc<dyn Hooks>),
    Wasm {
        module: Module,
        instance: Box<WasmInstance>,
    },
    /// A content mod has no code.
    Content,
}

/// One load of one mod, held under its [`ModKey`]; `Mods::order` has the load order.
pub(crate) struct LoadedMod {
    pub id: ModId,
    pub instance: Instance,
    pub registration: Registration,
    pub status: ModStatus,
    pub share: Option<f32>,
    /// Time charged since the previous `tick`, in microseconds.
    pub charge_us: u64,
    /// Steps in a row with no overrun and no cut; a throttled mod steps down when it is long enough.
    pub clean_steps: u32,
    /// The cuts still inside the window.
    pub cuts: CutWindow,
    /// The `capabilities` the manifest lists. A load holds nothing until they are set from the manifest.
    pub capabilities: BTreeSet<Capability>,
    /// The screens the mod's frame, input and UI hooks run in; the city view until the manifest says more.
    pub scopes: Vec<avenue_mod_api::Scope>,
    pub stats: ModStats,
    pub generator: Generator,
    pub schema: Schema,
    /// The settings as declared, with their translations: `Hooks::settings_schema` when it passed the checks,
    /// otherwise `[settings.*]` of `mod.toml`. `schema` is built from them.
    pub setting_defs: Vec<SettingDef>,
    pub values: Values,
    pub store: Store,
    pub log: VecDeque<String>,
    /// The systems the mod owns, in declaration order; set by `bind_systems`.
    pub owned_systems: Vec<avenue_mod_api::SystemId>,
    /// The systems the mod adds, the ones `SystemStep` runs; a replacement it owns is never stepped.
    pub stepped_systems: Vec<avenue_mod_api::SystemId>,
    /// Receipts of the mod's refused commands, delivered as `CommandReceipt` after the step (only kept while the mod
    /// subscribes to that hook, at most `MAX_PENDING_RECEIPTS`).
    pub(crate) receipts: Vec<avenue_mod_api::CommandReceiptEvent>,
    /// The mod's package, for a wasm or content mod and a native one that ships content.
    pub package: Option<Package>,
    /// The `[[shader]]` files of the mod, read at load (empty without the `shaders` capability).
    pub shaders: Vec<ActiveShader>,
    /// A `UiCommand::SetSetting` changed `values` since they were last written to the mod's settings file.
    pub settings_dirty: bool,
    /// What the mod used of the v0.2 per-frame command quotas and of its export budget.
    pub quota: Quota,
    /// The settings of this mod that loaded mods pin through `[dependencies.<id>] settings`: read as the pin, never
    /// written to the settings file (`values` keeps the player's choice).
    pub pins: Pins,
    /// `values` with the pins over them, while there is a pin: built when either changes
    /// ([`LoadedMod::refresh_shown`]), so a call does not overlay them again.
    pub(crate) shown: Option<Values>,
    /// The mod takes its batchable notices gathered and delivered once per flush (`runtime::batch`), except the
    /// hooks it asked to get one by one (`Registration::immediate`). Only a wasm guest whose `mod_abi` carries
    /// `ABI_FLAG_BATCHED_NOTICES` may; a native mod and a v1 guest get every notice at once.
    pub(crate) batching: bool,
    /// Listed for the next budget settlement ([`super::budget::Budget::list`]).
    pub(crate) settle_due: bool,
    /// Where the load stood in `Mods::order` when the order was last ranked: a hint, checked against the order before
    /// it is used ([`Mods::sort_in_load_order`]).
    pub(crate) rank: usize,
}

impl LoadedMod {
    pub(crate) fn new(
        id: ModId,
        instance: Instance,
        registration: Registration,
        status: ModStatus,
        package: Option<Package>,
    ) -> Self {
        let schema = Schema::default();
        // Every boot (a load, a live enable or reload) builds its load here, so the guest's ABI flag is read once.
        let batching = matches!(&instance, Instance::Wasm { instance: guest, .. } if guest.batches_notices());
        LoadedMod {
            generator: Generator::seeded(record_key(id.as_str())),
            values: Values::defaults(&schema),
            id,
            instance,
            registration,
            status,
            share: None,
            charge_us: 0,
            clean_steps: 0,
            cuts: CutWindow::default(),
            capabilities: BTreeSet::new(),
            scopes: vec![avenue_mod_api::Scope::City],
            stats: ModStats::default(),
            schema,
            setting_defs: Vec::new(),
            store: Store::default(),
            log: VecDeque::new(),
            owned_systems: Vec::new(),
            stepped_systems: Vec::new(),
            receipts: Vec::new(),
            package,
            shaders: Vec::new(),
            settings_dirty: false,
            quota: Quota::default(),
            pins: Pins::new(),
            shown: None,
            batching,
            settle_due: false,
            rank: usize::MAX,
        }
    }

    /// Whether the budget settlement would change anything: a charge to compare and clear, a last step to clear, or
    /// a throttle whose clean steps count. Any other load comes out of a settlement as it went in.
    pub(crate) fn needs_settling(&self) -> bool {
        self.charge_us != 0
            || self.stats.last_step_us != 0
            || matches!(self.status, ModStatus::Loaded(RunState::Throttled(_)))
    }

    /// The settings as the mod reads them: the player's values with the pins over them.
    pub fn effective_values(&self) -> Cow<'_, Values> {
        Cow::Borrowed(self.shown_values())
    }

    /// [`LoadedMod::effective_values`], borrowed.
    pub(crate) fn shown_values(&self) -> &Values {
        self.shown.as_ref().unwrap_or(&self.values)
    }

    /// Rebuilds the values the mod reads; called after every change of `values` or `pins`.
    pub(crate) fn refresh_shown(&mut self) {
        self.shown =
            (!self.pins.is_empty()).then(|| self.values.overlaid(self.pins.iter().map(|(key, pin)| (key, &pin.value))));
    }

    /// Adds a line to the mod's log, dropping the oldest past `LOG_LINES`.
    pub fn push_log(&mut self, line: String) {
        if self.log.len() >= LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(line);
    }

    /// Whether the manifest lets the mod use `capability`: only what it lists.
    pub fn allows(&self, capability: Capability) -> bool {
        self.capabilities.contains(&capability)
    }

    pub fn is_disabled(&self) -> bool {
        matches!(self.status, ModStatus::Loaded(RunState::Disabled(_)))
    }

    /// Whether the mod's hooks are still called.
    pub(crate) fn is_active(&self) -> bool {
        matches!(self.status, ModStatus::Loaded(RunState::Running | RunState::Throttled(_)))
    }

    /// Whether `hook`'s events reach the mod gathered rather than one call each.
    pub(crate) fn gathers(&self, hook: Hook) -> bool {
        self.batching
            && super::batch::delivery(hook) != super::batch::Delivery::Immediate
            && !self.registration.immediate.contains(hook)
    }

    /// Where a record of this mod on `holder` is stored, or why the command that named it is dropped.
    pub fn attachment_slot(
        &self,
        world: Option<&dyn WorldView>,
        holder: Holder,
        name: &str,
    ) -> Result<(HolderTag, u64), String> {
        if !self.registration.attachments.iter().any(|(_, declared)| declared == name) {
            return Err(format!("the attachment {name} was not declared; the command was dropped"));
        }
        let world =
            world.ok_or_else(|| format!("the attachment {name} was set with no world; the command was dropped"))?;
        holder_key(world, holder)
            .ok_or_else(|| format!("the holder of the attachment {name} has no saved id; the command was dropped"))
    }
}

/// The mod host of one run. It is a field of the game state; nothing in the crate is global.
pub struct Mods {
    pub(crate) catalog: Catalog,
    pub(crate) plan: LoadPlan,
    pub(crate) paths: Option<ModPaths>,
    /// The saved choices (what the Mods screen and the launcher last wrote).
    pub(crate) choices: Choices,
    /// The choices the running set reflects: the ones of the start, then updated by every live enable and disable.
    /// `needs_restart` compares the saved choices with these.
    pub(crate) applied: Choices,
    /// Every load of a mod this run, refused and failed ones included, under a stable key.
    pub(crate) loaded: SlotVec<LoadedMod>,
    /// The keys of `loaded`, in load order: what the subscriber lists ([`SiteIndex`]) are built from.
    pub(crate) order: Vec<ModKey>,
    /// Moves on every change of `order` (a load pushed at boot, a live enable, disable, unload or reload), so what is
    /// derived from the order is checked against a number instead of the whole order.
    pub(crate) order_revision: u64,
    /// The key of each id's load (the first in load order), so `find` does not walk the order. Rebuilt with the
    /// subscriptions; a key it gives is checked against `loaded`, so a load removed since is never returned.
    pub(crate) index: HashMap<ModId, ModKey>,
    pub(crate) subscribed: HookSet,
    /// The decision sites any running mod answers; rebuilt with the subscriptions.
    pub(crate) decisions: avenue_mod_api::DecisionSet,
    /// The subscribers of each hook and decision site, in load order: what the dispatch loops walk. Rebuilt with the
    /// subscriptions and on a scope change.
    pub(crate) site_index: SiteIndex,
    pub(crate) parts: Parts,
    pub(crate) systems: Vec<System>,
    /// The game's systems, once `bind_systems` gave them; a mod enabled live binds against these.
    pub(crate) base_systems: Option<Vec<OwnedBase>>,
    pub(crate) session: Session,
    /// Records of mods that are absent from this run, kept unchanged for the next save.
    pub(crate) kept: Vec<SavedRecord>,
    /// The save-breaking mods the open city's save names, kept so a re-save still names them after the mod is off.
    pub(crate) compat_stamp: Vec<super::attachments::CompatEntry>,
    /// The ruleset the open city's save names, kept so a re-save still names it after the ruleset is off.
    pub(crate) saved_ruleset: Option<super::attachments::SavedRuleset>,
    /// Save-breaking mods whose saves the original game only fails to open for cities larger than its own: the
    /// stamp names them only when the saved city is past [`super::attachments::ORIGINAL_MAX_CITY_CELLS`] cells on
    /// an axis. The game declares them (`stamp_when_city_exceeds_original_size`).
    pub(crate) size_bound_stamps: BTreeSet<String>,
    /// The saved state of mods unloaded live in the open city, by id, given back when they come back.
    pub(crate) parked: BTreeMap<ModId, Parked>,
    pub(crate) problems: Vec<ModError>,
    pub(crate) warnings: Vec<ModWarning>,
    /// What a live enable or reload boots from.
    pub(crate) linked: Vec<Linked>,
    pub(crate) build: String,
    /// The control queue: any thread sends through a `ModControlTx`, `drain_control` applies on this one.
    pub(crate) control_tx: Sender<ModControl>,
    pub(crate) control_rx: Receiver<ModControl>,
    /// The running set changed live since `site` last looked (it recomputes its `ACTIVE` flag).
    pub(crate) live_changed: bool,
    /// The shaders of the running mods, rebuilt with the subscriptions.
    pub(crate) shaders: ActiveShaders,
    /// Owns the epoch ticker of the wasm engine; dropping it stops the ticker. Declared last so the instances
    /// above are gone first.
    pub(crate) engine: Option<Engine>,
}

impl fmt::Debug for Mods {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ids: Vec<&str> =
            self.order.iter().filter_map(|key| self.loaded.get(*key)).map(|loaded| loaded.id.as_str()).collect();
        f.debug_struct("Mods").field("loaded", &ids).field("problems", &self.problems.len()).finish_non_exhaustive()
    }
}

/// A mod that was built, before its declarations are checked.
pub(crate) struct Booted {
    pub instance: Instance,
    pub registration: Registration,
    pub parts: DeclaredParts,
    pub status: ModStatus,
    pub package: Option<Package>,
}

/// What `boot` reads and fills while it builds the mods.
pub(crate) struct BootContext<'a> {
    pub linked: &'a [Linked],
    pub archives: &'a BTreeMap<ModId, PathBuf>,
    pub build: &'a str,
    pub choices: &'a Choices,
    pub timing: Timing,
    /// The user folders; in play, the wasm engine keeps its compile cache beside the settings.
    pub paths: Option<&'a ModPaths>,
    pub engine: &'a mut Option<Engine>,
    pub problems: &'a mut Vec<ModError>,
}

impl Mods {
    /// No folder, no mod: the host of a game with mods off. It starts no thread and makes no engine.
    #[must_use]
    pub fn none() -> Mods {
        Mods::empty(None, Timing::Deterministic, run_inline())
    }

    fn empty(paths: Option<ModPaths>, timing: Timing, spawn: Spawn) -> Mods {
        let (control_tx, control_rx) = channel();
        let export_root = paths.as_ref().map(ModPaths::export_root);
        Mods {
            catalog: Catalog::default(),
            plan: LoadPlan::default(),
            paths,
            choices: Choices::default(),
            applied: Choices::default(),
            loaded: SlotVec::default(),
            order: Vec::new(),
            order_revision: 0,
            index: HashMap::new(),
            subscribed: HookSet::default(),
            decisions: avenue_mod_api::DecisionSet::default(),
            site_index: SiteIndex::default(),
            parts: Parts::default(),
            systems: Vec::new(),
            base_systems: None,
            session: Session {
                scratch: Scratch::default(),
                jobs: Jobs::new(spawn),
                step: 0,
                budget_ms: f32::INFINITY,
                budget: Budget::default(),
                timing,
                scope: avenue_mod_api::Scope::City,
                dirty: false,
                revision: 0,
                render_hints: RenderHints::default(),
                visuals: Visuals::default(),
                ui: UiState::default(),
                ground: GroundStore::default(),
                domain: DomainState::new(export_root),
                rules: crate::rules::RuleStore::default(),
                pending: Vec::new(),
                wire: Vec::new(),
                mailbox: super::batch::Mailbox::default(),
                batch: Vec::new(),
                counters: DispatchCounters::default(),
                interfaces: super::interfaces::Interfaces::default(),
                grid_pages: super::grid_pages::GridPages::default(),
            },
            kept: Vec::new(),
            compat_stamp: Vec::new(),
            saved_ruleset: None,
            size_bound_stamps: BTreeSet::new(),
            parked: BTreeMap::new(),
            problems: Vec::new(),
            warnings: Vec::new(),
            linked: Vec::new(),
            build: String::new(),
            control_tx,
            control_rx,
            live_changed: false,
            shaders: ActiveShaders::default(),
            engine: None,
        }
    }

    /// Puts a load at the end of the load order.
    pub(crate) fn push_loaded(&mut self, loaded: LoadedMod) -> ModKey {
        let id = loaded.id.clone();
        let key = self.loaded.insert(loaded);
        self.order.push(key);
        self.order_revision += 1;
        if let Some(loaded) = self.loaded.get_mut(key) {
            loaded.rank = self.order.len() - 1;
            if loaded.needs_settling() {
                self.session.budget.list(key, loaded);
            }
        }
        // An earlier load of the id that still lives keeps the entry: `find` gives the first in load order.
        if self.index.get(&id).is_none_or(|old| self.loaded.get(*old).is_none()) {
            self.index.insert(id, key);
        }
        key
    }

    /// The current load of the mod `id`, refused and failed ones included. The index answers; a load put in or
    /// taken out since it was rebuilt is found by walking the load order.
    pub(crate) fn find(&self, id: &str) -> Option<(ModKey, &LoadedMod)> {
        let indexed = self.index.get(id).and_then(|key| {
            self.loaded.get(*key).filter(|loaded| loaded.id.as_str() == id).map(|loaded| (*key, loaded))
        });
        indexed.or_else(|| {
            self.order
                .iter()
                .find_map(|key| self.loaded.get(*key).filter(|loaded| loaded.id.as_str() == id).map(|l| (*key, l)))
        })
    }

    /// Rebuilds the id index from the load order, the first load of each id winning.
    fn reindex(&mut self) {
        self.index.clear();
        for key in &self.order {
            if let Some(loaded) = self.loaded.get(*key) {
                self.index.entry(loaded.id.clone()).or_insert(*key);
            }
        }
    }

    /// Finds, orders and loads the mods. It never fails: a problem is recorded and its mod stays off.
    #[must_use]
    pub fn load(options: LoadOptions) -> Mods {
        let LoadOptions { paths, linked, build, timing, spawn } = options;
        let mut mods = Mods::empty(paths, timing, spawn);
        let mut problems = Vec::new();
        if mods.paths.is_none() {
            problems.push(ModError::NoUserFolder);
        }
        let mods_dir = mods.paths.as_ref().map(|paths| paths.mods_dir.as_path());
        let mut catalog = discover(mods_dir, &linked);
        problems.append(&mut catalog.problems);
        let choices = match &mods.paths {
            Some(paths) => ChoiceStore::in_folder(&paths.settings_dir).load().unwrap_or_else(|error| {
                problems.push(error);
                Choices::default()
            }),
            None => Choices::default(),
        };
        let mut plan = resolve(catalog.mods.iter().map(|available| &available.manifest), &choices);
        for (id, reason) in &plan.skipped {
            if let SkipReason::BadPin(source) = reason {
                problems.push(ModError::Manifest { origin: id.to_string(), source: source.clone() });
            }
        }
        let mut engine = None;
        let mut warnings = Vec::new();
        // The save-record key of every mod loaded so far: two loaded mods may not share one.
        let mut record_keys: BTreeMap<u32, ModId> = BTreeMap::new();
        // The mods of the order that did not load, with why: a mod needing one of them (not optionally) stays off.
        let mut down: BTreeMap<ModId, String> = BTreeMap::new();
        let mut left_out: Vec<(ModId, ModId)> = Vec::new();
        for id in &plan.order {
            let Some(available) = catalog.get(id.as_str()) else { continue };
            let needed_down = available
                .manifest
                .dependencies
                .iter()
                .filter(|dep| !dep.optional)
                .find_map(|dep| down.get(&dep.id).map(|why| (dep.id.clone(), why.clone())));
            if let Some((dep, why)) = needed_down {
                problems.push(ModError::DependencyDown { id: id.clone(), dep: dep.clone(), why });
                down.insert(id.clone(), format!("it needs {dep}, which did not load"));
                left_out.push((id.clone(), dep));
                continue;
            }
            let key = record_key(id.as_str());
            if let Some(with) = taken_record_key(&record_keys, key) {
                let refused = Refused::RecordKeyCollision { key, with };
                let message = format!("refused: {refused}");
                problems.push(ModError::Declaration { id: id.clone(), message });
                down.insert(id.clone(), format!("refused: {refused}"));
                let status = ModStatus::Refused(refused);
                mods.push_loaded(LoadedMod::new(id.clone(), Instance::Content, Registration::default(), status, None));
                continue;
            }
            let mut context = BootContext {
                linked: &linked,
                archives: &catalog.linked_archives,
                build: &build,
                choices: &choices,
                timing,
                paths: mods.paths.as_ref(),
                engine: &mut engine,
                problems: &mut problems,
            };
            let mut declared = DeclaredParts::default();
            let mut loaded = match boot(&mut context, available) {
                Ok(booted) => {
                    declared = booted.parts;
                    LoadedMod::new(id.clone(), booted.instance, booted.registration, booted.status, booted.package)
                }
                Err(status) => LoadedMod::new(id.clone(), Instance::Content, Registration::default(), status, None),
            };
            if !matches!(loaded.status, ModStatus::Loaded(_)) {
                down.insert(id.clone(), why_not_loaded(&loaded.status));
                mods.push_loaded(loaded);
                continue;
            }
            loaded.capabilities = available.manifest.effective_capabilities().into_iter().collect();
            loaded.scopes.clone_from(&available.manifest.scopes);
            check_declarations(&mut loaded, &available.manifest, &mut problems, &mut warnings);
            let share = loaded.registration.share;
            let slot = mods.push_loaded(loaded);
            let Some(loaded) = mods.loaded.get_mut(slot) else { continue };
            match mods.session.budget.admit(slot, share) {
                Ok(()) => {
                    loaded.share = Some(share.unwrap_or(super::limits::DEFAULT_SHARE));
                    load_values(loaded, mods.paths.as_ref(), &mut problems);
                    load_shaders(loaded, &available.manifest, mods.paths.as_ref());
                    mods.parts.add(slot, declared);
                    record_keys.insert(key, id.clone());
                }
                Err(refused) => {
                    down.insert(id.clone(), format!("refused: {refused}"));
                    loaded.status = ModStatus::Refused(refused);
                    loaded.registration = Registration::default();
                }
            }
        }
        // A mod left off for a dependency is out of this run's order, skipped with that reason (the Mods screen
        // shows it); it comes back live with the dependency.
        for (id, dep) in left_out {
            plan.drop_mod(&id);
            plan.skipped.insert(id, SkipReason::DependencySkipped { dep });
        }
        mods.catalog = catalog;
        mods.plan = plan;
        mods.applied = choices.clone();
        mods.choices = choices;
        mods.problems = problems;
        mods.warnings = warnings;
        mods.linked = linked;
        mods.build = build;
        mods.engine = engine;
        mods.sync_pins();
        mods.refresh_subscribed();
        mods
    }

    /// Hands each load the pins of the plan that loaded mods hold (a mod that failed or was refused pins nothing).
    /// Returns the loads whose pins changed.
    pub(crate) fn sync_pins(&mut self) -> Vec<ModKey> {
        let holders: BTreeSet<ModId> = self
            .order
            .iter()
            .filter_map(|key| self.loaded.get(*key))
            .filter(|loaded| matches!(loaded.status, ModStatus::Loaded(_)))
            .map(|loaded| loaded.id.clone())
            .collect();
        let mut changed = Vec::new();
        for key in &self.order {
            let Some(loaded) = self.loaded.get_mut(*key) else { continue };
            let mut pins = self.plan.pins.get(&loaded.id).cloned().unwrap_or_default();
            for pin in pins.values_mut() {
                pin.by.retain(|by| holders.contains(by));
            }
            pins.retain(|_, pin| !pin.by.is_empty());
            if loaded.pins != pins {
                loaded.pins = pins;
                loaded.refresh_shown();
                changed.push(*key);
            }
        }
        if !changed.is_empty() {
            self.session.revision += 1;
        }
        changed
    }

    /// The settings of the loaded mod `id` that other loaded mods pin, by key: the value it reads and the mods that
    /// pin it, in load order. What the Mods screen and the launcher show locked; empty when nothing pins it.
    #[must_use]
    pub fn pins_of(&self, id: &str) -> Pins {
        self.find(id).map(|(_, loaded)| loaded.pins.clone()).unwrap_or_default()
    }

    /// The settings of the loaded mod `id` as its hooks read them: the saved values with the pins over them.
    #[must_use]
    pub fn effective_settings(&self, id: &str) -> Option<Values> {
        self.find(id).map(|(_, loaded)| loaded.effective_values().into_owned())
    }

    /// Tells the runtime which screen the game is on. A frame, input or UI hook only reaches the mods that run in it.
    pub fn set_scope(&mut self, scope: avenue_mod_api::Scope) {
        if self.session.scope != scope {
            self.session.scope = scope;
            self.session.revision += 1;
            // The scoped hooks list only the mods that run on this screen.
            self.site_index = SiteIndex::build(&self.order, &self.loaded, scope);
        }
    }

    /// The screen the game is on.
    #[must_use]
    pub fn scope(&self) -> avenue_mod_api::Scope {
        self.session.scope
    }

    /// Whether any running mod listens to the hook: one test of a bit.
    #[inline]
    #[must_use]
    pub fn wants(&self, hook: Hook) -> bool {
        self.subscribed.contains(hook)
    }

    /// The hooks any running mod listens to, wire id `n` at bit `n`: what a call site mirrors to skip a hook nobody
    /// listens to.
    #[must_use]
    pub fn subscribed_bits(&self) -> u128 {
        self.subscribed.bits()
    }

    /// A number that changes whenever what a reader of the mods may have cached changes: a mod enabled, disabled or
    /// reloaded, a setting written (by its page or by the mod), a pin moved, or the scope changed. Frames, ticks and
    /// reads leave it alone, so a reader keeps `(revision, value)` and reads again only when it moved.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.session.revision
    }

    /// What the dispatch loops walked and called since the last [`Mods::reset_dispatch_counters`].
    #[must_use]
    pub fn dispatch_counters(&self) -> DispatchCounters {
        self.session.counters
    }

    /// Starts the dispatch counters again from zero.
    pub fn reset_dispatch_counters(&mut self) {
        self.session.counters = DispatchCounters::default();
    }

    /// The mods that loaded and are not disabled, in load order.
    #[must_use]
    pub fn load_order(&self) -> Vec<ModId> {
        self.order
            .iter()
            .filter_map(|key| self.loaded.get(*key))
            .filter(|loaded| loaded.is_active())
            .map(|loaded| loaded.id.clone())
            .collect()
    }

    /// Whether any mod's hooks are still called (what `site` keeps in its `ACTIVE` flag).
    #[must_use]
    pub fn has_running(&self) -> bool {
        self.loaded.iter().any(|(_, loaded)| loaded.is_active())
    }

    /// The mods and settings folders, when the user folder was found (the Mods screen shows them).
    #[must_use]
    pub fn paths(&self) -> Option<&ModPaths> {
        self.paths.as_ref()
    }

    #[must_use]
    pub fn problems(&self) -> &[ModError] {
        &self.problems
    }

    /// The packages the mods profile left out of this run (under `wasm-only`: the native ones, and the ones that need
    /// one), each with the manifest it was found with and why it is off, in the order the mods were found (linked
    /// mods, then the mods folder's packages by path). A left-out package is the only one with a problem but no place
    /// in the catalog. Empty, and nothing read, when the profile left nothing out; otherwise the mods folder's
    /// manifests are read again, so a caller keeps the answer.
    #[must_use]
    pub fn refused_packages(&self) -> Vec<(Manifest, String)> {
        let left_out = |id: &ModId| self.catalog.get(id.as_str()).is_none();
        let reasons: BTreeMap<&ModId, String> = self
            .problems
            .iter()
            .filter_map(|problem| match problem {
                ModError::Declaration { id, message } if left_out(id) => Some((id, message.clone())),
                ModError::DependencyDown { id, dep, why } if left_out(id) => {
                    Some((id, format!("it needs {dep}, which is off for this run ({why})")))
                }
                _ => None,
            })
            .collect();
        if reasons.is_empty() {
            return Vec::new();
        }
        let mods_dir = self.paths.as_ref().map(|paths| paths.mods_dir.as_path());
        let everything = crate::discovery::discover_with(mods_dir, &self.linked, crate::ModsProfile::Compatibility);
        everything
            .mods
            .into_iter()
            .filter_map(|available| {
                let why = reasons.get(&available.manifest.id)?.clone();
                Some((available.manifest, why))
            })
            .collect()
    }

    /// What the load noticed that does not keep a mod off (a subscription to a hook the game does not call yet).
    #[must_use]
    pub fn warnings(&self) -> &[ModWarning] {
        &self.warnings
    }

    /// The `[network_policy]` of each running mod that declares one, in load order.
    pub fn network_policies(&self) -> impl Iterator<Item = (&ModId, &NetworkPolicy)> {
        self.active_manifests().filter_map(|(id, manifest)| Some((id, manifest.network_policy.as_ref()?)))
    }

    /// The running mods whose manifest says `[resources] patches = true`, in load order.
    pub fn resource_patch_mods(&self) -> impl Iterator<Item = &ModId> {
        self.active_manifests().filter(|(_, manifest)| manifest.resources.patches).map(|(id, _)| id)
    }

    /// The decision sites whose answer may be memoised, site `n` at bit `n`: a site is pure only when every running
    /// mod that answers it lists it in its manifest's `[decide] pure`. A mod without a manifest makes its sites impure.
    #[must_use]
    pub fn pure_decision_mask(&self) -> u64 {
        let (answered, impure) = self.loaded.iter().filter(|(_, loaded)| loaded.is_active()).fold(
            (0u64, 0u64),
            |(answered, impure), (_, loaded)| {
                let decisions = loaded.registration.decisions.bits();
                let pure = self
                    .catalog
                    .get(loaded.id.as_str())
                    .map_or(0, |available| available.manifest.pure_decisions.bits());
                (answered | decisions, impure | (decisions & !pure))
            },
        );
        answered & !impure
    }

    fn active_manifests(&self) -> impl Iterator<Item = (&ModId, &Manifest)> {
        self.order
            .iter()
            .filter_map(|key| self.loaded.get(*key))
            .filter(|loaded| loaded.is_active())
            .filter_map(|loaded| Some((&loaded.id, &self.catalog.get(loaded.id.as_str())?.manifest)))
    }

    /// The render hints the mods set this session, after the capability check and the clamp.
    #[must_use]
    pub fn render_hints(&self) -> &RenderHints {
        &self.session.render_hints
    }

    /// The HUD theme named by the first running mod whose `[ui]` section has a `theme` and that holds the `ui`
    /// capability; `None` when no such mod runs.
    #[must_use]
    pub fn active_ui_theme(&self) -> Option<&str> {
        self.ui_theme_owner().map(|(_, theme)| theme)
    }

    /// The mod behind [`Mods::active_ui_theme`] and the theme it names.
    fn ui_theme_owner(&self) -> Option<(&LoadedMod, &str)> {
        self.order.iter().filter_map(|key| self.loaded.get(*key)).find_map(|loaded| {
            if !loaded.is_active() || !loaded.allows(Capability::Ui) {
                return None;
            }
            let theme = loaded.package.as_ref()?.manifest().ui.as_ref()?.theme.as_deref()?.trim();
            (!theme.is_empty()).then_some((loaded, theme))
        })
    }

    /// The folder holding the files of [`Mods::active_ui_theme`] when the mod that names it ships them, inside
    /// `content_root/<mod id>`, the folder [`Mods::extract_content`] with the same root unpacks into. The first of
    /// `ui/<name>`, `theme/<name>`, `theme` and `ui` that has a theme file ([`THEME_FILES`] or `templates/`) wins.
    /// `None` when no theme is active, the mod ships no files for it (a built-in theme) or they are not unpacked.
    #[must_use]
    pub fn active_ui_theme_dir(&self, content_root: &std::path::Path) -> Option<PathBuf> {
        let (loaded, theme) = self.ui_theme_owner()?;
        let names = loaded.package.as_ref()?.content_names();
        // The name comes from the mod: only a plain folder name may be joined to a path.
        let plain = !theme.contains(['/', '\\', ':']) && theme != "." && theme != "..";
        let named = ["ui", "theme"].iter().filter(|_| plain).map(|top| format!("{top}/{theme}"));
        let folder = content_root.join(loaded.id.as_str());
        named.chain(["theme".to_owned(), "ui".to_owned()]).find_map(|relative| {
            let templates = format!("{relative}/templates/");
            let provides = names.iter().any(|name| {
                name.starts_with(&templates) || THEME_FILES.iter().any(|file| *name == format!("{relative}/{file}"))
            });
            let dir = folder.join(&relative);
            (provides && dir.is_dir()).then_some(dir)
        })
    }

    /// The packages of the loaded mods that have one, in load order.
    #[must_use]
    pub fn content(&self) -> Vec<&Package> {
        self.order
            .iter()
            .filter_map(|key| self.loaded.get(*key))
            .filter(|loaded| matches!(loaded.status, ModStatus::Loaded(_)))
            .filter_map(|loaded| loaded.package.as_ref())
            .collect()
    }

    /// Unpacks the content of every loaded mod that has any into `root/<id>`, in load order, and returns the
    /// folders (the resource manager registers folders, so the last one wins a conflict as a later plugin does)
    /// with what could not be unpacked; a mod whose content fails to unpack is left out.
    pub fn extract_content(&self, root: &std::path::Path) -> (Vec<std::path::PathBuf>, Vec<ModError>) {
        let mut folders = Vec::new();
        let mut problems = Vec::new();
        for package in self.content() {
            if package.content_names().is_empty() {
                continue;
            }
            let folder = root.join(package.manifest().id.as_str());
            match package.extract_to(&folder) {
                Ok(()) => folders.push(folder),
                Err(source) => problems.push(ModError::Package { path: package.path().to_owned(), source }),
            }
        }
        (folders, problems)
    }

    /// Adds a line to the log of the mod `id`; nothing happens when it is not loaded.
    pub fn log_for(&mut self, id: &str, line: String) {
        if let Some(key) = self.key_of(id)
            && let Some(loaded) = self.loaded.get_mut(key)
        {
            loaded.push_log(line);
        }
    }

    /// The log of a mod, oldest line first, at most `LOG_LINES`.
    #[must_use]
    pub fn log_lines(&self, id: &str) -> Vec<&str> {
        self.find(id).map(|(_, loaded)| loaded.log.iter().map(String::as_str).collect()).unwrap_or_default()
    }

    #[must_use]
    pub fn stats(&self, id: &str) -> Option<ModStats> {
        self.find(id).map(|(_, loaded)| loaded.stats)
    }

    /// The key of the current load of the mod `id`; a reload gives it a new one.
    #[must_use]
    pub fn key_of(&self, id: &str) -> Option<ModKey> {
        self.find(id).map(|(key, _)| key)
    }

    /// The compiled provider module of the wasm mod that holds the game system `slot@major`, as a factory the owner
    /// of the persistent instance opens sessions with; `None` when no loaded mod holds the slot (the game's own
    /// algorithm runs). The package's code is compiled with `engine` (the metered provider engine) and instantiated
    /// once to read its declaration.
    ///
    /// # Errors
    /// Inside the `Some`: the holder is not a wasm module, its code cannot be read, it never declared the provider
    /// (`DECLARE_PROVIDER`), or the preflight refuses it (ABI v2, forbidden imports, admission).
    pub fn route_provider(
        &self,
        engine: &Arc<crate::provider::ProviderEngine>,
        slot: &str,
        major: u16,
        limits: crate::provider::ProviderLimits,
    ) -> Option<Result<crate::provider::ProviderFactory, crate::provider::ProviderFault>> {
        use crate::provider::{ProviderFactory, ProviderFault, check_declared};
        let claim = format!("{slot}@{major}");
        let system = self.systems.iter().find(|system| system.replaced && system.claim.as_deref() == Some(&claim))?;
        let loaded = self.loaded.get(system.owner)?;
        let start = |why: String| Some(Err(ProviderFault::Start(why)));
        let (Instance::Wasm { .. }, Some(package)) = (&loaded.instance, &loaded.package) else {
            return start(format!("{} holds {claim} but is not a wasm module", loaded.id));
        };
        if let Err(fault) = check_declared(slot, major, &loaded.registration.providers) {
            return Some(Err(fault));
        }
        let code = match package.read_code() {
            Ok(code) => code,
            Err(error) => return start(error.to_string()),
        };
        let load = (system.owner.slot(), system.owner.generation());
        Some(ProviderFactory::from_wasm(engine, &code, loaded.id.clone(), load, slot, major, system.id.0, limits))
    }

    /// Who holds the game system `slot@major`, without compiling anything: the owner, its load, the system's id and
    /// whether its hooks still run (an owner switched off for a fault keeps its claim). `None` when no loaded mod
    /// holds the slot.
    #[must_use]
    pub fn route_provider_owner(&self, slot: &str, major: u16) -> Option<crate::provider::ProviderOwner> {
        let claim = format!("{slot}@{major}");
        let system = self.systems.iter().find(|system| system.replaced && system.claim.as_deref() == Some(&claim))?;
        let loaded = self.loaded.get(system.owner)?;
        Some(crate::provider::ProviderOwner {
            owner: loaded.id.clone(),
            load: (system.owner.slot(), system.owner.generation()),
            system: system.id.0,
            running: loaded.is_active(),
        })
    }

    /// Whether the mod `id` is loaded and its hooks are still called (a host-side feature of a linked mod asks this).
    #[must_use]
    pub fn is_running(&self, id: &str) -> bool {
        self.find(id).is_some_and(|(_, loaded)| loaded.is_active())
    }

    /// The current value of one setting of the loaded mod `id`, as the mod reads it (a pin wins over the saved value).
    #[must_use]
    pub fn setting_of(&self, id: &str, key: &str) -> Option<avenue_mod_api::SettingValue> {
        self.find(id).and_then(|(_, loaded)| match loaded.pins.get(key) {
            Some(pin) => Some(pin.value.clone()),
            None => loaded.values.get(key).cloned(),
        })
    }

    /// The share of a step the loaded mods hold together.
    #[must_use]
    pub fn admitted_share(&self) -> f32 {
        self.session.budget.admitted()
    }

    /// Rebuilds the union of the hooks of the mods that still run.
    pub(crate) fn refresh_subscribed(&mut self) {
        self.subscribed = self
            .loaded
            .iter()
            .filter(|(_, loaded)| loaded.is_active())
            .fold(HookSet::default(), |all, (_, loaded)| all.union(loaded.registration.subscribed));
        self.decisions = self
            .loaded
            .iter()
            .filter(|(_, loaded)| loaded.is_active())
            .fold(avenue_mod_api::DecisionSet::default(), |all, (_, loaded)| all.union(loaded.registration.decisions));
        self.session.dirty = false;
        // Called whenever the running set changed: a load, an unload, a live enable or reload, a mod switched off.
        self.session.revision += 1;
        self.reindex();
        self.site_index = SiteIndex::build(&self.order, &self.loaded, self.session.scope);
        self.rerank();
        // A load that came in with something to settle (a reload carries its old stats over) is listed for the next
        // settlement; the charges and the settlement list the rest themselves.
        for &key in &self.order {
            if let Some(loaded) = self.loaded.get_mut(key).filter(|loaded| loaded.needs_settling()) {
                self.session.budget.list(key, loaded);
            }
        }
        self.refresh_shaders();
        self.session.rules.invalidate();
        self.publish_rules();
    }

    /// Merges the running mods' rules, in load order, into the snapshot the engine reads, when one changed.
    pub(crate) fn publish_rules(&mut self) {
        let Mods { order, loaded, session, .. } = self;
        let running = order.iter().filter_map(|key| loaded.get(*key)).filter(|loaded| loaded.is_active());
        session.rules.publish(running.map(|loaded| &loaded.id));
    }

    /// Every running mod's rule values merged in load order, the last one winning per kind: what the engine's sites
    /// read. Published at the tick boundary and when the running set changes; empty while no mod set a rule, which
    /// keeps every rule the original.
    #[must_use]
    pub fn merged_rules(&self) -> &avenue_mod_api::RuleSet {
        self.session.rules.merged()
    }

    /// Moves whenever [`Mods::merged_rules`] changes, so a reader caches the snapshot it built from them.
    #[must_use]
    pub fn rules_revision(&self) -> u64 {
        self.session.rules.revision()
    }

    /// Rebuilds the shader list from the mods that still run, in load order (its revision moves only on a change).
    pub(crate) fn refresh_shaders(&mut self) {
        let shaders = self
            .order
            .iter()
            .filter_map(|key| self.loaded.get(*key))
            .filter(|loaded| loaded.is_active())
            .flat_map(|loaded| loaded.shaders.iter().cloned())
            .collect();
        self.shaders.replace(shaders);
    }

    /// The WGSL shaders of the running mods that hold the `shaders` capability, in load order, with a revision the
    /// game compares to install a new set only when it changed.
    #[must_use]
    pub fn active_shaders(&self) -> &ActiveShaders {
        &self.shaders
    }

    /// The 16 shader parameters the mods set (`CameraCommand::SetShaderParam`), zero where none did, and a revision that
    /// goes up on every change.
    #[must_use]
    pub fn shader_params(&self) -> ([[f32; 4]; avenue_mod_api::SHADER_PARAMS as usize], u64) {
        (self.session.visuals.params, self.session.visuals.params_revision)
    }

    /// The sun path a running mod set (`CameraCommand::SetSunPath`), clamped; `None` while the game's own sun is used.
    #[must_use]
    pub fn sun_path(&self) -> Option<avenue_mod_api::SunPath> {
        self.session.visuals.sun_path.as_ref().map(|(path, _)| *path)
    }

    /// The mods' declarative in-game UI (panels, HUD elements, toolbar buttons, key bindings, cheat codes), the
    /// cursor capture and the pending toasts; the game re-reads it when [`UiState::revision`] moved.
    #[must_use]
    pub fn ui_state(&self) -> &UiState {
        &self.session.ui
    }

    /// The toasts the mods queued since the last call (`UiCommand::ShowToast`), oldest first.
    pub fn take_toasts(&mut self) -> Vec<super::ui::Toast> {
        self.session.ui.take_toasts()
    }

    /// Whether a running mod holds the cursor captured (`CameraCommand::SetCursorCapture`).
    #[must_use]
    pub fn cursor_captured(&self) -> bool {
        self.session.ui.cursor_capture().is_some()
    }

    /// The mods whose settings a `UiCommand::SetSetting` changed since they were last written.
    #[must_use]
    pub fn dirty_settings(&self) -> Vec<ModId> {
        self.order
            .iter()
            .filter_map(|key| self.loaded.get(*key))
            .filter(|loaded| loaded.settings_dirty)
            .map(|loaded| loaded.id.clone())
            .collect()
    }

    /// Writes the settings a `UiCommand::SetSetting` changed to each mod's `<id>.toml` (the file stays the source of
    /// truth, docs/MODDING-UI-STANDARD.md "Sync"). Returns the mods written; a mod whose file could not be written
    /// stays dirty and the error goes to `problems`.
    pub fn persist_settings(&mut self) -> Vec<ModId> {
        let Some(paths) = self.paths.clone() else { return Vec::new() };
        let mut written = Vec::new();
        let mut failed = Vec::new();
        for key in self.order.clone() {
            let Some(loaded) = self.loaded.get_mut(key) else { continue };
            if !loaded.settings_dirty {
                continue;
            }
            match loaded.values.save(&paths.settings_file(&loaded.id), &loaded.schema) {
                Ok(()) => {
                    loaded.settings_dirty = false;
                    written.push(loaded.id.clone());
                }
                Err(error) => failed.push(error),
            }
        }
        self.problems.extend(failed);
        written
    }

    /// The mod whose free camera is in force; `None` while the game's camera is on.
    #[must_use]
    pub fn camera_owner(&self) -> Option<&ModId> {
        self.session.visuals.camera_owner.as_ref()
    }

    pub(crate) fn refresh_if_dirty(&mut self) {
        if self.session.dirty {
            self.refresh_subscribed();
        }
    }

    /// Writes each load's place in the load order into its [`LoadedMod::rank`].
    fn rerank(&mut self) {
        for (at, &key) in self.order.iter().enumerate() {
            if let Some(loaded) = self.loaded.get_mut(key) {
                loaded.rank = at;
            }
        }
    }

    /// The place of `key` in the load order, read from its rank hint; `None` when the hint is stale or the key
    /// names no live load.
    fn ranked(&self, key: ModKey) -> Option<usize> {
        self.loaded.get(key).map(|loaded| loaded.rank).filter(|&at| self.order.get(at) == Some(&key))
    }

    /// Ranks the order again when a live load among `keys` has a stale hint (the order changed since it was ranked).
    fn rank_fresh(&mut self, keys: impl Iterator<Item = ModKey>) {
        let mut keys = keys;
        if keys.any(|key| self.loaded.get(key).is_some() && self.ranked(key).is_none()) {
            self.rerank();
        }
    }

    /// Sorts `keys` (each at most once) into load order, dropping those that name no load in the order: what a walk
    /// of the whole order would have met of them, at the cost of the keys alone.
    pub(crate) fn sort_in_load_order(&mut self, keys: &mut Vec<ModKey>) {
        self.rank_fresh(keys.iter().copied());
        keys.retain(|&key| self.ranked(key).is_some());
        keys.sort_unstable_by_key(|&key| self.ranked(key).unwrap_or(usize::MAX));
    }

    /// The first load after the place `after` in load order (from the start with `None`) that has notices waiting,
    /// with its place.
    pub(crate) fn next_with_mail(&mut self, after: Option<usize>) -> Option<(usize, ModKey)> {
        let mailbox = std::mem::take(&mut self.session.mailbox);
        self.rank_fresh(mailbox.keys());
        let next = mailbox
            .keys()
            .filter_map(|key| self.ranked(key).map(|at| (at, key)))
            .filter(|&(at, _)| after.is_none_or(|after| at > after))
            .min_by_key(|&(at, _)| at);
        self.session.mailbox = mailbox;
        next
    }
}

/// Builds one mod by its kind. `Err` carries why it is not loaded.
pub(crate) fn boot(context: &mut BootContext<'_>, available: &Available) -> Result<Booted, ModStatus> {
    if context.timing == Timing::Deterministic && available.manifest.deterministic == DeterministicMode::Skip {
        return Err(ModStatus::Skipped(SkipReason::DeterministicSkip));
    }
    match available.manifest.kind {
        ModKind::Native => boot_native(context, available),
        ModKind::Wasm => boot_wasm(context, available),
        ModKind::Content => boot_content(context, available),
    }
}

fn boot_native(context: &mut BootContext<'_>, available: &Available) -> Result<Booted, ModStatus> {
    let manifest = &available.manifest;
    let Source::Linked(slot) = &available.source else { return Err(ModStatus::Refused(Refused::NotBuilt)) };
    let Some(linked) = context.linked.get(*slot) else { return Err(ModStatus::Refused(Refused::NotBuilt)) };
    if manifest.native_build.as_deref() != Some(context.build) {
        return Err(ModStatus::Refused(Refused::BuildMismatch { wanted: context.build.to_owned() }));
    }
    if !context.choices.is_trusted(&manifest.trust_key()) {
        return Err(ModStatus::Refused(Refused::NeedsTrust));
    }
    let made = catch_unwind(AssertUnwindSafe(|| {
        let native = (linked.entry)();
        if native.api != SERVED {
            return Err(format!("it was built for the API line {}, which this game does not serve", native.api));
        }
        let hooks: Arc<dyn Hooks> = Arc::from((native.create)());
        let mut collector = Collector::default();
        hooks.register(&mut collector);
        collector.registration.declared_settings = hooks.settings_schema();
        Ok((hooks, collector))
    }));
    match made {
        Ok(Ok((hooks, collector))) => {
            // The mod's own package, when the Mods folder has one, supplies its content files.
            let package = match context.archives.get(&manifest.id) {
                Some(path) => match Package::open(path) {
                    Ok(package) => Some(package),
                    Err(error) => {
                        context.problems.push(error);
                        None
                    }
                },
                None => None,
            };
            Ok(Booted {
                instance: Instance::Native(hooks),
                registration: collector.registration,
                parts: collector.parts,
                status: ModStatus::Loaded(RunState::Running),
                package,
            })
        }
        Ok(Err(message)) => Err(ModStatus::Failed(message)),
        Err(payload) => Err(ModStatus::Failed(panic_message(&*payload))),
    }
}

/// Opens the package of an archive mod, kept with the mod for `Mods::content`.
fn open_package(context: &mut BootContext<'_>, available: &Available) -> Result<Package, ModStatus> {
    let Source::Archive(path) = &available.source else {
        return Err(ModStatus::Failed("it has no package to read".to_owned()));
    };
    match Package::open(path) {
        Ok(package) => Ok(package),
        Err(error) => {
            let text = error.to_string();
            context.problems.push(error);
            Err(ModStatus::Failed(text))
        }
    }
}

fn boot_content(context: &mut BootContext<'_>, available: &Available) -> Result<Booted, ModStatus> {
    let package = open_package(context, available)?;
    Ok(Booted {
        instance: Instance::Content,
        registration: Registration::default(),
        parts: DeclaredParts::default(),
        status: ModStatus::Loaded(RunState::Running),
        package: Some(package),
    })
}

fn wasm_failure(context: &mut BootContext<'_>, id: &ModId, source: WasmError) -> ModStatus {
    let text = source.to_string();
    context.problems.push(ModError::Wasm { id: id.clone(), source });
    ModStatus::Failed(text)
}

fn boot_wasm(context: &mut BootContext<'_>, available: &Available) -> Result<Booted, ModStatus> {
    let mod_id = &available.manifest.id;
    let package = open_package(context, available)?;
    let code = match package.read_code() {
        Ok(code) => code,
        Err(source) => {
            let path = package.path().to_path_buf();
            let text = source.to_string();
            context.problems.push(ModError::Package { path, source });
            return Err(ModStatus::Failed(text));
        }
    };
    if context.engine.is_none() {
        // Play reads and fills the compile cache; a deterministic run compiles every module, as it always did.
        let aot = context.paths.filter(|_| context.timing == Timing::Play).and_then(AotCache::for_paths);
        match Engine::with_aot(context.timing, aot) {
            Ok(made) => *context.engine = Some(made),
            Err(source) => return Err(wasm_failure(context, mod_id, source)),
        }
    }
    let Some(engine) = context.engine.as_ref() else {
        return Err(ModStatus::Failed("the wasm engine is missing".to_owned()));
    };
    let module = match engine.compile(&code) {
        Ok(module) => module,
        Err(source) => return Err(wasm_failure(context, mod_id, source)),
    };
    // Read in a sandbox with no host function before the mod starts; a module that cannot answer keeps its
    // manifest's settings.
    let declared_settings = match module.describe_settings() {
        Ok(extract) => extract.settings,
        Err(error) => {
            let message = format!("its settings schema was not read: {error}");
            context.problems.push(ModError::Declaration { id: mod_id.clone(), message });
            Vec::new()
        }
    };
    match WasmInstance::start(&module) {
        Ok((instance, mut registration)) => {
            if let Some(refused) = undeclared_provider(&available.manifest, &registration) {
                return Err(ModStatus::Refused(refused));
            }
            registration.declared_settings = declared_settings;
            Ok(Booted {
                instance: Instance::Wasm { module, instance: Box::new(instance) },
                registration,
                parts: DeclaredParts::default(),
                status: ModStatus::Loaded(RunState::Running),
                package: Some(package),
            })
        }
        Err(source) => Err(wasm_failure(context, mod_id, source)),
    }
}

/// The first `[[providers]]` row of a wasm module's manifest that the module never declared (`DECLARE_PROVIDER`):
/// such a module is refused at boot, before it runs, as the row and the module do not match.
fn undeclared_provider(manifest: &Manifest, registration: &Registration) -> Option<Refused> {
    manifest.providers.iter().find_map(|provider| {
        let declared = provider.replaces.rsplit_once('@').and_then(|(slot, major)| {
            let major = major.parse::<u16>().ok()?;
            crate::provider::check_declared(slot, major, &registration.providers).ok()
        });
        declared
            .is_none()
            .then(|| Refused::ProviderMismatch { name: provider.name.clone(), replaces: provider.replaces.clone() })
    })
}

/// Checks what the mod declared, against its manifest. Recorded as problems and dropped (the mod still loads): an
/// attachment of another mod's id, a setting the schema refuses or that disagrees with `mod.toml`, an attachment
/// without the `persistence` capability and a hook without the capability it needs (`hook_capability`). A
/// subscription to a hook the game does not call yet is kept and warned about.
pub(crate) fn check_declarations(
    loaded: &mut LoadedMod,
    manifest: &Manifest,
    problems: &mut Vec<ModError>,
    warnings: &mut Vec<ModWarning>,
) {
    let own = loaded.id.clone();
    let mut declaration = |message: String| problems.push(ModError::Declaration { id: own.clone(), message });
    let persistent = loaded.allows(Capability::Persistence);
    for (owner, name) in std::mem::take(&mut loaded.registration.attachments) {
        if owner != own.as_str() {
            declaration(format!("the attachment {name} names the mod {owner}, not this one"));
        } else if !persistent {
            declaration(format!("the attachment {name} needs the capability \"{}\"", Capability::Persistence));
        } else {
            loaded.registration.attachments.push((owner, name));
        }
    }
    for hook in Hook::ALL {
        let Some(needed) = hook_capability(hook) else { continue };
        if loaded.registration.subscribed.contains(hook) && !loaded.allows(needed) {
            loaded.registration.subscribed.remove(hook);
            declaration(format!("the hook {} needs the capability \"{needed}\"", hook.name()));
        }
    }
    // A hook that changes routes is part of the deterministic outcome: a mod left out of replays may not take it.
    let transform = Hook::RouteCostTransform;
    if manifest.deterministic == DeterministicMode::Skip && loaded.registration.subscribed.contains(transform) {
        loaded.registration.subscribed.remove(transform);
        declaration(format!(
            "the hook {} changes routes, so it needs [runtime] deterministic = \"run\"",
            transform.name()
        ));
    }
    super::objects::refuse_handlers(loaded).into_iter().for_each(&mut declaration);
    if matches!(loaded.instance, Instance::Wasm { .. }) {
        for hook in Hook::ALL.into_iter().filter(|hook| hook.is_native_only()) {
            if loaded.registration.subscribed.contains(hook) {
                loaded.registration.subscribed.remove(hook);
                declaration(format!("the hook {} is for native mods only", hook.name()));
            }
        }
    }
    // The declared settings (`settings_schema`, else the manifest's) come first, in their order; `register` adds
    // the keys they do not have.
    let unified = unified_settings(std::mem::take(&mut loaded.registration.declared_settings), manifest);
    if let Some(refused) = &unified.refused {
        declaration(format!("settings_schema() was refused, mod.toml's settings are used: {refused}"));
    }
    let base = if unified.source == SettingsSource::Programmatic {
        let mut schema = Schema::default();
        for setting in &unified.settings {
            if let Err(error) = schema.push(field_of(setting)) {
                declaration(error.to_string());
            }
        }
        loaded.schema = schema;
        "settings_schema()"
    } else {
        loaded.schema = manifest.settings_schema();
        "mod.toml"
    };
    loaded.setting_defs = unified.settings;
    let mut registered = Vec::new();
    for field in std::mem::take(&mut loaded.registration.settings) {
        if registered.contains(&field.key) {
            declaration(crate::settings::SchemaError::Repeated { key: field.key }.to_string());
            continue;
        }
        registered.push(field.key.clone());
        // A key the declared settings already have: the same declaration again is fine; a different one is a
        // warning (the declared one is used), since the settings belong in `mod.toml` alone.
        let mut redeclared = |why: String| {
            warnings.push(ModWarning::SettingRedeclared { id: own.clone(), key: field.key.clone(), why });
        };
        match loaded.schema.fields.iter_mut().find(|declared| declared.key == field.key) {
            Some(declared) if !declared.kind.matches_registered(&field.kind) => redeclared(format!(
                "register() declares {:?}, {base} declares {:?}; {base}'s is used",
                field.kind, declared.kind
            )),
            Some(declared) if declared.label.is_empty() => declared.label = field.label,
            Some(declared) if declared.label != field.label => redeclared(format!(
                "register() labels it {:?}, {base} labels it {:?}; {base}'s is used",
                field.label, declared.label
            )),
            Some(_) => {}
            None => {
                if let Err(error) = loaded.schema.push(field) {
                    declaration(error.to_string());
                }
            }
        }
    }
    // Structured warnings only: the mod's own log stays for what the mod itself did.
    super::support::warn_unsupported(&loaded.registration, &own, warnings);
    for table in unwired_tables(manifest) {
        warnings.push(ModWarning::NotWired { id: own.clone(), table });
    }
}

/// The tables of `manifest` that no part of the game reads yet: they are parsed and kept for the mod (and listed by
/// `Mods::network_policies` and `Mods::resource_patch_mods`), but change nothing in a city.
fn unwired_tables(manifest: &Manifest) -> impl Iterator<Item = &'static str> {
    let policy = manifest.network_policy.is_some().then_some("network_policy");
    let resources = manifest.resources.patches.then_some("resources");
    policy.into_iter().chain(resources)
}

/// Reads the mod's saved settings against its schema; what cannot be read becomes a problem and a default.
pub(crate) fn load_values(loaded: &mut LoadedMod, paths: Option<&ModPaths>, problems: &mut Vec<ModError>) {
    read_values(loaded, paths, problems);
    loaded.refresh_shown();
}

fn read_values(loaded: &mut LoadedMod, paths: Option<&ModPaths>, problems: &mut Vec<ModError>) {
    loaded.values = Values::defaults(&loaded.schema);
    let Some(paths) = paths else { return };
    if loaded.schema.fields.is_empty() {
        return;
    }
    let path = paths.settings_file(&loaded.id);
    match Values::load(&path, &loaded.schema) {
        Ok((values, issues)) => {
            problems.extend(issues.into_iter().map(|source| ModError::Setting { path: path.clone(), source }));
            loaded.values = values;
        }
        Err(error) => problems.push(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::attachments::record_key;

    /// Behaviour: a mod whose save-record key is the compatibility stamp's is refused, whatever its id; two mods
    /// sharing a key still collide as before and a free key is free.
    #[test]
    fn the_compat_stamp_key_cannot_be_taken_by_a_mod() {
        let mut keys = BTreeMap::new();
        let first = ModId::new("first").unwrap();
        keys.insert(record_key("first"), first.clone());
        assert_eq!(taken_record_key(&keys, compat_stamp_key()), Some(ModId::host_stamp()));
        assert_eq!(taken_record_key(&keys, record_key("first")), Some(first));
        assert_eq!(taken_record_key(&keys, record_key("second")), None);
    }

    fn running(id: &str) -> LoadedMod {
        let status = ModStatus::Loaded(RunState::Running);
        LoadedMod::new(ModId::new(id).unwrap(), Instance::Content, Registration::default(), status, None)
    }

    /// Behaviour: `find` reaches a load through the id index, which names every pushed load; a load removed behind
    /// the index (as an unload does before the subscriptions are rebuilt) is not returned, and a new load of the same
    /// id is.
    /// Why: the engine toggles look their mod up by id many times per frame; a walk of the load order per lookup is
    /// what the index replaces.
    #[test]
    fn find_uses_the_id_index() {
        let mut mods = Mods::none();
        let a = mods.push_loaded(running("a"));
        let b = mods.push_loaded(running("b"));
        assert_eq!(mods.index.get("a"), Some(&a));
        assert_eq!(mods.index.get("b"), Some(&b));
        assert_eq!(mods.find("b").map(|(key, _)| key), Some(b));
        mods.loaded.remove(a);
        mods.order.retain(|key| *key != a);
        assert!(mods.find("a").is_none());
        let again = mods.push_loaded(running("a"));
        assert_eq!(mods.find("a").map(|(key, _)| key), Some(again));
        assert_eq!(mods.index.get("a"), Some(&again));
        mods.refresh_subscribed();
        assert_eq!(mods.index.len(), 2);
        assert!(mods.find("nobody").is_none());
    }
}
