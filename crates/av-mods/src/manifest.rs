//! The manifest of a package: what a mod is, what it needs and where it goes in the load order.
//!
//! ```toml
//! id = "founders-fund"
//! name = "Founders Fund"
//! version = "0.1.0"
//! api = "1.0"                  # `<major>.<minor>`, the line the game serves
//! kind = "wasm"                # content, wasm or native; required
//! scopes = ["city"]            # optional: "city" (default) and/or "region", where the frame, input and UI hooks run
//! authors = ["..."]
//! description = "..."
//! conflicts = ["other_mod"]
//!
//! [dependencies]               # id = version requirement; dependencies load first
//! some_library = "^1.2"
//!
//! [dependencies.dep_a]  # the table form: a requirement, and settings of the dependency held while on
//! version = "^0.1"
//! optional = false             # default; `true`: this mod also loads without the dependency
//! settings = { some_fix = true }   # also written `config = { ... }` or `[dependencies.dep_a.config]`
//!
//! [load]                       # ordering without a dependency
//! after = ["a"]
//! before = ["b"]
//! priority = 0                 # ties: lower first, then by id
//!
//! [wasm]                       # only kind = "wasm"; optional
//! sha256 = "<64 lowercase hex digits>"
//!
//! [native]                     # only kind = "native"; required there
//! build = "<tag>"
//!
//! capabilities = ["funds", "traffic", "render-hints", "persistence"]   # default: none, see below
//!
//! [compatibility]              # optional; says whether the mod stops a city from opening in the original game
//! breaks_original_saves = true # default false; from API 1.1 also "beyond-original-size"
//! reason = "..."               # optional, at most 280 characters
//!
//! [runtime]                    # API 1.1, optional
//! deterministic = "run"        # default; "skip": a deterministic run (replays, scenarios) leaves the mod out
//!
//! [decide]                     # API 1.1, optional
//! pure = ["cursor_type"]       # decision sites whose answer depends only on their inputs
//!
//! [jobs]                       # API 1.1, kind = "wasm" only, optional
//! class = "long"               # long jobs: off the tick, with their own limits
//! memory_mb = 256              # 1 to 2048, default 256
//! minutes = 10                 # 1 to 60, default 10
//!
//! [[providers]]                # API 1.3, optional, repeatable; a module system that replaces a game system
//! name = "metro_router"        # the name the module registers it under (`SystemSpec::name`)
//! replaces = "traffic.routes@1" # the slot and its major (`SystemSpec::replaces`); needs "replace-traffic-routes"
//!
//! [[interfaces]]               # API 1.3, optional, repeatable; a versioned interface between mods
//! provides = "transit.fares@1" # <name>@<major>: this mod provides it to the mods that use it
//! [[interfaces]]
//! uses = "transit.fares@1"     # needs a [dependencies] entry on the mod that provides it
//! optional = true              # mirrors that dependency's `optional`, and must match it
//!
//! [ruleset]                    # API 1.3, optional; a scenario or total conversion, at most one per session
//! id = "island_economy"        # stable name, recorded in the saves made under it
//! version = 1                  # from 1; a save opens under this version or a later one
//! providers = { "economy.demand@1" = "housing-market" }   # slot -> the mod that must own it (a required dependency)
//! initial = { name = "Isle", funds = 50000, year = 2000, month = 1, day = 1 }   # what the guest founds a city with
//! goals = [ { id = "pop10k", label = "Reach 10,000 residents" } ]   # labels only; the guest evaluates them
//!
//! [[shader]]                   # optional, repeatable; needs the "shaders" capability when capabilities are listed
//! slot = "water"               # lighting, fog, water, sky, shadow or post; one file per slot
//! file = "shaders/water.wgsl"  # a path inside the package: relative, '/' separated, no '..'
//!
//! [settings.max_vehicles]      # optional; one table per setting, in page order
//! kind = "int"                 # bool, int, float, string or choice
//! default = 400
//! min = 50                     # int and float only; optional
//! max = 2000
//! label = "Most kept vehicles"   # a plain string (English), or texts by locale:
//! description = { en = "...", "pt-BR" = "..." }   # `en` is the fallback (else `en-*`, else the first tag)
//!
//! [settings.style]
//! kind = "choice"
//! options = ["short", "long"]
//! default = "short"            # an option, or its index
//! ```
//!
//! The texts above are English. A mod translates its name, summary, setting labels, setting descriptions and
//! choice options in `locales/<tag>.toml` files next to `mod.toml` (see the `locales` module): they are applied
//! on top of this manifest with [`Manifest::apply_locale`] and fill `name_text`, `summary`, and the settings'
//! `label`, `description` and `choices`.
//!
//! `[settings.*]` lets the launcher and the registry show a mod's settings without running its code. A mod that
//! declares its settings from code instead (`Hooks::settings_schema`, with translations) has them used in place of
//! `[settings.*]`; the registry reads them from a wasm package in a sandbox with no host functions. A mod may
//! also declare settings with `Registrar::setting`; a key declared in both places must agree (the host keeps the
//! manifest's and reports the difference), and a key only `register` declares is added after the manifest's.
//!
//! A dependency in the table form pins settings of the dependency: while this mod is on, each listed setting of the
//! dependency reads the pinned value whatever the player saved for it (see `order.rs`). A pinned key must be one the
//! dependency's `[settings.*]` declares, with a value of its kind and in its range (an option's text for a choice);
//! anything else is a manifest error of this mod, found when the mods are ordered.
//!
//! `capabilities` names what the mod may touch: `funds`, `traffic`, `render-hints`, `persistence`, `camera`,
//! `shaders`, `sim-read`, `sim-write`, `terrain`, `lots`, `networks`, `disasters`, `audio`, `ui` and `input`, plus,
//! from API 0.2, `cheats`, `world-write` (also written `world_write`), `resources` and `export`. A
//! manifest without the field gets none (default deny); a manifest with the field gets only those it lists, and the
//! host enforces it. A `[ui]` section (`theme`, `extends`, `[[ui.fragment]]` with `slot` and `entry`) needs `ui`.
//!
//! From API 0.2, `[resources] patches = true` (needs `resources`) and `[network_policy]` (needs `networks`, see
//! [`NetworkPolicy`]).
//!
//! Unknown fields are an error (a typo would otherwise be silently ignored); `api` is checked first,
//! so a manifest written for another API line says so instead of reporting its new fields. `mixin`
//! (an array of tables, at the top or under `[native]`) belongs to the SDK kit and is kept unread.

mod policy;

pub use policy::{Network, NetworkPolicy, Resources};

use std::collections::BTreeMap;
use std::fmt;

use avenue_mod_api::{ApiLine, DecisionSet, DecisionSite, LocalizedText, Scope};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};

use avenue_mod_api::SettingValue;

use crate::error::ManifestError;
use crate::file_name::is_windows_reserved;
use crate::id::ModId;
use crate::settings::{Field, FieldKind, Schema, values::read_value};

/// The one API line this game serves.
pub const SERVED: ApiLine = avenue_mod_api::API;

/// What a mod contains and how it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModKind {
    /// Files only (models, lots, data) that the game mounts.
    Content,
    /// Code compiled to wasm, run in a sandbox.
    Wasm,
    /// Code linked into the game.
    Native,
}

impl fmt::Display for ModKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ModKind::Content => "content",
            ModKind::Wasm => "wasm",
            ModKind::Native => "native",
        })
    }
}

/// What a mod may touch, as `capabilities` in `mod.toml` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    /// `EconomyCommand::Deposit` and `EconomyCommand::Withdraw`.
    Funds,
    /// The traffic and vehicle hooks (spawn, path, keep-alive, despawn, trips, densities, the traffic frame).
    Traffic,
    /// `CameraCommand::SetRenderHint`.
    RenderHints,
    /// Attachments: the mod's records in the save.
    Persistence,
    /// The camera: the `CameraInput` hook and camera commands (a free 3D camera, bookmarks).
    Camera,
    /// `[[shader]]` files that replace a slot of the renderer.
    Shaders,
    /// Reading the simulation beyond the basic view (demand, budgets, maps).
    SimRead,
    /// Changing the simulation's state beyond funds.
    SimWrite,
    /// Reading and editing the terrain.
    Terrain,
    /// Placing, changing and removing lots.
    Lots,
    /// Building and changing transport networks.
    Networks,
    /// Starting and stopping disasters.
    Disasters,
    /// Playing sounds and music.
    Audio,
    /// In-game panels, HUD elements and toolbar buttons (`UiAction`).
    Ui,
    /// Keyboard input (`Key`) and key bindings.
    Input,
    /// Running cheat lines (`Command::Cheat`).
    Cheats,
    /// Changing the world itself: terrain heights, speed and pause, the region, placement conflicts.
    #[serde(alias = "world_write")]
    WorldWrite,
    /// Patching, replacing and registering game resources.
    Resources,
    /// Writing files into the mod's export folder.
    Export,
    /// API 1.1: setting the engine's rule values (`Command::Rules`).
    Rules,
    /// API 1.1: bulk world edits and founding a city (`Command::WorldEdit`), with `world-write`.
    #[serde(alias = "world_edit_bulk")]
    WorldEditBulk,
    /// API 1.3: taking over the game's route system (`traffic.routes`); granted apart from `traffic`, which only
    /// observes.
    ReplaceTrafficRoutes,
    /// API 1.3: adjusting the published costs of the route slot before a search (`Hook::RouteCostTransform`); granted
    /// apart from `traffic`, since pricing changes which routes win.
    TransformTrafficCosts,
    /// API 1.3: taking over the game's tax and economy modifiers of demand (`economy.demand`); granted apart from
    /// `sim-read` and `sim-write`.
    ReplaceEconomyDemand,
}

impl Capability {
    /// Every capability, in display order.
    pub const ALL: [Capability; 24] = [
        Capability::Funds,
        Capability::Traffic,
        Capability::RenderHints,
        Capability::Persistence,
        Capability::Camera,
        Capability::Shaders,
        Capability::SimRead,
        Capability::SimWrite,
        Capability::Terrain,
        Capability::Lots,
        Capability::Networks,
        Capability::Disasters,
        Capability::Audio,
        Capability::Ui,
        Capability::Input,
        Capability::Cheats,
        Capability::WorldWrite,
        Capability::Resources,
        Capability::Export,
        Capability::Rules,
        Capability::WorldEditBulk,
        Capability::ReplaceTrafficRoutes,
        Capability::TransformTrafficCosts,
        Capability::ReplaceEconomyDemand,
    ];

    /// The grant a replacement of the game system `slot` (`<slot>` or `<slot>@<major>`) needs: the capability named
    /// `replace-<slot with dots as dashes>`; `None` when no such capability exists, so no mod can replace it.
    #[must_use]
    pub fn replacement_grant(slot: &str) -> Option<Capability> {
        let slot = slot.split_once('@').map_or(slot, |(slot, _major)| slot);
        let wanted = format!("replace-{}", slot.replace('.', "-"));
        Capability::ALL.into_iter().find(|capability| capability.name() == wanted)
    }

    /// The capabilities a content mod (no code) may list from API 1.1: the ones its declarative tables use
    /// (`[[shader]]`, `[ui]`, `[resources]`, `[network_policy]`). Every other one is only used by code.
    pub const DECLARATIVE: [Capability; 4] =
        [Capability::Shaders, Capability::Ui, Capability::Resources, Capability::Networks];

    /// The name `mod.toml` uses.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Capability::Funds => "funds",
            Capability::Traffic => "traffic",
            Capability::RenderHints => "render-hints",
            Capability::Persistence => "persistence",
            Capability::Camera => "camera",
            Capability::Shaders => "shaders",
            Capability::SimRead => "sim-read",
            Capability::SimWrite => "sim-write",
            Capability::Terrain => "terrain",
            Capability::Lots => "lots",
            Capability::Networks => "networks",
            Capability::Disasters => "disasters",
            Capability::Audio => "audio",
            Capability::Ui => "ui",
            Capability::Input => "input",
            Capability::Cheats => "cheats",
            Capability::WorldWrite => "world-write",
            Capability::Resources => "resources",
            Capability::Export => "export",
            Capability::Rules => "rules",
            Capability::WorldEditBulk => "world-edit-bulk",
            Capability::ReplaceTrafficRoutes => "replace-traffic-routes",
            Capability::TransformTrafficCosts => "transform-traffic-costs",
            Capability::ReplaceEconomyDemand => "replace-economy-demand",
        }
    }
}

/// The renderer slot a `[[shader]]` file replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ShaderSlot {
    Lighting,
    Fog,
    Water,
    Sky,
    Shadow,
    Post,
}

impl ShaderSlot {
    /// Every slot, in display order.
    pub const ALL: [ShaderSlot; 6] = [
        ShaderSlot::Lighting,
        ShaderSlot::Fog,
        ShaderSlot::Water,
        ShaderSlot::Sky,
        ShaderSlot::Shadow,
        ShaderSlot::Post,
    ];

    /// The name `mod.toml` uses.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            ShaderSlot::Lighting => "lighting",
            ShaderSlot::Fog => "fog",
            ShaderSlot::Water => "water",
            ShaderSlot::Sky => "sky",
            ShaderSlot::Shadow => "shadow",
            ShaderSlot::Post => "post",
        }
    }
}

impl fmt::Display for ShaderSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A `[[shader]]` entry: a file of the package that replaces one slot of the renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shader {
    pub slot: ShaderSlot,
    /// The path inside the package, checked to stay inside it.
    pub file: String,
}

/// One `[[ui.fragment]]`: a template the mod's theme puts into a slot of the HUD.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiFragmentSpec {
    /// The HUD slot the part goes into.
    pub slot: String,
    /// The template file, a path inside the package.
    pub entry: String,
}

/// The `[ui]` section: the HUD parts a mod brings. Needs the `ui` capability.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiSection {
    /// The theme the mod provides, when it is one.
    #[serde(default)]
    pub theme: Option<String>,
    /// The theme this one stands on, when it adds to another instead of replacing it.
    #[serde(default)]
    pub extends: Option<String>,
    /// The parts it adds, in the file's order.
    #[serde(default, rename = "fragment")]
    pub fragments: Vec<UiFragmentSpec>,
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A setting declared in `mod.toml`: the field of the settings page (with the English label), the label with its
/// translations, and the longer text a launcher shows (empty when the manifest has none).
#[derive(Debug, Clone, PartialEq)]
pub struct ManifestSetting {
    pub field: Field,
    pub label: LocalizedText,
    pub description: LocalizedText,
    /// A choice setting's options as the player reads them, one per entry of `field`'s options and in the same
    /// order (the English text is the option's value); empty for every other kind.
    pub choices: Vec<LocalizedText>,
    /// `group`: the id of the heading the setting is listed under (from API 1.1); `None` lists it first.
    pub group: Option<String>,
    /// `requires_restart`: a change takes effect only when the game starts again (from API 1.1).
    pub requires_restart: bool,
    /// `order`: the setting's place on the page, ascending, ties in the file's order (from API 1.1); 0 when absent.
    pub order: i32,
}

/// A dependency: the mod, the versions of it that work, whether this mod can do without it, and the settings of it
/// this mod pins while it is on.
#[derive(Debug, Clone, PartialEq)]
pub struct Dependency {
    pub id: ModId,
    pub version: VersionReq,
    /// `[dependencies.<id>] settings` (also written `config`), by key, as written: empty for the string form.
    pub settings: BTreeMap<String, toml::Value>,
    /// `optional = true`: the mod loads without the dependency (missing, off, or failed to load); when the dependency
    /// is on, it still loads first, its version must fit and its pins hold.
    pub optional: bool,
}

impl Dependency {
    /// The pinned settings as the dependency reads them, checked against what its manifest declares: a key it does
    /// not declare, a value of another kind, out of the range or not one of the options is a manifest error of the
    /// dependent ([`ManifestError::Pin`]).
    pub fn pinned_values(&self, dependency: &Manifest) -> Result<BTreeMap<String, SettingValue>, ManifestError> {
        let schema = dependency.settings_schema();
        self.settings
            .iter()
            .map(|(key, raw)| {
                let pin_error =
                    |message: String| ManifestError::Pin { dep: self.id.clone(), key: key.clone(), message };
                let field = schema
                    .field(key)
                    .ok_or_else(|| pin_error(format!("{} declares no such setting in its manifest", self.id)))?;
                let value = read_value(field, raw).map_err(|error| pin_error(error.to_string()))?;
                Ok((key.clone(), value))
            })
            .collect()
    }
}

/// Where the mod goes in the load order, besides its dependencies.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoadOrder {
    #[serde(default)]
    pub after: Vec<ModId>,
    #[serde(default)]
    pub before: Vec<ModId>,
    #[serde(default)]
    pub priority: i32,
}

/// The longest `[compatibility] reason`, in characters.
pub const COMPATIBILITY_REASON_MAX: usize = 280;

/// The longest `[compatibility] reason` or version text, in UTF-8 bytes: what the save's compatibility stamp reads.
pub const COMPATIBILITY_TEXT_MAX_BYTES: usize = 1024;

/// `[compatibility]`: what the mod does to the saves of the original game.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(try_from = "RawCompatibility")]
pub struct Compatibility {
    /// True when a city saved with the mod on may not open in the original game.
    pub breaks_original_saves: bool,
    /// True when only the saves of cities larger than the original game's are broken
    /// (`breaks_original_saves = "beyond-original-size"`, API 1.1); `breaks_original_saves` is then true too.
    pub only_beyond_original_size: bool,
    /// Why, in at most [`COMPATIBILITY_REASON_MAX`] characters.
    pub reason: Option<String>,
}

/// The word `breaks_original_saves` takes besides `true` and `false`.
const BEYOND_ORIGINAL_SIZE: &str = "beyond-original-size";

/// `breaks_original_saves` as written: a flag, or (API 1.1) a word.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawBreaks {
    Flag(bool),
    Word(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCompatibility {
    breaks_original_saves: Option<RawBreaks>,
    reason: Option<String>,
}

impl TryFrom<RawCompatibility> for Compatibility {
    type Error = String;

    fn try_from(raw: RawCompatibility) -> Result<Compatibility, String> {
        let (breaks_original_saves, only_beyond_original_size) = match raw.breaks_original_saves {
            None | Some(RawBreaks::Flag(false)) => (false, false),
            Some(RawBreaks::Flag(true)) => (true, false),
            Some(RawBreaks::Word(word)) if word == BEYOND_ORIGINAL_SIZE => (true, true),
            Some(RawBreaks::Word(word)) => {
                return Err(format!(
                    "breaks_original_saves: expected true, false or \"{BEYOND_ORIGINAL_SIZE}\", found \"{word}\""
                ));
            }
        };
        Ok(Compatibility { breaks_original_saves, only_beyond_original_size, reason: raw.reason })
    }
}

/// `[runtime] deterministic`: whether the mod runs when the game runs deterministically (replays, scenarios).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeterministicMode {
    /// It runs as in play: its effects are part of the deterministic outcome.
    #[default]
    Run,
    /// It is left out: its effects are cosmetic and a deterministic run is the same without it.
    Skip,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRuntime {
    #[serde(default)]
    deterministic: DeterministicMode,
}

/// A `[[providers]]` entry (API 1.3): a system of the module that replaces a game system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    /// The name the module registers the system under (`SystemSpec::name`).
    pub name: String,
    /// The slot it replaces with its major, `<slot>@<major>` (`SystemSpec::replaces`).
    pub replaces: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProvider {
    name: String,
    replaces: String,
}

/// The API line that brought `[[providers]]` and the replacement grants.
const PROVIDERS_SINCE: ApiLine = ApiLine::new(1, 3);

/// Whether `text` is `<slot>@<major>`: a slot of lowercase letters, digits, `_` and `.`, and a decimal major.
fn is_slot_with_major(text: &str) -> bool {
    let Some((slot, major)) = text.split_once('@') else { return false };
    let slot_ok = !slot.is_empty()
        && slot.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'.'));
    slot_ok && !major.is_empty() && major.len() <= 5 && major.bytes().all(|byte| byte.is_ascii_digit())
}

/// `[[providers]]`, checked against the manifest alone: the API line, the names and slots, one provider per slot
/// and per name, the slot's grant in `capabilities`, and a mod that runs in a deterministic run. The module's
/// registration is matched at binding.
fn providers_of(
    raw: Vec<RawProvider>,
    api: ApiLine,
    capabilities: &[Capability],
    deterministic: DeterministicMode,
) -> Result<Vec<Provider>, ManifestError> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    needs_api(api, PROVIDERS_SINCE, || "providers".to_owned())?;
    let mut providers: Vec<Provider> = Vec::with_capacity(raw.len());
    for RawProvider { name, replaces } in raw {
        if name.is_empty() || name.len() > 256 {
            return Err(invalid("providers.name", &name, "1 to 256 bytes".to_owned()));
        }
        if !is_slot_with_major(&replaces) {
            return Err(invalid("providers.replaces", &replaces, "expected \"<slot>@<major>\"".to_owned()));
        }
        if !Capability::replacement_grant(&replaces).is_some_and(|grant| capabilities.contains(&grant)) {
            let needed = format!("replace-{}", replaces.split_once('@').map_or("", |(slot, _)| slot).replace('.', "-"));
            return Err(invalid("providers.replaces", &replaces, format!("needs the capability \"{needed}\"")));
        }
        if providers.iter().any(|seen| seen.name == name || seen.replaces == replaces) {
            return Err(invalid("providers", &replaces, "a name or a slot is declared twice".to_owned()));
        }
        providers.push(Provider { name, replaces });
    }
    if deterministic == DeterministicMode::Skip {
        return Err(invalid(
            "runtime.deterministic",
            "skip",
            "an authoritative provider must run in a deterministic run".to_owned(),
        ));
    }
    Ok(providers)
}

/// What a mod does with an interface of an `[[interfaces]]` row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterfaceRole {
    /// `provides`: the mod implements the interface for the mods that use it.
    Provides,
    /// `uses`: the mod talks to the interface of one of its dependencies; `optional` loads it without one.
    Uses { optional: bool },
}

/// An `[[interfaces]]` row (API 1.3): a versioned interface the mod provides or uses. Messages on it go only between
/// the mods that list it; a `uses` row is resolved against the mod's direct dependencies when the mods are ordered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interface {
    /// The interface's name, in slot syntax (lowercase letters, digits, `_` and `.`).
    pub name: String,
    pub major: u16,
    pub role: InterfaceRole,
}

impl Interface {
    /// Whether the row names `name@major`.
    #[must_use]
    pub fn is(&self, name: &str, major: u16) -> bool {
        self.name == name && self.major == major
    }

    /// Whether the mod provides the interface.
    #[must_use]
    pub fn provides(&self) -> bool {
        self.role == InterfaceRole::Provides
    }
}

impl fmt::Display for Interface {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.name, self.major)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawInterface {
    provides: Option<String>,
    uses: Option<String>,
    optional: Option<bool>,
}

/// The most `[[interfaces]]` rows one manifest may have.
pub const MAX_INTERFACES: usize = 64;

/// The API line that brought `[[interfaces]]`.
const INTERFACES_SINCE: ApiLine = ApiLine::new(1, 3);

/// `[[interfaces]]`, checked against the manifest alone: the API line, one of `provides` or `uses` per row, the
/// `<name>@<major>` syntax, no row twice and no interface both provided and used, `optional` on a `uses` row only,
/// and a `uses` row backed by a dependency of the same `optional` flag. Which dependency provides it is resolved
/// when the mods are ordered (`order.rs`).
fn interfaces_of(
    raw: Vec<RawInterface>,
    api: ApiLine,
    dependencies: &[Dependency],
) -> Result<Vec<Interface>, ManifestError> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    needs_api(api, INTERFACES_SINCE, || "interfaces".to_owned())?;
    if raw.len() > MAX_INTERFACES {
        return Err(invalid("interfaces", &raw.len().to_string(), format!("at most {MAX_INTERFACES} rows")));
    }
    let mut interfaces: Vec<Interface> = Vec::with_capacity(raw.len());
    for RawInterface { provides, uses, optional } in raw {
        let (field, text, role) = match (provides, uses, optional) {
            (Some(text), None, None) => ("interfaces.provides", text, InterfaceRole::Provides),
            (None, Some(text), optional) => {
                ("interfaces.uses", text, InterfaceRole::Uses { optional: optional.unwrap_or(false) })
            }
            (Some(text), None, Some(_)) => {
                return Err(invalid("interfaces.optional", &text, "only a uses row is optional".to_owned()));
            }
            _ => {
                let why = "a row names exactly one of provides or uses".to_owned();
                return Err(invalid("interfaces", "", why));
            }
        };
        let expected = || invalid(field, &text, "expected \"<name>@<major>\" with a major of 0 to 65535".to_owned());
        if !is_slot_with_major(&text) || text.len() > 256 {
            return Err(expected());
        }
        let Some((name, major)) = text.split_once('@') else { return Err(expected()) };
        let Ok(major) = major.parse::<u16>() else { return Err(expected()) };
        if interfaces.iter().any(|seen| seen.is(name, major)) {
            return Err(invalid(field, &text, "an interface is listed twice".to_owned()));
        }
        if let InterfaceRole::Uses { optional } = role {
            let backed = dependencies.iter().any(|dependency| dependency.optional == optional);
            if !backed {
                let kind = if optional { "an optional" } else { "a required" };
                let why = format!("needs {kind} [dependencies] entry on the mod that provides it");
                return Err(invalid(field, &text, why));
            }
        }
        interfaces.push(Interface { name: name.to_owned(), major, role });
    }
    Ok(interfaces)
}

/// The starting state a ruleset gives a new city (`[ruleset] initial`): what its guest founds the city with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitialState {
    /// The city's name: one line of 1 to 64 bytes.
    pub name: String,
    /// The starting funds, not negative.
    pub funds: i64,
    pub year: u32,
    /// 1 (January) to 12.
    pub month: u8,
    /// 1 to the month's last day.
    pub day: u8,
}

impl InitialState {
    /// The start date as the game keeps it: the Julian day number of the (proleptic Gregorian) date, the month 0-based.
    #[must_use]
    pub fn date(&self) -> avenue_mod_api::Date {
        let (year, month, day) = (i64::from(self.year), i64::from(self.month), i64::from(self.day));
        let shift = (14 - month) / 12;
        let (y, m) = (year + 4800 - shift, month + 12 * shift - 3);
        let julian = day + (153 * m + 2) / 5 + 365 * y + y / 4 - y / 100 + y / 400 - 32_045;
        avenue_mod_api::Date {
            day_number: u32::try_from(julian).unwrap_or(0),
            day: self.day,
            month: self.month - 1,
            year: self.year,
        }
    }
}

/// A goal a ruleset declares (`[ruleset] goals`): a label for the launcher and the panel; the ruleset's own guest
/// code decides when it is met.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalSpec {
    pub id: String,
    pub label: String,
}

/// `[ruleset]` (API 1.3): a scenario or total conversion. It pins the provider of game slots (each a required
/// dependency that must own the slot once the systems are bound), gives the starting state of a new city and labels
/// its goals. At most one runs in a session, and the saves made under it name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ruleset {
    /// Stable name: lowercase letters, digits, `_`, `.` and `-`, 1 to 64 bytes.
    pub id: String,
    /// From 1.
    pub version: u32,
    /// `<slot>@<major>` -> the mod that must own it.
    pub providers: BTreeMap<String, ModId>,
    pub initial: Option<InitialState>,
    pub goals: Vec<GoalSpec>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawInitial {
    name: String,
    funds: i64,
    year: u32,
    month: u8,
    day: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGoal {
    id: String,
    label: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRuleset {
    id: String,
    version: u32,
    #[serde(default)]
    providers: BTreeMap<String, ModId>,
    initial: Option<RawInitial>,
    #[serde(default)]
    goals: Vec<RawGoal>,
}

/// The API line that brought `[ruleset]`.
const RULESET_SINCE: ApiLine = ApiLine::new(1, 3);
/// The most slots one ruleset pins.
pub const MAX_RULESET_PROVIDERS: usize = 16;
/// The most goals one ruleset declares.
pub const MAX_RULESET_GOALS: usize = 32;
/// The longest ruleset or goal id, in bytes.
const RULESET_ID_BYTES: usize = 64;
/// The longest city name of `[ruleset] initial`, in bytes (the game's founding limit).
const RULESET_CITY_NAME_BYTES: usize = 64;
/// The longest goal label, in bytes.
const RULESET_LABEL_BYTES: usize = 256;

/// Whether `text` is a ruleset or goal id: 1 to 64 bytes of lowercase letters, digits, `_`, `.` and `-`.
fn is_ruleset_id(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= RULESET_ID_BYTES
        && text
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'.' | b'-'))
}

/// The last day of `month` (1 to 12) of `year` in the Gregorian calendar.
fn days_in_month(year: u32, month: u8) -> u8 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// `[ruleset]`, checked against the manifest alone: the API line, the id and version, each pinned slot's syntax and
/// its provider a required (not optional) dependency, a sane starting state and unique, labelled goals. Whether the
/// provider owns the slot is checked once the systems are bound (`runtime/systems.rs`).
fn ruleset_of(
    raw: Option<RawRuleset>,
    api: ApiLine,
    dependencies: &[Dependency],
) -> Result<Option<Ruleset>, ManifestError> {
    let Some(raw) = raw else { return Ok(None) };
    needs_api(api, RULESET_SINCE, || "ruleset".to_owned())?;
    if !is_ruleset_id(&raw.id) {
        return Err(invalid("ruleset.id", &raw.id, "1 to 64 bytes of a-z, 0-9, '_', '.' and '-'".to_owned()));
    }
    if raw.version == 0 {
        return Err(invalid("ruleset.version", "0", "a version starts at 1".to_owned()));
    }
    if raw.providers.len() > MAX_RULESET_PROVIDERS {
        let count = raw.providers.len().to_string();
        return Err(invalid("ruleset.providers", &count, format!("at most {MAX_RULESET_PROVIDERS} slots")));
    }
    for (slot, owner) in &raw.providers {
        if !is_slot_with_major(slot) {
            return Err(invalid("ruleset.providers", slot, "expected \"<slot>@<major>\"".to_owned()));
        }
        if !dependencies.iter().any(|dependency| dependency.id == *owner && !dependency.optional) {
            let why = format!("its provider {owner} needs a required [dependencies] entry");
            return Err(invalid("ruleset.providers", slot, why));
        }
    }
    let initial = raw.initial.map(initial_of).transpose()?;
    if raw.goals.len() > MAX_RULESET_GOALS {
        let count = raw.goals.len().to_string();
        return Err(invalid("ruleset.goals", &count, format!("at most {MAX_RULESET_GOALS} goals")));
    }
    let mut goals: Vec<GoalSpec> = Vec::with_capacity(raw.goals.len());
    for RawGoal { id, label } in raw.goals {
        if !is_ruleset_id(&id) || goals.iter().any(|goal| goal.id == id) {
            return Err(invalid(
                "ruleset.goals.id",
                &id,
                "a unique id of 1 to 64 bytes of a-z, 0-9, '_', '.' and '-'".to_owned(),
            ));
        }
        if label.trim().is_empty() || label.len() > RULESET_LABEL_BYTES || label.chars().any(char::is_control) {
            return Err(invalid(
                "ruleset.goals.label",
                &label,
                format!("one line of 1 to {RULESET_LABEL_BYTES} bytes"),
            ));
        }
        goals.push(GoalSpec { id, label });
    }
    Ok(Some(Ruleset { id: raw.id, version: raw.version, providers: raw.providers, initial, goals }))
}

/// `[ruleset] initial`, checked: the founding rules of the game (a one-line name of 1 to 64 bytes, funds that are not
/// negative) and a date that exists.
fn initial_of(raw: RawInitial) -> Result<InitialState, ManifestError> {
    let RawInitial { name, funds, year, month, day } = raw;
    if name.trim().is_empty() || name.len() > RULESET_CITY_NAME_BYTES || name.chars().any(char::is_control) {
        let why = format!("one line of 1 to {RULESET_CITY_NAME_BYTES} bytes");
        return Err(invalid("ruleset.initial.name", &name, why));
    }
    if funds < 0 {
        return Err(invalid("ruleset.initial.funds", &funds.to_string(), "not negative".to_owned()));
    }
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=days_in_month(year, month)).contains(&day) {
        let date = format!("{year}-{month}-{day}");
        return Err(invalid("ruleset.initial", &date, "a date of the years 1 to 9999".to_owned()));
    }
    Ok(InitialState { name, funds, year, month, day })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDecide {
    #[serde(default)]
    pure: Vec<String>,
}

/// The most memory a long job may ask for, in MiB.
pub const LONG_JOB_MEMORY_MB_MAX: u32 = 2048;
/// The longest a long job may ask to run, in minutes.
pub const LONG_JOB_MINUTES_MAX: u32 = 60;
const LONG_JOB_MEMORY_MB_DEFAULT: u32 = 256;
const LONG_JOB_MINUTES_DEFAULT: u32 = 10;

/// `[jobs] class = "long"`: the limits the mod's long jobs ask for, within the engine's caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LongJobs {
    /// The memory of a long job's instance, in MiB (1 to [`LONG_JOB_MEMORY_MB_MAX`]).
    pub memory_mb: u32,
    /// How long a long job may run, in minutes (1 to [`LONG_JOB_MINUTES_MAX`]).
    pub minutes: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum JobClass {
    Long,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawJobs {
    class: JobClass,
    memory_mb: Option<u32>,
    minutes: Option<u32>,
}

impl RawJobs {
    fn checked(self) -> Result<LongJobs, ManifestError> {
        let JobClass::Long = self.class;
        let bounded = |field: &str, value: Option<u32>, default: u32, max: u32| match value {
            None => Ok(default),
            Some(value) if (1..=max).contains(&value) => Ok(value),
            Some(value) => Err(invalid(field, &value.to_string(), format!("expected 1 to {max}"))),
        };
        Ok(LongJobs {
            memory_mb: bounded("jobs.memory_mb", self.memory_mb, LONG_JOB_MEMORY_MB_DEFAULT, LONG_JOB_MEMORY_MB_MAX)?,
            minutes: bounded("jobs.minutes", self.minutes, LONG_JOB_MINUTES_DEFAULT, LONG_JOB_MINUTES_MAX)?,
        })
    }
}

/// The name a decision site has in `[decide] pure`.
#[must_use]
pub const fn decision_site_name(site: DecisionSite) -> &'static str {
    match site {
        DecisionSite::PortStageSwap => "port_stage_swap",
        DecisionSite::GrowthSideBonus => "growth_side_bonus",
        DecisionSite::ThumbnailRowEnd => "thumbnail_row_end",
        DecisionSite::PriorRebuildCell => "prior_rebuild_cell",
        DecisionSite::FerryCanPass => "ferry_can_pass",
        DecisionSite::IntersectionTabStep => "intersection_tab_step",
        DecisionSite::BridgeObstruction => "bridge_obstruction",
        DecisionSite::AccidentFirstCheck => "accident_first_check",
        DecisionSite::AccidentProbability => "accident_probability",
        DecisionSite::GrowthReplaceOccupied => "growth_replace_occupied",
        DecisionSite::CursorType => "cursor_type",
        DecisionSite::AdvicesKeptOnLoad => "advices_kept_on_load",
    }
}

/// `[decide] pure` as the set of the sites it names.
fn pure_decisions_of(names: &[String]) -> Result<DecisionSet, ManifestError> {
    names.iter().try_fold(DecisionSet::EMPTY, |set, name| {
        DecisionSite::ALL
            .into_iter()
            .find(|site| decision_site_name(*site) == name)
            .map(|site| set.with(site))
            .ok_or_else(|| invalid("decide.pure", name, "no decision site has this name".to_owned()))
    })
}

/// A parsed and validated manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub id: ModId,
    pub name: String,
    /// `name` with the translations of the mod's `locales/<tag>.toml` files.
    pub name_text: LocalizedText,
    pub version: Version,
    pub authors: Vec<String>,
    pub description: String,
    /// Optional public repository URL (metadata link only; not required to publish).
    pub repository: Option<String>,
    /// Optional license identifier or description (metadata only; open or closed source allowed).
    pub license: Option<String>,
    /// `description` (the mod's summary) with the translations of the mod's `locales/<tag>.toml` files.
    pub summary: LocalizedText,
    pub api: ApiLine,
    pub kind: ModKind,
    pub dependencies: Vec<Dependency>,
    pub conflicts: Vec<ModId>,
    pub load: LoadOrder,
    /// `[wasm] sha256`, 64 lowercase hex digits.
    pub wasm_sha256: Option<String>,
    /// `[native] build`.
    pub native_build: Option<String>,
    /// `capabilities`, as written (sorted, without repeats). Always `Some` for a parsed manifest: a manifest that
    /// omits the field is granted nothing (default deny).
    pub capabilities: Option<Vec<Capability>>,
    /// `[settings.*]`, in the order the file has them.
    pub settings: Vec<ManifestSetting>,
    /// `[[shader]]`, in the order the file has them.
    pub shaders: Vec<Shader>,
    /// `[ui]`; `None` when the mod brings no HUD parts. Present only when the mod has the `ui` capability.
    pub ui: Option<UiSection>,
    /// `[compatibility]`; the default (saves not broken, no reason) when the section is absent.
    pub compatibility: Compatibility,
    /// The screens the mod's frame, input and UI hooks run in (`scopes = ["city", "region"]`), sorted and without
    /// repeats; only the city view when the manifest does not say.
    pub scopes: Vec<Scope>,
    /// `[resources]`; all off when the section is absent.
    pub resources: Resources,
    /// `[network_policy]`; present only with the `networks` capability.
    pub network_policy: Option<NetworkPolicy>,
    /// The headings the settings' `group`s name, by id: the id itself until a locale file labels it.
    pub groups: BTreeMap<String, LocalizedText>,
    /// `[runtime] deterministic` (API 1.1); `Run` when absent.
    pub deterministic: DeterministicMode,
    /// `[decide] pure` (API 1.1): the decision sites whose answer depends only on their inputs.
    pub pure_decisions: DecisionSet,
    /// `[jobs] class = "long"` (API 1.1); `None` when the mod has no long jobs.
    pub long_jobs: Option<LongJobs>,
    /// The mod's runtime texts by key: the `[strings]` of `locales/en.toml`, translated by the other locale files.
    /// Empty until the locale files are applied.
    pub strings: BTreeMap<String, LocalizedText>,
    /// `[[providers]]` (API 1.3), in the file's order: the module's systems that replace game systems.
    pub providers: Vec<Provider>,
    /// `[[interfaces]]` (API 1.3), in the file's order: the versioned interfaces the mod provides or uses.
    pub interfaces: Vec<Interface>,
    /// `[ruleset]` (API 1.3); `None` for a mod that is not a ruleset.
    pub ruleset: Option<Ruleset>,
}

#[derive(Deserialize)]
struct ApiProbe {
    api: Option<toml::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWasm {
    sha256: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNative {
    build: String,
    #[serde(default, rename = "mixin")]
    _mixin: Vec<toml::Table>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawShader {
    slot: ShaderSlot,
    file: String,
}

/// The type of a `[settings.*]` entry.
#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
enum RawSettingKind {
    Bool,
    Int,
    Float,
    String,
    Choice,
}

/// A text of a `[settings.*]` entry: the English text, or a table of texts by locale tag.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawText {
    Plain(String),
    Localized(BTreeMap<String, String>),
}

impl Default for RawText {
    fn default() -> RawText {
        RawText::Plain(String::new())
    }
}

impl RawText {
    /// The text with its translations. A table's default is its `en` text, else its first `en-*` one, else the
    /// text of its first tag in sorted order; every other entry is a translation.
    fn localized(self, key: &str, what: &str) -> Result<LocalizedText, ManifestError> {
        let mut texts = match self {
            RawText::Plain(text) => return Ok(LocalizedText::new(text)),
            RawText::Localized(texts) => texts,
        };
        let english = texts
            .keys()
            .find(|tag| tag.eq_ignore_ascii_case("en"))
            .or_else(|| texts.keys().find(|tag| tag.to_ascii_lowercase().starts_with("en-")))
            .or_else(|| texts.keys().next())
            .cloned()
            .ok_or_else(|| setting_error(key, format!("the {what} table has no text; write at least `en`")))?;
        let default = texts.remove(&english).unwrap_or_default();
        Ok(LocalizedText { default, translations: texts })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSetting {
    kind: RawSettingKind,
    default: toml::Value,
    min: Option<toml::Value>,
    max: Option<toml::Value>,
    options: Option<Vec<String>>,
    /// A string setting's longest text, in characters; the cap of every text setting when absent.
    max_len: Option<toml::Value>,
    #[serde(default)]
    label: RawText,
    #[serde(default)]
    description: RawText,
    group: Option<String>,
    requires_restart: Option<bool>,
    order: Option<i32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawManifest {
    id: ModId,
    name: String,
    version: String,
    #[serde(default)]
    authors: Vec<String>,
    #[serde(default)]
    description: String,
    repository: Option<String>,
    license: Option<String>,
    api: String,
    kind: ModKind,
    /// A requirement string, or a table with `version` and `settings`.
    #[serde(default)]
    dependencies: BTreeMap<ModId, toml::Value>,
    #[serde(default)]
    conflicts: Vec<ModId>,
    #[serde(default)]
    load: LoadOrder,
    wasm: Option<RawWasm>,
    native: Option<RawNative>,
    capabilities: Option<Vec<Capability>>,
    /// Spanned, so the page order is the file's order whatever map the TOML reader keeps tables in.
    #[serde(default)]
    settings: BTreeMap<String, toml::Spanned<RawSetting>>,
    #[serde(default, rename = "shader")]
    shaders: Vec<RawShader>,
    ui: Option<UiSection>,
    #[serde(default)]
    compatibility: Compatibility,
    scopes: Option<Vec<String>>,
    resources: Option<Resources>,
    network_policy: Option<NetworkPolicy>,
    runtime: Option<RawRuntime>,
    decide: Option<RawDecide>,
    jobs: Option<RawJobs>,
    #[serde(default)]
    providers: Vec<RawProvider>,
    #[serde(default)]
    interfaces: Vec<RawInterface>,
    ruleset: Option<RawRuleset>,
    #[serde(default, rename = "mixin")]
    _mixin: Vec<toml::Table>,
}

fn requirement(field: &str, value: &str) -> Result<VersionReq, ManifestError> {
    VersionReq::parse(value).map_err(|e| invalid(field, value, e.to_string()))
}

/// One `[dependencies]` entry: `id = "<requirement>"`, or the table
/// `{ version = "<requirement>", optional = <bool>, settings = { ... } }`, where `config` is another name for
/// `settings` (one of the two at most).
fn dependency(id: ModId, raw: toml::Value) -> Result<Dependency, ManifestError> {
    let error = |message: String| ManifestError::Dependency { id: id.clone(), message };
    let (version, settings, optional) = match raw {
        toml::Value::String(version) => (version, BTreeMap::new(), false),
        toml::Value::Table(mut table) => {
            let version = match table.remove("version") {
                Some(toml::Value::String(version)) => version,
                Some(_) => return Err(error("version must be a requirement string".to_owned())),
                None => return Err(error("the table needs a version".to_owned())),
            };
            let optional = match table.remove("optional") {
                Some(toml::Value::Boolean(optional)) => optional,
                Some(_) => return Err(error("optional must be true or false".to_owned())),
                None => false,
            };
            let settings = match (table.remove("settings"), table.remove("config")) {
                (Some(_), Some(_)) => {
                    return Err(error("settings and config are the same table; write one of them".to_owned()));
                }
                (Some(toml::Value::Table(pins)), None) | (None, Some(toml::Value::Table(pins))) => {
                    pins.into_iter().collect()
                }
                (Some(_), None) | (None, Some(_)) => {
                    return Err(error("settings (or config) must be a table of key = value".to_owned()));
                }
                (None, None) => BTreeMap::new(),
            };
            if let Some(unknown) = table.keys().next() {
                return Err(error(format!(
                    "unknown field {unknown:?}; expected version, optional, settings or config"
                )));
            }
            (version, settings, optional)
        }
        _ => return Err(error("expected a version requirement or a table".to_owned())),
    };
    Ok(Dependency { version: requirement(&format!("dependencies.{id}"), &version)?, id, settings, optional })
}

fn invalid(field: &str, value: &str, message: String) -> ManifestError {
    ManifestError::InvalidRequirement { field: field.to_owned(), value: value.to_owned(), message }
}

/// `<major>.<minor>`, both a `u16` written in digits.
fn api_line(text: &str) -> Result<ApiLine, ManifestError> {
    let bad = || invalid("api", text, "expected <major>.<minor>, such as 1.0".to_owned());
    let (major, minor) = text.split_once('.').ok_or_else(bad)?;
    let number = |s: &str| {
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) { None } else { s.parse::<u16>().ok() }
    };
    match (number(major), number(minor)) {
        (Some(major), Some(minor)) => Ok(ApiLine { major, minor }),
        _ => Err(bad()),
    }
}

fn setting_error(key: &str, message: impl Into<String>) -> ManifestError {
    ManifestError::Setting { key: key.to_owned(), message: message.into() }
}

fn int_of(key: &str, what: &str, value: &toml::Value) -> Result<i64, ManifestError> {
    value.as_integer().ok_or_else(|| setting_error(key, format!("{what} must be an integer")))
}

fn float_of(key: &str, what: &str, value: &toml::Value) -> Result<f64, ManifestError> {
    match value {
        toml::Value::Float(number) => Ok(*number),
        // An integer is a number too; the setting stores it as a float (a bound past 2^53 rounds).
        toml::Value::Integer(number) => Ok(crate::narrow::lossy_f64(*number)),
        _ => Err(setting_error(key, format!("{what} must be a number"))),
    }
}

/// A string setting's `max_len`: an integer of 1 up to the cap of every text setting. Whether the default fits is
/// the schema's check.
fn max_len_of(key: &str, value: &toml::Value) -> Result<usize, ManifestError> {
    let cap = crate::settings::declared::text_cap();
    usize::try_from(int_of(key, "max_len", value)?)
        .ok()
        .filter(|len| (1..=cap).contains(len))
        .ok_or_else(|| setting_error(key, format!("max_len must be 1 to {cap}")))
}

/// The API line that brought `group`, `requires_restart` and `order` to `[settings.*]`.
const SETTING_LAYOUT_SINCE: ApiLine = ApiLine::new(1, 1);

/// Whether a manifest written for `api` is at `since` or later.
const fn at_least(api: ApiLine, since: ApiLine) -> bool {
    api.major > since.major || (api.major == since.major && api.minor >= since.minor)
}

/// Refuses `key` when the manifest's `api` is older than `since`, the line that brought it.
fn needs_api(api: ApiLine, since: ApiLine, key: impl FnOnce() -> String) -> Result<(), ManifestError> {
    if at_least(api, since) { Ok(()) } else { Err(ManifestError::KeyNeedsApi { key: key(), since: since.to_string() }) }
}

/// The API line that brought `[runtime]`, `[decide]`, `[jobs]` and the word form of `breaks_original_saves`.
const RUNTIME_TABLES_SINCE: ApiLine = ApiLine::new(1, 1);

/// The API line from which a content mod may list only [`Capability::DECLARATIVE`] capabilities.
const CONTENT_CAPABILITIES_SINCE: ApiLine = ApiLine::new(1, 1);

/// One `[settings.<key>]` table as a field of the page, checked by the same rules as `Registrar::setting`. `api` is
/// the line the manifest says, which the keys added later are checked against.
fn setting_field(key: &str, raw: RawSetting, api: ApiLine) -> Result<ManifestSetting, ManifestError> {
    for (name, present) in [
        ("group", raw.group.is_some()),
        ("requires_restart", raw.requires_restart.is_some()),
        ("order", raw.order.is_some()),
    ] {
        if present {
            needs_api(api, SETTING_LAYOUT_SINCE, || format!("settings.{key}.{name}"))?;
        }
    }
    if let Some(group) = &raw.group
        && !crate::settings::declared::is_key(group)
    {
        return Err(setting_error(key, "group must be an id: lowercase letters, digits, '_', '.' or '-'"));
    }
    let bounds_allowed = matches!(raw.kind, RawSettingKind::Int | RawSettingKind::Float);
    if !bounds_allowed && (raw.min.is_some() || raw.max.is_some()) {
        return Err(setting_error(key, "min and max are for int and float settings"));
    }
    if raw.kind != RawSettingKind::Choice && raw.options.is_some() {
        return Err(setting_error(key, "options are for choice settings"));
    }
    if raw.kind != RawSettingKind::String && raw.max_len.is_some() {
        return Err(setting_error(key, "max_len is for string settings"));
    }
    let kind = match raw.kind {
        RawSettingKind::Bool => FieldKind::Bool {
            default: raw.default.as_bool().ok_or_else(|| setting_error(key, "default must be a boolean"))?,
        },
        RawSettingKind::Int => FieldKind::Int {
            default: int_of(key, "default", &raw.default)?,
            min: raw.min.as_ref().map_or(Ok(i64::MIN), |v| int_of(key, "min", v))?,
            max: raw.max.as_ref().map_or(Ok(i64::MAX), |v| int_of(key, "max", v))?,
        },
        RawSettingKind::Float => FieldKind::Float {
            default: float_of(key, "default", &raw.default)?,
            min: raw.min.as_ref().map_or(Ok(f64::MIN), |v| float_of(key, "min", v))?,
            max: raw.max.as_ref().map_or(Ok(f64::MAX), |v| float_of(key, "max", v))?,
        },
        RawSettingKind::String => FieldKind::Text {
            default: raw.default.as_str().ok_or_else(|| setting_error(key, "default must be a string"))?.to_owned(),
            max_len: raw.max_len.as_ref().map_or(Ok(crate::settings::declared::text_cap()), |v| max_len_of(key, v))?,
        },
        RawSettingKind::Choice => {
            let options = raw.options.unwrap_or_default();
            let default = match &raw.default {
                toml::Value::String(name) => options
                    .iter()
                    .position(|option| option == name)
                    .ok_or_else(|| setting_error(key, format!("the default {name:?} is not one of the options")))?,
                toml::Value::Integer(index) => {
                    usize::try_from(*index).map_err(|_| setting_error(key, "the default index is negative"))?
                }
                _ => return Err(setting_error(key, "default must be an option or its index")),
            };
            FieldKind::Choice { default, options }
        }
    };
    let choices = match &kind {
        FieldKind::Choice { options, .. } => options.iter().map(|option| LocalizedText::new(option.as_str())).collect(),
        _ => Vec::new(),
    };
    let label = raw.label.localized(key, "label")?;
    let description = raw.description.localized(key, "description")?;
    let field = Field { key: key.to_owned(), label: label.default.clone(), kind };
    // The same checks a registered setting gets: the key's characters, the bounds, the default, the options.
    Schema::default().push(field.clone()).map_err(|error| setting_error(key, error.to_string()))?;
    // The lengths of the texts and their locale tags are held to the rules of a setting declared from code where
    // the settings are shown (`validate_settings_schema` over `Manifest::setting_defs`), as for a plain label.
    Ok(ManifestSetting {
        field,
        label,
        description,
        choices,
        group: raw.group,
        requires_restart: raw.requires_restart.unwrap_or(false),
        order: raw.order.unwrap_or(0),
    })
}

/// Why a `[[shader]]` file path could leave the package, or `None` when it stays inside: it must be relative, use
/// '/' between parts, and have no empty, `.` or `..` part, no '\\' and no ':' (a drive or a stream name).
fn unsafe_path(file: &str) -> Option<&'static str> {
    if file.is_empty() {
        return Some("the path is empty");
    }
    if file.contains('\\') {
        return Some("the path uses '\\'; use '/'");
    }
    if file.contains(':') {
        return Some("the path has ':' (a drive or a stream name)");
    }
    if file.contains('\0') {
        return Some("the path has a NUL");
    }
    if file.starts_with('/') {
        return Some("the path is absolute");
    }
    if file.split('/').any(|part| part == "..") {
        return Some("the path has '..' and could leave the package");
    }
    if file.split('/').any(|part| part.is_empty() || part == ".") {
        return Some("the path has an empty or '.' part");
    }
    if file.split('/').any(|part| part.ends_with(['.', ' '])) {
        return Some("a part of the path ends in a dot or a space, which Windows drops");
    }
    if file.split('/').any(is_windows_reserved) {
        return Some("a part of the path is a Windows device name");
    }
    None
}

/// The `[[shader]]` entries, checked: a path inside the package, one file per slot, and the "shaders" capability when
/// the manifest lists capabilities.
fn shaders_of(raw: Vec<RawShader>, capabilities: Option<&[Capability]>) -> Result<Vec<Shader>, ManifestError> {
    if !raw.is_empty() && capabilities.is_some_and(|listed| !listed.contains(&Capability::Shaders)) {
        let file = raw[0].file.clone();
        return Err(ManifestError::Shader { file, message: "[[shader]] needs the capability \"shaders\"".to_owned() });
    }
    let mut shaders: Vec<Shader> = Vec::with_capacity(raw.len());
    for RawShader { slot, file } in raw {
        if let Some(why) = unsafe_path(&file) {
            return Err(ManifestError::Shader { file, message: why.to_owned() });
        }
        if shaders.iter().any(|known| known.slot == slot) {
            return Err(ManifestError::Shader { file, message: format!("the slot {slot} already has a file") });
        }
        shaders.push(Shader { slot, file });
    }
    Ok(shaders)
}

/// Each table of the manifest needs its capability, and a network policy its own bounds.
fn check_tables(
    capabilities: &[Capability],
    resources: Option<Resources>,
    policy: Option<&NetworkPolicy>,
) -> Result<(), ManifestError> {
    let needs = |section: &str, present: bool, capability: Capability| {
        if !present || capabilities.contains(&capability) {
            return Ok(());
        }
        let message = format!("[{section}] needs the capability \"{capability}\": add it to `capabilities`");
        Err(invalid(section, "", message))
    };
    needs("resources", resources.is_some(), Capability::Resources)?;
    needs("network_policy", policy.is_some(), Capability::Networks)?;
    policy.map_or(Ok(()), NetworkPolicy::check)
}

/// The `scopes` of a manifest: `city` and `region`, each once; the city view when absent.
fn scopes_of(listed: Option<Vec<String>>) -> Result<Vec<Scope>, ManifestError> {
    let Some(names) = listed else { return Ok(vec![Scope::City]) };
    let mut scopes = Vec::new();
    for name in &names {
        let scope = Scope::from_name(name)
            .ok_or_else(|| invalid("scopes", name, "expected \"city\" or \"region\"".to_owned()))?;
        if scopes.contains(&scope) {
            return Err(invalid("scopes", name, "listed twice".to_owned()));
        }
        scopes.push(scope);
    }
    if scopes.is_empty() {
        return Err(invalid("scopes", "[]", "a mod must run in at least one screen".to_owned()));
    }
    scopes.sort_by_key(|scope| scope.name());
    Ok(scopes)
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The longest `mod.toml` text `parse` reads.
const MANIFEST_TEXT_MAX_BYTES: usize = 256 << 10;

impl Manifest {
    /// Parses and validates a manifest, in this order: TOML syntax; `api`; the typed read; version;
    /// blank name; dependency requirements; sections against the kind; self reference; a dependency
    /// that is also a conflict.
    pub fn parse(text: &str) -> Result<Manifest, ManifestError> {
        Manifest::parse_served(text, SERVED)
    }

    /// [`Manifest::parse`] as a game serving the API line `served` reads it.
    pub(crate) fn parse_served(text: &str, served: ApiLine) -> Result<Manifest, ManifestError> {
        if text.len() > MANIFEST_TEXT_MAX_BYTES {
            return Err(ManifestError::Syntax(format!("the manifest is over {MANIFEST_TEXT_MAX_BYTES} bytes")));
        }
        // `api` first: a manifest for another line may have fields this one rejects.
        let probe: ApiProbe =
            toml::from_str(text).map_err(|parse_error| ManifestError::Syntax(parse_error.message().to_owned()))?;
        if let Some(toml::Value::String(api)) = &probe.api {
            let line = api_line(api)?;
            if !served.serves(line) {
                return Err(ManifestError::ApiNotServed { required: api.clone(), served: served.to_string() });
            }
        }
        let raw: RawManifest =
            toml::from_str(text).map_err(|parse_error| ManifestError::Syntax(parse_error.message().to_owned()))?;
        if raw.version.len() > COMPATIBILITY_TEXT_MAX_BYTES {
            return Err(ManifestError::InvalidVersion {
                value: format!("{} bytes", raw.version.len()),
                message: format!("at most {COMPATIBILITY_TEXT_MAX_BYTES} bytes"),
            });
        }
        let version = Version::parse(&raw.version).map_err(|parse_error| ManifestError::InvalidVersion {
            value: raw.version.clone(),
            message: parse_error.to_string(),
        })?;
        if raw.name.trim().is_empty() {
            return Err(ManifestError::EmptyName);
        }
        let dependencies = raw
            .dependencies
            .into_iter()
            .map(|(id, raw)| dependency(id, raw))
            .collect::<Result<Vec<_>, ManifestError>>()?;
        let section = |name: &'static str, present: bool, wanted: ModKind, required: bool| {
            if present != (raw.kind == wanted) && (present || required) {
                Err(ManifestError::KindSection { kind: raw.kind, section: name })
            } else {
                Ok(())
            }
        };
        section("wasm", raw.wasm.is_some(), ModKind::Wasm, false)?;
        section("native", raw.native.is_some(), ModKind::Native, true)?;
        section("jobs", raw.jobs.is_some(), ModKind::Wasm, false)?;
        let wasm_sha256 = raw.wasm.and_then(|w| w.sha256);
        if let Some(hash) = &wasm_sha256
            && !is_sha256(hash)
        {
            return Err(invalid("wasm.sha256", hash, "expected 64 lowercase hex digits".to_owned()));
        }
        let api = api_line(&raw.api)?;
        let mut settings = raw.settings.into_iter().collect::<Vec<_>>();
        settings.sort_by_key(|(_, raw)| raw.span().start);
        let mut settings = settings
            .into_iter()
            .map(|(key, raw)| setting_field(&key, raw.into_inner(), api))
            .collect::<Result<Vec<_>, ManifestError>>()?;
        // A stable sort: settings of the same `order` keep the file's order.
        settings.sort_by_key(|setting| setting.order);
        let groups = settings
            .iter()
            .filter_map(|setting| setting.group.clone())
            .map(|id| (id.clone(), LocalizedText::new(id)))
            .collect();
        let capabilities = Some({
            let mut listed = raw.capabilities.unwrap_or_default();
            listed.sort_unstable();
            listed.dedup();
            listed
        });
        if raw.kind == ModKind::Content
            && at_least(api, CONTENT_CAPABILITIES_SINCE)
            && let Some(&capability) =
                capabilities.iter().flatten().find(|capability| !Capability::DECLARATIVE.contains(capability))
        {
            return Err(ManifestError::CapabilityNeedsCode { capability });
        }
        let shaders = shaders_of(raw.shaders, capabilities.as_deref())?;
        if raw.ui.is_some() && capabilities.as_deref().is_none_or(|listed| !listed.contains(&Capability::Ui)) {
            return Err(ManifestError::Ui {
                message: "[ui] needs the capability \"ui\": add it to `capabilities`".to_owned(),
            });
        }
        for fragment in raw.ui.iter().flat_map(|ui| &ui.fragments) {
            if let Some(why) = unsafe_path(&fragment.entry) {
                return Err(ManifestError::Ui { message: format!("fragment entry {:?}: {why}", fragment.entry) });
            }
        }
        if let Some(reason) = &raw.compatibility.reason {
            let length = reason.chars().count();
            if length > COMPATIBILITY_REASON_MAX || reason.len() > COMPATIBILITY_TEXT_MAX_BYTES {
                return Err(invalid(
                    "compatibility.reason",
                    &format!("{length} characters, {} bytes", reason.len()),
                    format!("at most {COMPATIBILITY_REASON_MAX} characters and {COMPATIBILITY_TEXT_MAX_BYTES} bytes"),
                ));
            }
        }
        check_tables(capabilities.as_deref().unwrap_or_default(), raw.resources, raw.network_policy.as_ref())?;
        for (present, key) in [
            (raw.runtime.is_some(), "runtime"),
            (raw.decide.is_some(), "decide"),
            (raw.jobs.is_some(), "jobs"),
            (raw.compatibility.only_beyond_original_size, "compatibility.breaks_original_saves"),
        ] {
            if present {
                needs_api(api, RUNTIME_TABLES_SINCE, || key.to_owned())?;
            }
        }
        let pure_decisions = pure_decisions_of(raw.decide.map(|decide| decide.pure).as_deref().unwrap_or_default())?;
        let long_jobs = raw.jobs.map(RawJobs::checked).transpose()?;
        let deterministic = raw.runtime.map(|runtime| runtime.deterministic).unwrap_or_default();
        let providers = providers_of(raw.providers, api, capabilities.as_deref().unwrap_or_default(), deterministic)?;
        let interfaces = interfaces_of(raw.interfaces, api, &dependencies)?;
        let ruleset = ruleset_of(raw.ruleset, api, &dependencies)?;
        let manifest = Manifest {
            api,
            id: raw.id,
            name_text: LocalizedText::new(raw.name.as_str()),
            name: raw.name,
            version,
            authors: raw.authors,
            summary: LocalizedText::new(raw.description.as_str()),
            description: raw.description,
            repository: raw.repository,
            license: raw.license,
            kind: raw.kind,
            dependencies,
            conflicts: raw.conflicts,
            load: raw.load,
            wasm_sha256,
            native_build: raw.native.map(|n| n.build),
            capabilities,
            settings,
            shaders,
            ui: raw.ui,
            compatibility: raw.compatibility,
            scopes: scopes_of(raw.scopes)?,
            resources: raw.resources.unwrap_or_default(),
            network_policy: raw.network_policy,
            groups,
            deterministic,
            pure_decisions,
            long_jobs,
            strings: BTreeMap::new(),
            providers,
            interfaces,
            ruleset,
        };
        manifest.validate()?;
        Ok(manifest)
    }

    fn validate(&self) -> Result<(), ManifestError> {
        let own_id = &self.id;
        let neighbours = self
            .dependencies
            .iter()
            .map(|dependency| &dependency.id)
            .chain(&self.conflicts)
            .chain(&self.load.after)
            .chain(&self.load.before);
        if neighbours.into_iter().any(|id| id == own_id) {
            return Err(ManifestError::SelfReference(own_id.clone()));
        }
        if let Some(dependency) = self.dependencies.iter().find(|dependency| self.conflicts.contains(&dependency.id)) {
            return Err(ManifestError::DependsAndConflicts(dependency.id.clone()));
        }
        Ok(())
    }

    /// Whether `self` and `other` must not load together (either side may declare it).
    #[must_use]
    pub fn conflicts_with(&self, other: &Manifest) -> bool {
        self.conflicts.contains(&other.id) || other.conflicts.contains(&self.id)
    }

    /// The capabilities the mod runs with: the ones it lists, none when the manifest has no `capabilities` field.
    /// What the launcher and the registry show.
    #[must_use]
    pub fn effective_capabilities(&self) -> Vec<Capability> {
        self.capabilities.clone().unwrap_or_default()
    }

    /// Whether the mod's frame, input and UI hooks run in `scope`.
    #[must_use]
    pub fn runs_in(&self, scope: Scope) -> bool {
        self.scopes.contains(&scope)
    }

    /// Whether the mod may use `capability`.
    #[must_use]
    pub fn allows(&self, capability: Capability) -> bool {
        self.capabilities.as_ref().is_some_and(|listed| listed.contains(&capability))
    }

    /// The settings `mod.toml` declares, as a schema in page order.
    #[must_use]
    pub fn settings_schema(&self) -> Schema {
        Schema { fields: self.settings.iter().map(|setting| setting.field.clone()).collect() }
    }

    /// `[settings.*]` in the shape a mod declares from code (`Hooks::settings_schema`), in the file's order: what
    /// the game and the registry show when the mod's code declares no setting.
    #[must_use]
    pub fn setting_defs(&self) -> Vec<avenue_mod_api::SettingDef> {
        self.settings
            .iter()
            .map(|setting| {
                let mut def = crate::settings::manifest_setting_def(setting);
                def.group = setting
                    .group
                    .as_ref()
                    .map(|id| self.groups.get(id).cloned().unwrap_or_else(|| LocalizedText::new(id.as_str())));
                def.requires_restart = setting.requires_restart;
                def
            })
            .collect()
    }

    /// What the player's trust is kept against: the id and the exact version.
    #[must_use]
    pub fn trust_key(&self) -> String {
        format!("{}@{}", self.id, self.version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r#"
        id = "no_fade_vehicles"
        name = "Realistic optimized traffic"
        version = "0.1.0"
        authors = ["A", "B"]
        description = "Cars follow commutes."
        api = "1.0"
        kind = "wasm"
        conflicts = ["old_traffic"]

        [dependencies]
        lib_a = "^1.2"

        [load]
        after = ["x"]
        before = ["y"]
        priority = -5

        [wasm]
        sha256 = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    "#;

    fn minimal(extra: &str) -> String {
        format!("id = \"m\"\nname = \"M\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n{extra}")
    }

    fn with_kind(kind: &str, extra: &str) -> String {
        minimal(extra).replace("kind = \"content\"", &format!("kind = \"{kind}\""))
    }

    #[test]
    fn compatibility_defaults_to_not_breaking_saves() {
        let manifest = Manifest::parse(&minimal("")).expect("valid");
        assert_eq!(manifest.compatibility, Compatibility::default());
    }

    #[test]
    fn compatibility_can_declare_broken_saves_with_a_reason() {
        let manifest = Manifest::parse(&minimal(
            "[compatibility]\nbreaks_original_saves = true\nreason = \"Makes tiles the original cannot load\"\n",
        ))
        .expect("valid");
        assert!(manifest.compatibility.breaks_original_saves);
        assert_eq!(manifest.compatibility.reason.as_deref(), Some("Makes tiles the original cannot load"));
    }

    /// Behaviour: 280 characters of 4-byte text is 1,120 bytes, over what the stamp reads: refused; a version text
    /// over the byte cap is refused too.
    #[test]
    fn compatibility_text_is_capped_in_bytes() {
        let wide = format!("[compatibility]\nreason = \"{}\"\n", "😀".repeat(COMPATIBILITY_REASON_MAX));
        assert!(matches!(Manifest::parse(&minimal(&wide)), Err(ManifestError::InvalidRequirement { .. })));
        let fits = format!("[compatibility]\nreason = \"{}\"\n", "日".repeat(COMPATIBILITY_REASON_MAX));
        assert!(Manifest::parse(&minimal(&fits)).is_ok(), "840 bytes fits");
        let text = minimal("").replace("version = \"1.0.0\"", &format!("version = \"1.0.0-{}\"", "a".repeat(1100)));
        assert!(matches!(Manifest::parse(&text), Err(ManifestError::InvalidVersion { .. })));
    }

    #[test]
    fn compatibility_reason_over_280_characters_is_refused() {
        let ok = format!("[compatibility]\nreason = \"{}\"\n", "é".repeat(COMPATIBILITY_REASON_MAX));
        assert!(Manifest::parse(&minimal(&ok)).is_ok(), "exactly the limit, counted in characters");
        let long = format!("[compatibility]\nbreaks_original_saves = true\nreason = \"{}\"\n", "x".repeat(281));
        assert!(matches!(Manifest::parse(&minimal(&long)), Err(ManifestError::InvalidRequirement { .. })));
        let unknown = "[compatibility]\nbogus = 1\n";
        assert!(matches!(Manifest::parse(&minimal(unknown)), Err(ManifestError::Syntax(_))));
    }

    #[test]
    fn parses_every_field() {
        let manifest = Manifest::parse(FULL).expect("valid");
        assert_eq!(manifest.id.as_str(), "no_fade_vehicles");
        assert_eq!(manifest.name, "Realistic optimized traffic");
        assert_eq!(manifest.version, Version::new(0, 1, 0));
        assert_eq!(manifest.authors, ["A", "B"]);
        assert_eq!(manifest.api, ApiLine::new(1, 0));
        assert_eq!(manifest.kind, ModKind::Wasm);
        assert_eq!(manifest.conflicts, [ModId::new("old_traffic").unwrap()]);
        assert_eq!(manifest.dependencies.len(), 1);
        assert_eq!(manifest.dependencies[0].id.as_str(), "lib_a");
        assert!(manifest.dependencies[0].version.matches(&Version::new(1, 3, 0)));
        assert!(!manifest.dependencies[0].version.matches(&Version::new(2, 0, 0)));
        assert_eq!(manifest.load.after, [ModId::new("x").unwrap()]);
        assert_eq!(manifest.load.before, [ModId::new("y").unwrap()]);
        assert_eq!(manifest.load.priority, -5);
        assert_eq!(
            manifest.wasm_sha256.as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        assert_eq!(manifest.native_build, None);
    }

    #[test]
    fn defaults_for_optional_fields() {
        let m = Manifest::parse(&minimal("")).unwrap();
        assert_eq!(m.kind, ModKind::Content);
        assert!(m.authors.is_empty() && m.description.is_empty());
        assert!(m.dependencies.is_empty() && m.conflicts.is_empty());
        assert_eq!(m.load, LoadOrder::default());
        assert!(m.wasm_sha256.is_none() && m.native_build.is_none());
        assert_eq!(m.capabilities, Some(Vec::new()));
        assert!(m.settings.is_empty() && m.ui.is_none());
    }

    #[test]
    fn a_ui_fragment_entry_must_stay_inside_the_package() {
        for entry in ["../secret", "/etc/passwd", "C:/x.html", "CON", "a/aux.html", "a.", "x\\y.html"] {
            let body =
                format!("capabilities = [\"ui\"]\n[ui]\n[[ui.fragment]]\nslot = \"key-bar\"\nentry = {entry:?}\n");
            let err = Manifest::parse(&minimal(&body)).unwrap_err();
            assert!(matches!(err, ManifestError::Ui { .. }), "{entry}: {err:?}");
        }
    }

    #[test]
    fn a_manifest_over_the_size_cap_is_refused() {
        let text = format!("{}# {}\n", minimal(""), "x".repeat(MANIFEST_TEXT_MAX_BYTES));
        assert!(matches!(Manifest::parse(&text), Err(ManifestError::Syntax(_))));
    }

    #[test]
    fn omitted_capabilities_grants_none() {
        let m = Manifest::parse(&minimal("")).unwrap();
        assert!(m.effective_capabilities().is_empty());
        assert!(Capability::ALL.into_iter().all(|capability| !m.allows(capability)));
    }

    #[test]
    fn ui_section_parses_and_needs_the_ui_capability() {
        let ui =
            "[ui]\ntheme = \"t\"\nextends = \"default\"\n[[ui.fragment]]\nslot = \"key-bar\"\nentry = \"a.html\"\n";
        let ok = Manifest::parse(&minimal(&format!("capabilities = [\"ui\"]\n{ui}"))).unwrap();
        let section = ok.ui.expect("the section");
        assert_eq!((section.theme.as_deref(), section.extends.as_deref()), (Some("t"), Some("default")));
        assert_eq!(section.fragments, [UiFragmentSpec { slot: "key-bar".to_owned(), entry: "a.html".to_owned() }]);
        for caps in ["", "capabilities = []\n", "capabilities = [\"funds\"]\n"] {
            let err = Manifest::parse(&minimal(&format!("{caps}{ui}"))).unwrap_err();
            assert!(matches!(err, ManifestError::Ui { .. }), "{caps:?}");
        }
        assert!(matches!(
            Manifest::parse(&minimal("capabilities = [\"ui\"]\n[ui]\ntypo = 1")),
            Err(ManifestError::Syntax(_))
        ));
    }

    /// Every `examples/mods/*/mod.toml` of the repository parses, so the engine, the CLI and the website cannot drift.
    #[test]
    fn every_repo_mod_manifest_parses() {
        let root = std::path::Path::new("../../examples/mods");
        let mut seen = 0;
        for entry in std::fs::read_dir(root).expect("the examples/mods folder") {
            let path = entry.expect("an entry").path().join("mod.toml");
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            Manifest::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            seen += 1;
        }
        assert!(seen >= 1, "found only {seen} manifests");
    }

    #[test]
    fn optional_repository_and_license_parse_in_mod_toml() {
        let plain = Manifest::parse(&minimal("")).expect("plain manifest");
        assert_eq!(plain.repository, None);
        assert_eq!(plain.license, None);
        let with_meta = Manifest::parse(&minimal("repository = \"https://github.com/you/my_mod\"\nlicense = \"MIT\""))
            .expect("manifest with optional repository and license");
        assert_eq!(with_meta.repository.as_deref(), Some("https://github.com/you/my_mod"));
        assert_eq!(with_meta.license.as_deref(), Some("MIT"));
    }

    #[test]
    fn the_kind_is_required() {
        let text = minimal("").replace("kind = \"content\"\n", "");
        assert!(matches!(Manifest::parse(&text), Err(ManifestError::Syntax(_))));
        let text = minimal("").replace("content", "plugin");
        assert!(matches!(Manifest::parse(&text), Err(ManifestError::Syntax(_))));
    }

    #[test]
    fn a_bad_id_is_a_syntax_error() {
        let text = minimal("").replace("id = \"m\"", "id = \"Bad Id\"");
        assert!(matches!(Manifest::parse(&text), Err(ManifestError::Syntax(_))));
    }

    #[test]
    fn rejects_bad_versions_and_requirements() {
        let text = minimal("").replace("1.0.0", "one");
        assert!(matches!(Manifest::parse(&text), Err(ManifestError::InvalidVersion { .. })));
        let text = minimal("[dependencies]\nlib = \"not a req\"");
        assert!(matches!(Manifest::parse(&text), Err(ManifestError::InvalidRequirement { .. })));
    }

    #[test]
    fn an_api_line_that_is_not_served_is_reported_before_unknown_fields() {
        for required in ["0.1", "0.2", "0.3", "1.4", "2.0"] {
            let text = minimal("future_field = 1").replace("api = \"1.0\"", &format!("api = \"{required}\""));
            assert_eq!(
                Manifest::parse(&text),
                Err(ManifestError::ApiNotServed { required: required.to_owned(), served: SERVED.to_string() }),
                "{required}"
            );
        }
        // With a served line the unknown field is the error.
        assert!(matches!(Manifest::parse(&minimal("future_field = 1")), Err(ManifestError::Syntax(_))));
    }

    #[test]
    fn an_api_that_is_not_major_dot_minor_is_an_invalid_requirement() {
        for bad in ["0", "0.1.0", "^0.1", "0.", ".1", "a.b", "+0.1", "70000.1"] {
            let text = minimal("").replace("api = \"1.0\"", &format!("api = \"{bad}\""));
            assert!(
                matches!(Manifest::parse(&text), Err(ManifestError::InvalidRequirement { ref field, .. }) if field == "api"),
                "{bad}"
            );
        }
    }

    #[test]
    fn missing_required_fields_and_empty_name() {
        assert!(matches!(Manifest::parse("id = \"m\""), Err(ManifestError::Syntax(_))));
        let text = minimal("").replace("name = \"M\"", "name = \"  \"");
        assert_eq!(Manifest::parse(&text), Err(ManifestError::EmptyName));
        assert!(matches!(Manifest::parse("not toml ["), Err(ManifestError::Syntax(_))));
    }

    #[test]
    fn a_config_section_is_an_unknown_field() {
        let text = minimal("[[config]]\nkey = \"k\"\ntype = \"bool\"\ndefault = true");
        assert!(matches!(Manifest::parse(&text), Err(ManifestError::Syntax(_))));
    }

    #[test]
    fn rejects_self_references_and_contradictions() {
        let m = ModId::new("m").unwrap();
        for extra in
            ["conflicts = [\"m\"]", "[dependencies]\nm = \"1\"", "[load]\nafter = [\"m\"]", "[load]\nbefore = [\"m\"]"]
        {
            assert_eq!(Manifest::parse(&minimal(extra)), Err(ManifestError::SelfReference(m.clone())), "{extra}");
        }
        let text = minimal("conflicts = [\"z\"]\n[dependencies]\nz = \"1\"");
        assert_eq!(Manifest::parse(&text), Err(ManifestError::DependsAndConflicts(ModId::new("z").unwrap())));
    }

    #[test]
    fn sections_must_fit_the_kind() {
        let native = "[native]\nbuild = \"b1\"";
        let wasm = "[wasm]";
        let cases = [
            (with_kind("content", wasm), ModKind::Content, "wasm"),
            (with_kind("content", native), ModKind::Content, "native"),
            (with_kind("native", wasm), ModKind::Native, "wasm"),
            (with_kind("wasm", native), ModKind::Wasm, "native"),
            (with_kind("native", ""), ModKind::Native, "native"),
        ];
        for (text, kind, section) in cases {
            assert_eq!(Manifest::parse(&text), Err(ManifestError::KindSection { kind, section }), "{text}");
        }
        assert_eq!(Manifest::parse(&with_kind("native", native)).unwrap().native_build.as_deref(), Some("b1"));
        assert!(Manifest::parse(&with_kind("wasm", "")).is_ok(), "[wasm] is optional");
    }

    #[test]
    fn a_hash_must_be_64_lowercase_hex_digits() {
        for bad in ["abc", &"A".repeat(64), &"g".repeat(64)] {
            let text = with_kind("wasm", &format!("[wasm]\nsha256 = \"{bad}\""));
            assert!(
                matches!(Manifest::parse(&text), Err(ManifestError::InvalidRequirement { ref field, .. }) if field == "wasm.sha256"),
                "{bad}"
            );
        }
    }

    #[test]
    fn mixin_tables_are_kept_unread() {
        let top = with_kind("wasm", "[[mixin]]\nanything = 1");
        assert!(Manifest::parse(&top).is_ok());
        let native = with_kind("native", "[native]\nbuild = \"b\"\n[[native.mixin]]\nanything = 1");
        assert!(Manifest::parse(&native).is_ok());
    }

    #[test]
    fn conflicts_are_symmetric() {
        let a = Manifest::parse(&minimal("conflicts = [\"b\"]")).unwrap();
        let mut b = Manifest::parse(&minimal("")).unwrap();
        b.id = ModId::new("b").unwrap();
        assert!(a.conflicts_with(&b) && b.conflicts_with(&a));
    }

    #[test]
    fn capabilities_default_to_none_and_are_enforced_when_listed() {
        let open = Manifest::parse(&minimal("")).unwrap();
        assert!(open.effective_capabilities().is_empty());

        let listed = Manifest::parse(&minimal("capabilities = [\"render-hints\", \"funds\", \"funds\"]")).unwrap();
        assert_eq!(listed.capabilities, Some(vec![Capability::Funds, Capability::RenderHints]));
        assert_eq!(listed.effective_capabilities(), [Capability::Funds, Capability::RenderHints]);
        assert!(listed.allows(Capability::RenderHints) && !listed.allows(Capability::Traffic));

        let none = Manifest::parse(&minimal("capabilities = []")).unwrap();
        assert!(none.effective_capabilities().is_empty());
        assert!(matches!(Manifest::parse(&minimal("capabilities = [\"root\"]")), Err(ManifestError::Syntax(_))));
    }

    #[test]
    fn settings_are_read_in_file_order_with_their_kinds() {
        let text = minimal(
            r#"
            [settings.zeta]
            kind = "bool"
            default = true
            label = "Zeta"
            description = "Comes first in the file."

            [settings.alpha]
            kind = "int"
            default = 5
            min = 1
            max = 10

            [settings.mid]
            kind = "float"
            default = 1
            max = 2.5

            [settings.name]
            kind = "string"
            default = "x"

            [settings.style]
            kind = "choice"
            options = ["short", "long"]
            default = "long"

            [settings.index]
            kind = "choice"
            options = ["a", "b", "c"]
            default = 2
            "#,
        );
        let manifest = Manifest::parse(&text).unwrap();
        let keys: Vec<_> = manifest.settings.iter().map(|s| s.field.key.as_str()).collect();
        assert_eq!(keys, ["zeta", "alpha", "mid", "name", "style", "index"]);
        let kinds: Vec<_> = manifest.settings.iter().map(|s| s.field.kind.clone()).collect();
        assert_eq!(
            kinds,
            [
                FieldKind::Bool { default: true },
                FieldKind::Int { default: 5, min: 1, max: 10 },
                FieldKind::Float { default: 1.0, min: f64::MIN, max: 2.5 },
                FieldKind::Text { default: "x".to_owned(), max_len: crate::settings::declared::text_cap() },
                FieldKind::Choice { default: 1, options: vec!["short".to_owned(), "long".to_owned()] },
                FieldKind::Choice { default: 2, options: vec!["a".to_owned(), "b".to_owned(), "c".to_owned()] },
            ]
        );
        assert_eq!(manifest.settings[0].field.label, "Zeta");
        assert_eq!(manifest.settings[0].description.default, "Comes first in the file.");
        assert_eq!(manifest.settings_schema().fields.len(), 6);
    }

    /// Behaviour: a setting's `label` and `description` are either a plain string (the English text) or a table of
    /// texts by locale tag; the table's `en` text is the default the page falls back to (an `en-*` one without it,
    /// else the first tag in sorted order), and every other entry is a translation the page picks by the player's
    /// language. Why: Avenue-only; `mod.toml` is the one place a mod's settings are declared, so the launcher, the
    /// registry and the game's Mods tab all read their translations from it without running the mod's code.
    #[test]
    fn a_setting_label_and_description_may_be_localized() {
        let text = minimal(
            r#"
            [settings.interval]
            kind = "int"
            default = 10
            label = { en = "Interval", "pt-BR" = "Intervalo", de = "Abstand" }
            description = { "pt-BR" = "Minutos entre saves.", en = "Minutes between saves." }

            [settings.plain]
            kind = "bool"
            default = true
            label = "Plain"
            description = "Only English."

            [settings.no_english]
            kind = "bool"
            default = false
            label = { "pt-BR" = "Sem inglês", de = "Kein Englisch" }
            "#,
        );
        let manifest = Manifest::parse(&text).unwrap();
        let [interval, plain, no_english] = &manifest.settings[..] else { panic!("three settings") };
        assert_eq!(interval.field.label, "Interval", "the schema keeps the English label");
        assert_eq!(interval.label.get("pt-BR"), "Intervalo");
        assert_eq!(interval.label.get("pt"), "Intervalo", "the language alone finds its translation");
        assert_eq!(interval.label.get("de-AT"), "Abstand");
        assert_eq!(interval.label.get("fr"), "Interval", "no translation: English");
        assert_eq!(interval.description.get("pt-BR"), "Minutos entre saves.");
        assert_eq!(interval.description.get("es"), "Minutes between saves.");
        assert_eq!((plain.label.get("pt-BR"), plain.description.get("de")), ("Plain", "Only English."));
        assert_eq!(no_english.field.label, "Kein Englisch", "without en, the first tag in sorted order");
        assert_eq!(no_english.label.get("pt-BR"), "Sem inglês");
        assert!(no_english.description.default.is_empty(), "no description");
        let defs = manifest.setting_defs();
        assert_eq!(defs[0].label.get("pt-BR"), "Intervalo", "the declared settings carry the translations");
        assert_eq!(defs[0].description.as_ref().map(|d| d.get("pt-BR")), Some("Minutos entre saves."));
        assert_eq!(defs[2].description, None);
    }

    /// Behaviour: an empty locale table or a text that is not a string is a setting error naming the key. A bad
    /// locale tag or a label over the length the settings page shows reads, as an over-long plain label does, and
    /// is refused where the settings are shown (`validate_settings_schema` over `setting_defs`). Why: the same
    /// bounds a mod declaring its settings from code gets, checked in the one place the scanner reports them from.
    #[test]
    fn a_bad_localized_text_is_a_setting_error() {
        for extra in [
            "[settings.k]\nkind = \"bool\"\ndefault = true\nlabel = {}",
            "[settings.k]\nkind = \"bool\"\ndefault = true\nlabel = { en = 3 }",
        ] {
            let parsed = Manifest::parse(&minimal(extra));
            assert!(
                matches!(parsed, Err(ManifestError::Setting { ref key, .. }) if key == "k")
                    || matches!(parsed, Err(ManifestError::Syntax(_))),
                "{extra}: {parsed:?}"
            );
        }
        let long = "x".repeat(MAX_LABEL_CHARS_FOR_TESTS + 1);
        for extra in [
            "[settings.k]\nkind = \"bool\"\ndefault = true\nlabel = { en = \"K\", \"not a tag!\" = \"K\" }".to_owned(),
            format!("[settings.k]\nkind = \"bool\"\ndefault = true\nlabel = {{ en = \"{long}\" }}"),
        ] {
            let manifest = Manifest::parse(&minimal(&extra)).expect("it reads");
            assert!(crate::settings::validate_settings_schema(&manifest.setting_defs()).is_err(), "{extra}");
        }
    }

    const MAX_LABEL_CHARS_FOR_TESTS: usize = crate::settings::MAX_LABEL_CHARS;

    /// Behaviour: a string setting may declare `max_len`, its longest text in characters (not bytes); the field and
    /// the setting a launcher shows carry it, and one that declares none gets the cap of every text setting. Why:
    /// Avenue-only; a mod whose code cuts a text (the nam mod's version, 16 characters) declares the same limit in
    /// `mod.toml`, so the launcher, which reads only the manifest, accepts no longer text than the game keeps.
    #[test]
    fn a_string_setting_may_declare_max_len() {
        let text = minimal(
            "[settings.short]\nkind = \"string\"\ndefault = \"çãõé\"\nmax_len = 4\n\
             [settings.open]\nkind = \"string\"\ndefault = \"x\"\n",
        );
        let manifest = Manifest::parse(&text).expect("valid");
        let kinds: Vec<_> = manifest.settings.iter().map(|s| s.field.kind.clone()).collect();
        let cap = crate::settings::declared::text_cap();
        assert_eq!(
            kinds,
            [
                FieldKind::Text { default: "çãõé".to_owned(), max_len: 4 },
                FieldKind::Text { default: "x".to_owned(), max_len: cap },
            ]
        );
        let defs = manifest.setting_defs();
        assert_eq!(defs[0].kind, avenue_mod_api::SettingType::Text { default: "çãõé".to_owned(), max_len: 4 });
        let max = crate::settings::declared::MAX_TEXT_LEN;
        let at_cap = minimal(&format!("[settings.k]\nkind = \"string\"\ndefault = \"\"\nmax_len = {max}"));
        assert!(Manifest::parse(&at_cap).is_ok(), "max_len may be the cap itself");
    }

    /// Behaviour: `max_len` must be an integer of 1 up to the cap of every text setting, the default must fit in it
    /// (counted in characters), and it is only for string settings. Why: Avenue-only; the same rules a setting
    /// declared from code gets, so a manifest cannot promise a text the settings page refuses.
    #[test]
    fn a_bad_max_len_is_a_setting_error() {
        let over_cap = crate::settings::declared::MAX_TEXT_LEN + 1;
        let bad = [
            "[settings.k]\nkind = \"string\"\ndefault = \"\"\nmax_len = 0".to_owned(),
            "[settings.k]\nkind = \"string\"\ndefault = \"\"\nmax_len = -1".to_owned(),
            format!("[settings.k]\nkind = \"string\"\ndefault = \"\"\nmax_len = {over_cap}"),
            "[settings.k]\nkind = \"string\"\ndefault = \"\"\nmax_len = 1.5".to_owned(),
            "[settings.k]\nkind = \"string\"\ndefault = \"\"\nmax_len = \"16\"".to_owned(),
            "[settings.k]\nkind = \"string\"\ndefault = \"çãõ\"\nmax_len = 2".to_owned(),
            "[settings.k]\nkind = \"bool\"\ndefault = true\nmax_len = 4".to_owned(),
            "[settings.k]\nkind = \"int\"\ndefault = 1\nmax_len = 4".to_owned(),
            "[settings.k]\nkind = \"choice\"\noptions = [\"a\"]\ndefault = \"a\"\nmax_len = 4".to_owned(),
        ];
        for extra in bad {
            assert!(matches!(Manifest::parse(&minimal(&extra)), Err(ManifestError::Setting { .. })), "{extra}");
        }
    }

    #[test]
    fn a_bad_setting_is_a_setting_error() {
        let bad = [
            "[settings.k]\nkind = \"bool\"\ndefault = 1",
            "[settings.k]\nkind = \"int\"\ndefault = 20\nmin = 1\nmax = 10",
            "[settings.k]\nkind = \"int\"\ndefault = 1.5",
            "[settings.k]\nkind = \"int\"\ndefault = 1\nmin = 5\nmax = 1",
            "[settings.k]\nkind = \"float\"\ndefault = nan",
            "[settings.k]\nkind = \"string\"\ndefault = 3",
            "[settings.k]\nkind = \"choice\"\noptions = [\"a\"]\ndefault = \"b\"",
            "[settings.k]\nkind = \"choice\"\noptions = []\ndefault = 0",
            "[settings.k]\nkind = \"choice\"\noptions = [\"a\"]\ndefault = -1",
            "[settings.k]\nkind = \"bool\"\ndefault = true\nmin = 0",
            "[settings.k]\nkind = \"int\"\ndefault = 1\noptions = [\"a\"]",
            "[settings.Bad]\nkind = \"bool\"\ndefault = true",
        ];
        for extra in bad {
            assert!(matches!(Manifest::parse(&minimal(extra)), Err(ManifestError::Setting { .. })), "{extra}");
        }
        for syntax in [
            "[settings.k]\nkind = \"colour\"\ndefault = 1",
            "[settings.k]\nkind = \"bool\"",
            "[settings.k]\nkind = \"bool\"\ndefault = true\ntypo = 1",
        ] {
            assert!(matches!(Manifest::parse(&minimal(syntax)), Err(ManifestError::Syntax(_))), "{syntax}");
        }
    }

    /// A listed set is exact.
    #[test]
    fn the_new_capabilities_parse_by_their_kebab_names() {
        let text = minimal(
            "capabilities = [\"camera\", \"shaders\", \"sim-read\", \"sim-write\", \"terrain\", \"lots\", \"networks\", \"disasters\", \"audio\", \"ui\", \"input\"]",
        );
        let listed = Manifest::parse(&text).unwrap();
        assert_eq!(listed.capabilities.as_deref(), Some(&Capability::ALL[4..15]));
        assert!(!listed.allows(Capability::Funds));
        for capability in Capability::ALL {
            let text = minimal(&format!("capabilities = [\"{capability}\"]"));
            assert_eq!(Manifest::parse(&text).unwrap().capabilities, Some(vec![capability]), "{capability}");
        }
        assert!(matches!(Manifest::parse(&minimal("capabilities = [\"sim_read\"]")), Err(ManifestError::Syntax(_))));
    }

    #[test]
    fn shader_entries_are_read_in_file_order() {
        let text = minimal(
            "capabilities = [\"shaders\"]\n[[shader]]\nslot = \"water\"\nfile = \"shaders/water.wgsl\"\n[[shader]]\nslot = \"post\"\nfile = \"post.wgsl\"\n",
        );
        let manifest = Manifest::parse(&text).unwrap();
        assert_eq!(
            manifest.shaders,
            [
                Shader { slot: ShaderSlot::Water, file: "shaders/water.wgsl".to_owned() },
                Shader { slot: ShaderSlot::Post, file: "post.wgsl".to_owned() },
            ]
        );
        for slot in ShaderSlot::ALL {
            let text =
                minimal(&format!("capabilities = [\"shaders\"]\n[[shader]]\nslot = \"{slot}\"\nfile = \"a.wgsl\""));
            assert_eq!(Manifest::parse(&text).unwrap().shaders[0].slot, slot, "{slot}");
        }
        assert!(Manifest::parse(&minimal("")).unwrap().shaders.is_empty());
    }

    #[test]
    fn a_shader_path_that_could_leave_the_package_is_refused() {
        for file in [
            "../evil.wgsl",
            "shaders/../../evil.wgsl",
            "shaders/..",
            "/etc/passwd",
            "C:/evil.wgsl",
            "shaders\\evil.wgsl",
            "",
            "shaders//water.wgsl",
            "./water.wgsl",
        ] {
            let text = minimal(&format!("capabilities = [\"shaders\"]\n[[shader]]\nslot = \"water\"\nfile = {file:?}"));
            assert!(
                matches!(Manifest::parse(&text), Err(ManifestError::Shader { file: ref got, .. }) if got == file),
                "{file:?}"
            );
        }
    }

    #[test]
    fn a_bad_shader_entry_is_refused() {
        let unknown = minimal("[[shader]]\nslot = \"bloom\"\nfile = \"a.wgsl\"");
        assert!(matches!(Manifest::parse(&unknown), Err(ManifestError::Syntax(_))), "unknown slot");
        let typo = minimal("[[shader]]\nslot = \"fog\"\nfile = \"a.wgsl\"\nstage = 1");
        assert!(matches!(Manifest::parse(&typo), Err(ManifestError::Syntax(_))), "unknown field");
        let twice =
            minimal("[[shader]]\nslot = \"fog\"\nfile = \"a.wgsl\"\n[[shader]]\nslot = \"fog\"\nfile = \"b.wgsl\"");
        assert!(matches!(Manifest::parse(&twice), Err(ManifestError::Shader { .. })), "one file per slot");
        let without = minimal("capabilities = [\"funds\"]\n[[shader]]\nslot = \"fog\"\nfile = \"a.wgsl\"");
        assert!(matches!(Manifest::parse(&without), Err(ManifestError::Shader { .. })), "needs the capability");
    }

    #[test]
    fn only_the_one_api_line_is_served() {
        assert_eq!(Manifest::parse(&minimal("")).unwrap().api, ApiLine::new(1, 0));
        assert_eq!(
            Manifest::parse(&minimal("").replace("api = \"1.0\"", "api = \"1.3\"")).unwrap().api,
            avenue_mod_api::API
        );
        assert_eq!(Manifest::parse(&minimal("").replace("api = \"1.0\"", "api = \"1.2\"")).unwrap().api.minor, 2);
        assert_eq!(SERVED, avenue_mod_api::API);
        for old in ["0.1", "0.2", "1.4", "2.0"] {
            let text = minimal("").replace("api = \"1.0\"", &format!("api = \"{old}\""));
            assert!(matches!(Manifest::parse(&text), Err(ManifestError::ApiNotServed { .. })), "{old}");
        }
    }

    /// Behaviour: a game serving API 1.1 reads a manifest written for 1.0, and keeps the line the manifest says.
    /// Why: a minor release only appends, so a mod built against an older minor still finds what it was built
    /// against; refusing it would break every published mod at the first additive release.
    #[test]
    fn manifest_of_older_minor_is_accepted() {
        let manifest = Manifest::parse_served(&minimal(""), ApiLine::new(1, 1)).expect("1.0 runs on a 1.1 game");
        assert_eq!(manifest.api, ApiLine::new(1, 0));
    }

    /// Behaviour: a manifest for a newer minor than the game serves is refused, naming both lines.
    /// Why: the mod may rely on hooks, queries or commands this game does not have.
    #[test]
    fn manifest_of_newer_minor_is_refused() {
        let text = minimal("").replace("api = \"1.0\"", "api = \"1.2\"");
        assert_eq!(
            Manifest::parse_served(&text, ApiLine::new(1, 1)),
            Err(ManifestError::ApiNotServed { required: "1.2".to_owned(), served: "1.1".to_owned() })
        );
    }

    /// Behaviour: a manifest for another major is refused, older or newer.
    /// Why: a major release may remove or renumber what the other major's mods rely on.
    #[test]
    fn manifest_of_other_major_is_refused() {
        for other in ["0.9", "2.0", "2.1"] {
            let text = minimal("").replace("api = \"1.0\"", &format!("api = \"{other}\""));
            assert!(
                matches!(Manifest::parse_served(&text, ApiLine::new(1, 1)), Err(ManifestError::ApiNotServed { .. })),
                "{other}"
            );
        }
    }

    /// `minimal(extra)` written for API 1.1 and read by a game serving 1.1.
    fn parse_1_1(extra: &str) -> Result<Manifest, ManifestError> {
        Manifest::parse_served(&minimal(extra).replace("api = \"1.0\"", "api = \"1.1\""), ApiLine::new(1, 1))
    }

    /// Behaviour: from API 1.1 a setting may name its `group` and say `requires_restart`; both reach the declared
    /// settings the page is built from (the group as its heading, the id until a locale file labels it).
    /// Why: Avenue-only; a mod with many settings lists them under headings and marks the ones read only at start,
    /// without declaring them again from code.
    #[test]
    fn manifest_group_and_restart_reach_the_schema() {
        let manifest = parse_1_1(
            "[settings.n1]\nkind = \"bool\"\ndefault = true\ngroup = \"core\"\nrequires_restart = true\n\
             [settings.n2]\nkind = \"bool\"\ndefault = false\n",
        )
        .expect("valid");
        let [n1, n2] = &manifest.settings[..] else { panic!("two settings") };
        assert_eq!((n1.group.as_deref(), n1.requires_restart), (Some("core"), true));
        assert_eq!((n2.group.as_deref(), n2.requires_restart), (None, false));
        let defs = manifest.setting_defs();
        assert_eq!(defs[0].group.as_ref().map(|group| group.default.as_str()), Some("core"));
        assert!(defs[0].requires_restart);
        assert_eq!((defs[1].group.as_ref(), defs[1].requires_restart), (None, false));
        assert_eq!(manifest.groups.keys().map(String::as_str).collect::<Vec<_>>(), ["core"]);
    }

    /// Behaviour: from API 1.1 `order` places a setting on the page: ascending, ties in the file's order, no `order`
    /// counting as 0. Why: Avenue-only; a mod can group related settings without reordering its file.
    #[test]
    fn settings_are_sorted_by_order_then_file_position() {
        let manifest = parse_1_1(
            "[settings.c]\nkind = \"bool\"\ndefault = true\norder = 5\n\
             [settings.a]\nkind = \"bool\"\ndefault = true\n\
             [settings.b]\nkind = \"bool\"\ndefault = true\norder = -1\n\
             [settings.d]\nkind = \"bool\"\ndefault = true\n",
        )
        .expect("valid");
        let keys: Vec<_> = manifest.settings.iter().map(|s| s.field.key.as_str()).collect();
        assert_eq!(keys, ["b", "a", "d", "c"]);
        assert_eq!(manifest.settings.iter().map(|s| s.order).collect::<Vec<_>>(), [-1, 0, 0, 5]);
    }

    /// Behaviour: a key added in API 1.1 in a manifest that says `api = "1.0"` is refused, naming the key and the
    /// line that brought it. Why: a 1.0 game would refuse the unknown key with a bare syntax error; this tells the
    /// author to raise `api`.
    #[test]
    fn manifest_key_newer_than_its_api_is_refused() {
        for (line, key) in [
            ("group = \"core\"", "settings.k.group"),
            ("requires_restart = true", "settings.k.requires_restart"),
            ("order = 2", "settings.k.order"),
        ] {
            let text = minimal(&format!("[settings.k]\nkind = \"bool\"\ndefault = true\n{line}\n"));
            assert_eq!(
                Manifest::parse_served(&text, ApiLine::new(1, 1)),
                Err(ManifestError::KeyNeedsApi { key: key.to_owned(), since: "1.1".to_owned() }),
                "{line}"
            );
        }
    }

    /// Behaviour: from API 1.1 a content mod may list only the capabilities its declarative tables use (`shaders`,
    /// `ui`, `resources`, `networks`); one that only code can use, such as `input`, is refused, naming it. A 1.0
    /// manifest keeps parsing as before. Why: Avenue-only; a content mod has no code, so such a capability would only
    /// mislead the player reading the mod's permissions, and published 1.0 mods must not break in a minor release.
    #[test]
    fn content_mod_with_input_capability_is_refused() {
        let refused = parse_1_1("capabilities = [\"ui\", \"input\"]");
        assert_eq!(refused, Err(ManifestError::CapabilityNeedsCode { capability: Capability::Input }));
        for code in Capability::ALL.into_iter().filter(|c| !Capability::DECLARATIVE.contains(c)) {
            let refused = parse_1_1(&format!("capabilities = [\"{code}\"]"));
            assert_eq!(refused, Err(ManifestError::CapabilityNeedsCode { capability: code }), "{code}");
            let wasm = Manifest::parse_served(
                &with_kind("wasm", &format!("capabilities = [\"{code}\"]")).replace("api = \"1.0\"", "api = \"1.1\""),
                ApiLine::new(1, 1),
            );
            assert!(wasm.is_ok(), "{code} is fine for a mod with code");
        }
        let declarative = parse_1_1("capabilities = [\"shaders\", \"ui\", \"resources\", \"networks\"]");
        assert!(declarative.is_ok(), "{declarative:?}");
        let old = Manifest::parse_served(&minimal("capabilities = [\"input\"]"), ApiLine::new(1, 1));
        assert!(old.is_ok(), "a 1.0 content mod keeps parsing");
    }

    /// Behaviour: a group id is a setting key's characters; anything else is a setting error.
    #[test]
    fn a_bad_group_id_is_a_setting_error() {
        for bad in ["\"\"", "\"Core\"", "\"a b\"", "3"] {
            let error = parse_1_1(&format!("[settings.k]\nkind = \"bool\"\ndefault = true\ngroup = {bad}\n"));
            assert!(
                matches!(error, Err(ManifestError::Setting { ref key, .. }) if key == "k")
                    || matches!(error, Err(ManifestError::Syntax(_))),
                "{bad}: {error:?}"
            );
        }
    }

    /// Behaviour: the refusal tells the author what to do: rebuild against the served major, or update the game.
    #[test]
    fn the_api_refusal_says_what_to_do() {
        let message = ManifestError::ApiNotServed { required: "1.2".to_owned(), served: "1.1".to_owned() }.to_string();
        assert!(message.contains("1.2") && message.contains("1.1"), "{message}");
        assert!(message.contains("rebuild against mod-api 1.x or update Avenue"), "{message}");
    }

    #[test]
    fn the_world_capabilities_parse_with_either_spelling() {
        let text = "capabilities = [\"cheats\", \"world_write\", \"audio\", \"resources\", \"export\"]";
        let manifest = Manifest::parse(&minimal(text)).unwrap();
        assert!(manifest.allows(Capability::WorldWrite), "the underscore spelling is read");
        assert_eq!(manifest.effective_capabilities().len(), 5);
    }

    #[test]
    fn the_resources_table_needs_its_capability() {
        let ok = Manifest::parse(&minimal("capabilities = [\"resources\"]\n[resources]\npatches = true")).unwrap();
        assert!(ok.resources.patches);
        assert!(!Manifest::parse(&minimal("")).unwrap().resources.patches);
        let bad = minimal("[resources]\npatches = true");
        assert!(matches!(Manifest::parse(&bad), Err(ManifestError::InvalidRequirement { .. })), "{bad}");
        let typo = minimal("capabilities = [\"resources\"]\n[resources]\npatch = true");
        assert!(matches!(Manifest::parse(&typo), Err(ManifestError::Syntax(_))));
    }

    #[test]
    fn a_network_policy_parses_and_is_checked() {
        let full = "capabilities = [\"networks\"]\n[network_policy]\ndiagonal_streets = true\n\
             autoconnect = [\"street\"]\ntunnels = [\"rail\"]\nferry_clearance = 12.0\n\
             region_map_networks = [\"ground-highway\"]\nlot_road_access = [\"one-way-road\"]\n\
             transit_pairs = [[\"rail\", \"light-rail\"]]\nparallel_bridges = true\nflex_pieces = true\n\
             [network_policy.slope_limits]\nroad = 0.5";
        let policy = Manifest::parse(&minimal(full)).unwrap().network_policy.expect("the table");
        assert!(policy.diagonal_streets && policy.parallel_bridges && policy.flex_pieces);
        assert_eq!(policy.lot_road_access, [Network(avenue_mod_api::NetworkKind::OneWayRoad)]);
        assert_eq!(policy.slope_limit(avenue_mod_api::NetworkKind::Road), Some(0.5));
        assert_eq!(policy.slope_limit(avenue_mod_api::NetworkKind::Rail), None);
        let with = |line: &str| minimal(&format!("capabilities = [\"networks\"]\n[network_policy]\n{line}"));
        for bad in ["ferry_clearance = -1.0", "slope_limits = { canal = 1.0 }", "slope_limits = { road = 0.0 }"] {
            let error = Manifest::parse(&with(bad));
            assert!(matches!(error, Err(ManifestError::InvalidRequirement { .. })), "{bad}: {error:?}");
        }
        for bad in ["autoconnect = [\"canal\"]", "typo = true"] {
            assert!(matches!(Manifest::parse(&with(bad)), Err(ManifestError::Syntax(_))), "{bad}");
        }
        let no_capability = minimal("[network_policy]\ndiagonal_streets = true");
        assert!(matches!(Manifest::parse(&no_capability), Err(ManifestError::InvalidRequirement { .. })));
    }

    #[test]
    fn the_trust_key_is_the_id_and_the_version() {
        let m = Manifest::parse(&minimal("")).unwrap();
        assert_eq!(m.trust_key(), "m@1.0.0");
    }

    /// The dependency of the pin tests: a mod with one setting of each kind.
    fn pinned_dependency() -> Manifest {
        let text = minimal(concat!(
            "[settings.fix]\nkind = \"bool\"\ndefault = false\n",
            "[settings.count]\nkind = \"int\"\ndefault = 1\nmin = 0\nmax = 5\n",
            "[settings.style]\nkind = \"choice\"\noptions = [\"plain\", \"fancy\"]\ndefault = \"plain\"\n",
        ))
        .replace("id = \"m\"", "id = \"fixes\"");
        Manifest::parse(&text).unwrap()
    }

    fn dependency_with(settings: &str) -> Dependency {
        let text = minimal(&format!("[dependencies.fixes]\nversion = \"^1\"\nsettings = {{ {settings} }}"));
        Manifest::parse(&text).unwrap().dependencies.remove(0)
    }

    /// Behaviour: `[dependencies.<id>]` may be a table with `version` and `settings`; the string form still parses,
    /// with no pins. Why: a mod needs a dependency's settings set a certain way (a mod can need `dep_a`' fixes on);
    /// Avenue-only, the original game has no mods.
    #[test]
    fn a_dependency_table_carries_a_version_and_pinned_settings() {
        let text = minimal(
            "[dependencies]\nlib = \"^1.2\"\n[dependencies.fixes]\nversion = \"^0.1\"\nsettings = { fix = true }",
        );
        let manifest = Manifest::parse(&text).unwrap();
        let lib = manifest.dependencies.iter().find(|d| d.id.as_str() == "lib").unwrap();
        assert!(lib.version.matches(&Version::new(1, 3, 0)) && lib.settings.is_empty());
        let fixes = manifest.dependencies.iter().find(|d| d.id.as_str() == "fixes").unwrap();
        assert!(fixes.version.matches(&Version::new(0, 1, 4)) && !fixes.version.matches(&Version::new(0, 2, 0)));
        assert_eq!(fixes.settings.get("fix"), Some(&toml::Value::Boolean(true)));
    }

    /// Behaviour: `optional = true` marks a dependency the mod can do without (false by default, and for the string
    /// form); `config = { ... }`, also written as its own `[dependencies.<id>.config]` table, is the same pin table
    /// as `settings`. Why: Avenue-only; a mod may use a library when it is there without needing it, and creators
    /// write a dependency's static configuration under either name (the launcher reads both the same way).
    #[test]
    fn a_dependency_may_be_optional_and_carry_its_config() {
        let text = minimal(
            "[dependencies]\nlib = \"^1\"\n[dependencies.extra]\nversion = \"^2\"\noptional = true\n\
             config = { speed = 3 }\n[dependencies.fixes]\nversion = \"^0.1\"\n[dependencies.fixes.config]\nfix = true",
        );
        let manifest = Manifest::parse(&text).unwrap();
        let get = |id: &str| manifest.dependencies.iter().find(|d| d.id.as_str() == id).unwrap();
        assert!(!get("lib").optional && get("lib").settings.is_empty());
        assert!(get("extra").optional);
        assert_eq!(get("extra").settings.get("speed"), Some(&toml::Value::Integer(3)));
        assert!(!get("fixes").optional, "optional is false unless written");
        assert_eq!(get("fixes").settings.get("fix"), Some(&toml::Value::Boolean(true)));
    }

    /// Behaviour: a dependency table without `version`, with another field, with `settings` that is not a table, or a
    /// dependency that is neither a string nor a table, is a manifest error naming the dependency. Why: a typo in a pin
    /// must not load the mod with the dependency set another way than its author meant.
    #[test]
    fn a_bad_dependency_table_is_a_manifest_error() {
        for extra in [
            "[dependencies.fixes]\nsettings = { fix = true }",
            "[dependencies.fixes]\nversion = \"1\"\nrequired = true",
            "[dependencies.fixes]\nversion = \"1\"\noptional = \"yes\"",
            "[dependencies.fixes]\nversion = \"1\"\nsettings = { fix = true }\nconfig = { fix = true }",
            "[dependencies.fixes]\nversion = \"1\"\nconfig = 3",
            "[dependencies.fixes]\nversion = \"1\"\nsettings = 3",
            "[dependencies.fixes]\nversion = 1",
            "[dependencies]\nfixes = 1",
        ] {
            assert!(
                matches!(Manifest::parse(&minimal(extra)), Err(ManifestError::Dependency { ref id, .. }) if id.as_str() == "fixes"),
                "{extra}"
            );
        }
        let text = minimal("[dependencies.fixes]\nversion = \"not a req\"");
        assert!(matches!(Manifest::parse(&text), Err(ManifestError::InvalidRequirement { .. })));
    }

    /// Behaviour: the pins are checked against what the dependency's manifest declares: a declared key with a value of
    /// its kind, in range, or one of a choice's options (held as the option's index, as the settings file is read).
    /// Why: rule 3 of the pins; the value a dependency reads must be one its own page could have set.
    #[test]
    fn pins_that_fit_the_dependency_read_as_its_values() {
        let pins = dependency_with("fix = true, count = 5, style = \"fancy\"").pinned_values(&pinned_dependency());
        let expected = BTreeMap::from([
            ("count".to_owned(), SettingValue::Int(5)),
            ("fix".to_owned(), SettingValue::Bool(true)),
            ("style".to_owned(), SettingValue::Int(1)),
        ]);
        assert_eq!(pins, Ok(expected));
    }

    /// Behaviour: a pinned key the dependency does not declare, a value of another kind, one out of the range or a
    /// choice that is not an option is a `ManifestError::Pin` naming the dependency and the key. Why: rule 3 of the
    /// pins; a pin the dependency cannot read is the dependent's manifest error, not a silent default.
    #[test]
    fn pins_that_do_not_fit_the_dependency_are_manifest_errors() {
        for (settings, key) in [
            ("ghost = true", "ghost"),
            ("fix = 1", "fix"),
            ("count = 6", "count"),
            ("count = true", "count"),
            ("style = \"gaudy\"", "style"),
        ] {
            let error = dependency_with(settings).pinned_values(&pinned_dependency());
            assert!(
                matches!(error, Err(ManifestError::Pin { ref dep, key: ref got, .. }) if dep.as_str() == "fixes" && got == key),
                "{settings}: {error:?}"
            );
        }
    }

    /// Behaviour: `[runtime] deterministic` is "run" (the default) or "skip"; any other word is refused. Why: a mod
    /// whose effects are cosmetic says "skip" so deterministic replays and scenarios run as if it were absent.
    #[test]
    fn runtime_deterministic_is_run_or_skip() {
        assert_eq!(parse_1_1("").expect("valid").deterministic, DeterministicMode::Run, "the default");
        let run = parse_1_1("[runtime]\ndeterministic = \"run\"\n").expect("valid");
        assert_eq!(run.deterministic, DeterministicMode::Run);
        let skip = parse_1_1("[runtime]\ndeterministic = \"skip\"\n").expect("valid");
        assert_eq!(skip.deterministic, DeterministicMode::Skip);
        assert!(matches!(parse_1_1("[runtime]\ndeterministic = \"maybe\"\n"), Err(ManifestError::Syntax(_))));
        assert!(matches!(parse_1_1("[runtime]\nbogus = 1\n"), Err(ManifestError::Syntax(_))));
    }

    /// Behaviour: `[decide] pure` lists decision sites by name, stored as their set; an unknown name is refused,
    /// naming it. Why: the engine may memoise a pure site's answers, so a misspelt site must not pass silently.
    #[test]
    fn decide_pure_names_decision_sites() {
        use avenue_mod_api::{DecisionSet, DecisionSite};
        assert_eq!(parse_1_1("").expect("valid").pure_decisions, DecisionSet::EMPTY);
        let manifest =
            parse_1_1("[decide]\npure = [\"growth_replace_occupied\", \"port_stage_swap\", \"cursor_type\"]\n")
                .expect("valid");
        let expected = DecisionSet::EMPTY
            .with(DecisionSite::GrowthReplaceOccupied)
            .with(DecisionSite::PortStageSwap)
            .with(DecisionSite::CursorType);
        assert_eq!(manifest.pure_decisions, expected);
        for site in DecisionSite::ALL {
            let one = parse_1_1(&format!("[decide]\npure = [\"{}\"]\n", decision_site_name(site))).expect("valid");
            assert_eq!(one.pure_decisions, DecisionSet::EMPTY.with(site), "{site:?}");
        }
        let error = parse_1_1("[decide]\npure = [\"growth_replace\"]\n");
        assert!(
            matches!(&error, Err(ManifestError::InvalidRequirement { field, value, .. }) if field == "decide.pure" && value == "growth_replace"),
            "{error:?}"
        );
    }

    /// Behaviour: `[jobs] class = "long"` gives a wasm mod long jobs with `memory_mb` (1 to 2,048, default 256) and
    /// `minutes` (1 to 60, default 10); a bound out of range, another class or a mod with no code is refused. Why: a
    /// long job runs off the tick with its own limits, which the engine caps.
    #[test]
    fn jobs_long_class_has_capped_limits() {
        let wasm = |extra: &str| {
            Manifest::parse_served(
                &with_kind("wasm", extra).replace("api = \"1.0\"", "api = \"1.1\""),
                ApiLine::new(1, 1),
            )
        };
        assert_eq!(wasm("").expect("valid").long_jobs, None);
        let defaults = wasm("[jobs]\nclass = \"long\"\n").expect("valid");
        assert_eq!(defaults.long_jobs, Some(LongJobs { memory_mb: 256, minutes: 10 }));
        let edges = wasm("[jobs]\nclass = \"long\"\nmemory_mb = 2048\nminutes = 60\n").expect("valid");
        assert_eq!(
            edges.long_jobs,
            Some(LongJobs { memory_mb: LONG_JOB_MEMORY_MB_MAX, minutes: LONG_JOB_MINUTES_MAX })
        );
        let low = wasm("[jobs]\nclass = \"long\"\nmemory_mb = 1\nminutes = 1\n").expect("valid");
        assert_eq!(low.long_jobs, Some(LongJobs { memory_mb: 1, minutes: 1 }));
        for bad in ["memory_mb = 2049", "memory_mb = 0", "minutes = 61", "minutes = 0"] {
            let error = wasm(&format!("[jobs]\nclass = \"long\"\n{bad}\n"));
            assert!(matches!(error, Err(ManifestError::InvalidRequirement { .. })), "{bad}: {error:?}");
        }
        assert!(matches!(wasm("[jobs]\nclass = \"short\"\n"), Err(ManifestError::Syntax(_))));
        assert!(matches!(wasm("[jobs]\nmemory_mb = 64\n"), Err(ManifestError::Syntax(_))), "the class is required");
        assert!(
            matches!(parse_1_1("[jobs]\nclass = \"long\"\n"), Err(ManifestError::KindSection { section: "jobs", .. })),
            "a content mod has no code to run"
        );
    }

    /// Behaviour: `breaks_original_saves` takes `true`, `false` or "beyond-original-size"; the string form breaks
    /// only the saves of cities larger than the original game's, and any other word is refused. Why: a mod that
    /// only unlocks bigger cities (Giant City) must not stamp the saves of original-sized ones.
    #[test]
    fn breaks_original_saves_has_a_beyond_original_size_form() {
        let beyond = parse_1_1("[compatibility]\nbreaks_original_saves = \"beyond-original-size\"\n").expect("valid");
        assert!(beyond.compatibility.breaks_original_saves, "it does break some saves");
        assert!(beyond.compatibility.only_beyond_original_size);
        let always = parse_1_1("[compatibility]\nbreaks_original_saves = true\n").expect("valid");
        assert!(always.compatibility.breaks_original_saves && !always.compatibility.only_beyond_original_size);
        let never = parse_1_1("[compatibility]\nbreaks_original_saves = false\n").expect("valid");
        assert!(!never.compatibility.breaks_original_saves && !never.compatibility.only_beyond_original_size);
        assert!(matches!(
            parse_1_1("[compatibility]\nbreaks_original_saves = \"sometimes\"\n"),
            Err(ManifestError::Syntax(_))
        ));
    }

    /// Behaviour: the 1.1 keys (`[runtime]`, `[decide]`, `[jobs]` and the string form of `breaks_original_saves`)
    /// in a manifest that says `api = "1.0"` are refused, naming the key. Why: a 1.0 game would reject them with a
    /// bare syntax error; the author is told which line brought the key.
    #[test]
    fn the_1_1_tables_need_api_1_1() {
        for (extra, key) in [
            ("[runtime]\ndeterministic = \"skip\"\n", "runtime"),
            ("[decide]\npure = [\"cursor_type\"]\n", "decide"),
            ("[jobs]\nclass = \"long\"\n", "jobs"),
            (
                "[compatibility]\nbreaks_original_saves = \"beyond-original-size\"\n",
                "compatibility.breaks_original_saves",
            ),
        ] {
            let text = with_kind("wasm", extra);
            assert_eq!(
                Manifest::parse_served(&text, ApiLine::new(1, 1)),
                Err(ManifestError::KeyNeedsApi { key: key.to_owned(), since: "1.1".to_owned() }),
                "{extra}"
            );
        }
    }

    fn wasm_1_3(extra: &str) -> Result<Manifest, ManifestError> {
        Manifest::parse(&with_kind("wasm", extra).replace("api = \"1.0\"", "api = \"1.3\""))
    }

    const ROUTER: &str = "[[providers]]\nname = \"metro_router\"\nreplaces = \"traffic.routes@1\"\n";

    /// Behaviour: an API 1.3 manifest may declare `[[providers]]`: each names the module's system and the slot with
    /// its major it replaces; the slot's grant `replace-traffic-routes` is listed apart from `traffic`.
    /// Why: contract section 3; a replacement is opted into explicitly and granted separately from observation.
    #[test]
    fn a_provider_with_its_grant_parses() {
        let manifest = wasm_1_3(&format!("capabilities = [\"traffic\", \"replace-traffic-routes\"]\n{ROUTER}"))
            .expect("a provider with its grant parses");
        assert_eq!(
            manifest.providers,
            [Provider { name: "metro_router".to_owned(), replaces: "traffic.routes@1".to_owned() }]
        );
        assert!(manifest.allows(Capability::ReplaceTrafficRoutes) && manifest.allows(Capability::Traffic));
        assert_eq!(Capability::replacement_grant("traffic.routes@1"), Some(Capability::ReplaceTrafficRoutes));
        assert_eq!(Capability::replacement_grant("traffic.routes"), Some(Capability::ReplaceTrafficRoutes));
        assert_eq!(Capability::replacement_grant("traffic@1"), None, "no grant exists for another slot");
        assert!(wasm_1_3("").expect("no providers").providers.is_empty());
    }

    /// Behaviour: a provider of `economy.demand@1` parses with its grant `replace-economy-demand`, which is the slot's
    /// replacement grant; `sim-read` and `sim-write` do not grant it, and it grants neither of them nor the route slot.
    /// Why: replacing the demand model changes the city's growth, so it is opted into apart from reading or writing
    /// the simulation.
    #[test]
    fn the_demand_slot_grant_parses_apart_from_sim_access() {
        let housing = wasm_1_3(
            "capabilities = [\"replace-economy-demand\"]\n[[providers]]\nname = \"housing\"\nreplaces = \
             \"economy.demand@1\"\n",
        )
        .expect("a demand provider with its grant parses");
        assert_eq!(
            housing.providers,
            [Provider { name: "housing".to_owned(), replaces: "economy.demand@1".to_owned() }]
        );
        assert!(housing.allows(Capability::ReplaceEconomyDemand));
        assert!(!housing.allows(Capability::SimRead) && !housing.allows(Capability::SimWrite));
        assert!(!housing.allows(Capability::ReplaceTrafficRoutes));
        assert_eq!(Capability::replacement_grant("economy.demand@1"), Some(Capability::ReplaceEconomyDemand));
        let sim = wasm_1_3("capabilities = [\"sim-read\", \"sim-write\"]\n").expect("sim access parses");
        assert!(!sim.allows(Capability::ReplaceEconomyDemand));
        let ungranted = wasm_1_3(
            "capabilities = [\"sim-write\"]\n[[providers]]\nname = \"housing\"\nreplaces = \"economy.demand@1\"\n",
        );
        assert!(ungranted.is_err(), "a demand provider without its grant is refused: {ungranted:?}");
        assert_eq!(Capability::ALL.len(), 24);
    }

    /// Behaviour: `transform-traffic-costs` parses as its own grant, apart from `traffic` in both directions, and is
    /// never the replacement grant of a slot.
    /// Why: a cost transform changes which routes win, so it must not ride on passive traffic observation, and it
    /// grants no slot.
    #[test]
    fn the_cost_transform_grant_is_apart_from_traffic() {
        let pricing = wasm_1_3("capabilities = [\"transform-traffic-costs\"]\n").expect("the grant parses");
        assert!(pricing.allows(Capability::TransformTrafficCosts) && !pricing.allows(Capability::Traffic));
        let observer = wasm_1_3("capabilities = [\"traffic\"]\n").expect("traffic parses");
        assert!(observer.allows(Capability::Traffic) && !observer.allows(Capability::TransformTrafficCosts));
        assert_eq!(Capability::TransformTrafficCosts.name(), "transform-traffic-costs");
        assert_eq!(Capability::replacement_grant("traffic.costs@1"), None);
        assert!(Capability::ALL.contains(&Capability::TransformTrafficCosts));
        assert!(!Capability::DECLARATIVE.contains(&Capability::TransformTrafficCosts));
    }

    /// Behaviour: a provider without its slot's grant, with `deterministic = "skip"`, with a malformed slot, twice
    /// for one slot, or in a manifest older than 1.3, is refused at parse, naming the field.
    /// Why: contract section 3 and the failure matrix; an authoritative provider must run in every deterministic run,
    /// and a missing grant must fail before activation, never at the first route request.
    #[test]
    fn a_provider_without_grant_or_skipped_or_malformed_is_refused() {
        let field_of = |result: Result<Manifest, ManifestError>| match result {
            Err(ManifestError::InvalidRequirement { field, .. }) => field,
            other => panic!("expected a refusal, got {other:?}"),
        };
        let granted = "capabilities = [\"replace-traffic-routes\"]\n";
        assert_eq!(field_of(wasm_1_3(&format!("capabilities = [\"traffic\"]\n{ROUTER}"))), "providers.replaces");
        assert_eq!(
            field_of(wasm_1_3(&format!("{granted}[runtime]\ndeterministic = \"skip\"\n{ROUTER}"))),
            "runtime.deterministic"
        );
        for slot in ["traffic.routes", "traffic.routes@", "@1", "traffic.routes@x", "Traffic.routes@1"] {
            let text = format!("{granted}[[providers]]\nname = \"r\"\nreplaces = \"{slot}\"\n");
            assert_eq!(field_of(wasm_1_3(&text)), "providers.replaces", "{slot}");
        }
        let twice = format!("{granted}{ROUTER}[[providers]]\nname = \"other\"\nreplaces = \"traffic.routes@1\"\n");
        assert_eq!(field_of(wasm_1_3(&twice)), "providers");
        let unnamed = format!("{granted}[[providers]]\nname = \"\"\nreplaces = \"traffic.routes@1\"\n");
        assert_eq!(field_of(wasm_1_3(&unnamed)), "providers.name");
        let old = Manifest::parse(
            &with_kind("wasm", &format!("{granted}{ROUTER}")).replace("api = \"1.0\"", "api = \"1.2\""),
        );
        assert!(matches!(old, Err(ManifestError::KeyNeedsApi { ref key, .. }) if key == "providers"), "{old:?}");
        let unknown =
            wasm_1_3(&format!("{granted}[[providers]]\nname = \"r\"\nreplaces = \"traffic.routes@1\"\nextra = 1\n"));
        assert!(matches!(unknown, Err(ManifestError::Syntax(_))), "{unknown:?}");
    }
}
