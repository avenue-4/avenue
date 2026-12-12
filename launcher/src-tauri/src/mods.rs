//! The mods, read and written exactly as `crates/av-mods` does at the engine's start:
//!
//! - catalog (`av_mods::discovery::discover`): the linked native mods first (the `mods/*` path dependencies
//!   of `crates/mods/Cargo.toml` when a repository checkout has one; the pure vanilla engine links none), then every
//!   `*.citymod` of the mods folder in byte order of the path. Hidden entries are skipped, a folder is
//!   "not a package", a native archive of a linked mod is that mod's content package, a repeated id is a
//!   duplicate;
//! - manifest (`av_mods::manifest::Manifest::parse`): same fields and checks, `api` first; fields of a newer
//!   engine are ignored (the engine is the strict one);
//! - choices (`av_mods::choices`): `<settings>/choices.toml`, `enabled = [ids]`, `trusted = ["id@version"]`;
//! - values (`av_mods::settings::values`): `<settings>/<id>.toml`, every key in schema order, a choice saved
//!   as its option's text; the read is lenient (bad values clamp or fall back to the default).
//!
//! A mod's settings schema is read from its manifest (`[settings.<key>]` tables, in file order), exactly as the
//! engine's `Manifest::settings_schema` does; a mod whose manifest declares none gets a schema inferred from its
//! saved values (types only, no bounds).
//!
//! UI theme mods (a `theme/theme.toml` next to a mod, or a folder of the mods folder) are found by [`ui_themes`]
//! and are what the profile's UI theme picks from; the classic UI is always the default.
//!
//! A mod is on or off, nothing in between. Turning on a curated mod ([`Origin::curated`]: built in, or a registry
//! package the Avenue team reviewed) also writes the engine's trust for its native code; native code from anywhere
//! else turns on only after the player confirms it ([`set_enabled`]). The Enhanced profile starts with
//! [`ENHANCED_PRESET`] ([`seed_preset`]).

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::write_atomic;

/// `av_mods::names`.
pub const MANIFEST_FILE: &str = "mod.toml";
pub const PACKAGE_EXTENSION: &str = "citymod";
pub const CHOICES_FILE: &str = "choices.toml";
/// `av_mods::package::MANIFEST_LIMIT`: the largest `mod.toml`. A larger one is refused, never cut short.
pub const MANIFEST_LIMIT: u64 = 64 << 10;
/// `av_mods::package::MAX_ENTRIES`: the most entries a package may have. The engine refuses a package with more.
pub const MAX_ENTRIES: usize = 4096;
/// The folder next to `mod.toml` that holds a mod's translations, one `<locale>.toml` per language.
pub const LOCALES_FOLDER: &str = "locales";
/// The largest `locales/<locale>.toml` read; a larger one is skipped.
pub const LOCALE_LIMIT: u64 = 64 << 10;
/// Its settings file would be [`CHOICES_FILE`], so no mod can take this id (`av_mods::id`).
const RESERVED_ID: &str = "choices";
/// `av_mods::manifest::SERVED` (`mod_api::API`).
pub const SERVED_API: &[&str] = &["1.0", "1.1"];

/// The native ABI the engine's library loader speaks: a library built for another one is never loaded.
pub const NATIVE_ABI: u32 = 1;

/// Where the local build of a native mod published as source stands (`NativeBuildState` in the window).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NativeBuildState {
    /// Nothing to build.
    NotNeeded,
    /// A build needs a Rust toolchain this computer does not have.
    NeedsToolchain,
    /// No library was built for this game yet.
    NeedsBuild,
    /// A build is running.
    Building,
    /// A library built for this game is cached.
    Ready,
    /// Only libraries built for another game API line, native ABI or machine are cached.
    Stale,
    /// The last build failed.
    Failed,
}

/// What a native library must have been built for to load in the game this launcher starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeTarget {
    /// The game's mod API line.
    pub api_line: String,
    pub abi: u32,
    /// The rustc target triple.
    pub target: String,
}

impl NativeTarget {
    /// The game of this launcher: the newest mod API line it serves, [`NATIVE_ABI`] and the launcher's own machine.
    pub fn current() -> Self {
        Self {
            api_line: SERVED_API.last().copied().unwrap_or_default().to_owned(),
            abi: NATIVE_ABI,
            target: crate::native_build::toolchain::launcher_host().to_owned(),
        }
    }

    /// Whether a library built for `key` loads in this game.
    pub fn matches(&self, key: &crate::native_build::cache::BuildKey) -> bool {
        key.api_line == self.api_line && key.abi == self.abi && key.target == self.target
    }
}

/// The build state of `m` given the cached `builds`; `None` for a mod the launcher does not build (not native, not
/// published as source, or linked into the engine).
pub fn native_build_state(
    m: &Manifest,
    linked: bool,
    builds: &[crate::native_build::cache::BuildRecord],
    target: &NativeTarget,
) -> Option<NativeBuildState> {
    if linked || !m.built_from_source() {
        return None;
    }
    let mut mine = builds.iter().filter(|r| r.mod_id == m.id && r.version == m.version).peekable();
    if mine.peek().is_none() {
        return Some(NativeBuildState::NeedsBuild);
    }
    Some(if mine.any(|r| target.matches(&r.key)) { NativeBuildState::Ready } else { NativeBuildState::Stale })
}

/// The linked manifests of this build, as a fallback when the launcher runs without the repository next to
/// it (a bundled engine). The pure vanilla engine links no mods: official mods are standalone WASM `.citymod`
/// packages installed into the user's `Mods/` folder.
const BUNDLED_LINKED: &[(&str, &str)] = &[];

/// The official mods the Enhanced profile starts with: Avenue's own fixes and polish, safe for saved cities.
/// Left out: `giant_city` (larger cities do not open in the original game) and `nam` (it changes how you build).
pub const ENHANCED_PRESET: &[&str] = &["autosave", "community_fixes", "visual_clarity"];

/// `av_mods::manifest::Capability::ALL`, as `capabilities` in `mod.toml` names them, in the engine's order. A test
/// (`tests/official_manifests.rs`) keeps this list equal to the engine's.
pub const CAPABILITIES: &[&str] = &[
    "funds",
    "traffic",
    "render-hints",
    "persistence",
    "camera",
    "shaders",
    "sim-read",
    "sim-write",
    "terrain",
    "lots",
    "networks",
    "disasters",
    "audio",
    "ui",
    "input",
    "cheats",
    "world-write",
    "resources",
    "export",
    "rules",
    "world-edit-bulk",
];

/// The other spellings the engine accepts for a capability (`#[serde(alias)]` of `Capability`), with the name
/// [`CAPABILITIES`] gives it.
pub const CAPABILITY_ALIASES: &[(&str, &str)] =
    &[("world_write", "world-write"), ("world_edit_bulk", "world-edit-bulk")];

/// The name [`CAPABILITIES`] gives `name`, written as the engine accepts it, or `None` for a name the engine does
/// not know.
pub fn canonical_capability(name: &str) -> Option<&'static str> {
    CAPABILITIES
        .iter()
        .copied()
        .find(|c| *c == name)
        .or_else(|| CAPABILITY_ALIASES.iter().find(|(alias, _)| *alias == name).map(|(_, c)| *c))
}

/// The renderer slots a `[[shader]]` can replace.
pub const SHADER_SLOTS: &[&str] = &["lighting", "fog", "water", "sky", "shadow", "post"];

// ---------------------------------------------------------------------------------------------------------
// Ids and manifests
// ---------------------------------------------------------------------------------------------------------

/// Names Windows treats as devices, with or without an extension (`con.toml` is still `con`).
const WINDOWS_RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2",
    "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// `[a-z0-9][a-z0-9_.-]*`, at most 64 characters, not `choices`, not ending in `.` and not a Windows device name:
/// the id names `<id>.citymod` and `<id>.toml`, and Windows drops a trailing dot and treats `con.x` as `con`.
pub fn valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let rest_ok = chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.'));
    let stem = id.split('.').next().unwrap_or(id);
    first_ok
        && rest_ok
        && id.len() <= 64
        && id != RESERVED_ID
        && !id.ends_with('.')
        && !WINDOWS_RESERVED.contains(&stem)
}

#[derive(Deserialize)]
struct ApiProbe {
    api: Option<toml::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawLoad {
    #[serde(default)]
    after: Vec<String>,
    #[serde(default)]
    before: Vec<String>,
    #[serde(default)]
    #[allow(dead_code)]
    priority: i32,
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
    slot: String,
    file: String,
}

/// One `[settings.<key>]` table. Fields a newer engine adds are ignored (the engine itself checks the manifest
/// strictly; the launcher only has to show it).
#[derive(Deserialize)]
struct RawSetting {
    kind: String,
    default: toml::Value,
    min: Option<toml::Value>,
    max: Option<toml::Value>,
    options: Option<Vec<String>>,
    /// A string setting's longest text, in characters.
    max_len: Option<toml::Value>,
    #[serde(default)]
    label: RawText,
    #[serde(default)]
    description: RawText,
}

/// A text of the manifest (a setting's `label` or `description`): a plain string, or translations by locale tag
/// (`{ en = "Interval", "pt-BR" = "Intervalo" }`), kept in the order written.
#[derive(Debug, Clone, Default, PartialEq)]
struct RawText {
    plain: Option<String>,
    translations: Vec<(String, String)>,
}

impl RawText {
    /// The text shown by default: the plain string, else English, else the first translation written.
    fn shown(&self) -> String {
        let english = || self.translations.iter().find(|(locale, _)| locale == "en");
        let text = self.plain.as_deref().or_else(|| english().or(self.translations.first()).map(|(_, t)| t.as_str()));
        text.unwrap_or_default().to_owned()
    }

    /// Every translation, by locale tag.
    fn by_locale(&self) -> BTreeMap<String, String> {
        self.translations.iter().cloned().collect()
    }
}

impl<'de> Deserialize<'de> for RawText {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = RawText;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a string, or a table of translations by locale (en = \"...\")")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<RawText, E> {
                Ok(RawText { plain: Some(v.to_owned()), translations: Vec::new() })
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<RawText, A::Error> {
                // The keys keep where they were written, so "the first one" is the file's first, not the alphabet's.
                let mut written = Vec::new();
                while let Some((locale, text)) = map.next_entry::<toml::Spanned<String>, String>()? {
                    let at = locale.span().start;
                    let locale = locale.into_inner();
                    if !valid_locale_tag(&locale) {
                        return Err(serde::de::Error::custom(format!("invalid locale tag {locale:?}")));
                    }
                    written.push((at, locale, text));
                }
                written.sort_by_key(|(at, _, _)| *at);
                Ok(RawText { plain: None, translations: written.into_iter().map(|(_, l, t)| (l, t)).collect() })
            }
        }
        d.deserialize_any(Visitor)
    }
}

/// A locale tag as manifests and `locales/<tag>.toml` file names write it (`en`, `pt-BR`, `zh-CN`).
fn valid_locale_tag(tag: &str) -> bool {
    !tag.is_empty() && tag.len() <= 35 && tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// `[ui]` of a mod that changes the HUD. The launcher only counts its fragments.
#[derive(Deserialize, Default)]
struct RawUi {
    #[serde(default)]
    fragment: Vec<toml::Table>,
}

/// `[compatibility]`: what a mod does to the player's saved cities.
#[derive(Deserialize, Default)]
struct RawCompatibility {
    #[serde(default)]
    breaks_original_saves: RawBreaks,
    #[serde(default)]
    reason: String,
}

/// `breaks_original_saves` as written: a flag, or (API 1.1) the word [`BEYOND_ORIGINAL_SIZE`], which also breaks
/// some saves (`av_mods::manifest::RawBreaks`).
#[derive(Deserialize)]
#[serde(untagged)]
enum RawBreaks {
    Flag(bool),
    Word(String),
}

impl Default for RawBreaks {
    fn default() -> Self {
        RawBreaks::Flag(false)
    }
}

/// The word `breaks_original_saves` takes besides `true` and `false`: only cities larger than the original sizes
/// are affected.
const BEYOND_ORIGINAL_SIZE: &str = "beyond-original-size";

/// The longest `[compatibility] reason` kept, in characters.
const REASON_LIMIT: usize = 500;

/// A whole `mod.toml`. Top-level fields this launcher does not know are ignored, so a manifest written for a
/// newer engine still lists (the engine refuses what it cannot read when it starts).
#[derive(Deserialize)]
struct RawManifest {
    id: String,
    name: String,
    version: String,
    #[serde(default)]
    authors: Vec<String>,
    #[serde(default)]
    description: String,
    api: String,
    kind: String,
    /// A requirement string, or a table with `version` and `settings` (the settings it pins).
    #[serde(default)]
    dependencies: BTreeMap<String, toml::Value>,
    #[serde(default)]
    conflicts: Vec<String>,
    #[serde(default)]
    load: Option<RawLoad>,
    wasm: Option<RawWasm>,
    native: Option<RawNative>,
    /// Absent grants nothing (default deny).
    capabilities: Option<Vec<String>>,
    /// Spanned, so the page order is the file's order whatever map the TOML reader keeps tables in.
    #[serde(default)]
    settings: BTreeMap<String, toml::Spanned<RawSetting>>,
    #[serde(default, rename = "shader")]
    shaders: Vec<RawShader>,
    #[serde(default)]
    ui: Option<RawUi>,
    #[serde(default)]
    compatibility: Option<RawCompatibility>,
    #[serde(default, rename = "mixin")]
    _mixin: Vec<toml::Table>,
}

/// The fields of a manifest the launcher shows.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub authors: Vec<String>,
    pub description: String,
    pub api: String,
    /// `content`, `wasm` or `native`.
    pub kind: String,
    /// Mod id -> version requirement.
    pub dependencies: BTreeMap<String, String>,
    /// The dependencies the mod works without (`[dependencies.<id>] optional = true`): never reported missing.
    pub optional_dependencies: Vec<String>,
    /// The settings each dependency is pinned to while this mod is on (`[dependencies.<id>] settings`, or its
    /// `[dependencies.<id>.config]` table).
    pub pinned: BTreeMap<String, BTreeMap<String, String>>,
    pub conflicts: Vec<String>,
    pub native_build: Option<String>,
    /// What the mod may touch, without repeats. Always `Some` for a parsed manifest: a manifest that lists none
    /// is granted nothing.
    pub capabilities: Option<Vec<String>>,
    /// The badge the player sees: `native`, `wasm`, `ui` (a content mod that changes the HUD) or `content`.
    pub access_kind: String,
    /// The mod keeps records of its own inside saved cities (the `persistence` capability).
    pub has_save_data: bool,
    /// The files of the player's folders that belong to this mod: its package and its settings file.
    pub storage_scope: Vec<String>,
    /// `[settings.*]` in file order; empty when the manifest declares none.
    pub settings: Vec<Field>,
    /// `[[shader]]`: renderer slot and file.
    pub shaders: Vec<ShaderEntry>,
    /// Number of `[[ui.fragment]]` parts the mod adds to the HUD.
    pub ui_fragments: usize,
    /// `[compatibility] breaks_original_saves`: cities saved with this mod do not open in the original game.
    pub breaks_original_saves: bool,
    /// `[compatibility] reason`, cut to a sane length and without control characters; empty when absent.
    pub compatibility_reason: String,
    /// What a confirmation of this exact package is bound to (see [`Manifest::compute_consent_key`]).
    pub consent_key: String,
    /// The mod's name by locale tag, from its `locales/<lang>.toml` files (`[mod] name`); the window picks the
    /// player's language and falls back to `name`.
    #[serde(rename = "nameI18n", skip_serializing_if = "BTreeMap::is_empty")]
    pub name_i18n: BTreeMap<String, String>,
    /// The mod's summary by locale tag (`[mod] summary`), the same way, falling back to `description`.
    #[serde(rename = "descriptionI18n", skip_serializing_if = "BTreeMap::is_empty")]
    pub description_i18n: BTreeMap<String, String>,
    /// What could not be read in the mod's `locales/*.toml` files. The mod itself is unaffected: a text that is
    /// missing or wrong shows the `mod.toml` text instead.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub locale_issues: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ShaderEntry {
    pub slot: String,
    pub file: String,
}

impl Manifest {
    /// `Manifest::trust_key`.
    /// A native mod published as source: the launcher builds its library on this computer.
    pub fn built_from_source(&self) -> bool {
        self.kind == "native" && self.native_build.as_deref() == Some("source")
    }

    pub fn trust_key(&self) -> String {
        format!("{}@{}", self.id, self.version)
    }

    /// What the player's confirmation is bound to: `id@version#<sha256 of the sorted capabilities>`. A new
    /// version, a replaced package that asks for more (or other) capabilities, or a different mod under the same
    /// id all give another key, so the earlier consent no longer applies.
    pub fn compute_consent_key(&self) -> String {
        let mut caps: Vec<&str> = self.capabilities.iter().flatten().map(String::as_str).collect();
        caps.sort_unstable();
        caps.dedup();
        let digest = crate::registry::sha256_hex(caps.join("\n").as_bytes());
        format!("{}@{}#{digest}", self.id, self.version)
    }
}

/// Control characters (bidi overrides included) are dropped and the text is cut to `limit` characters.
fn clean_text(text: &str, limit: usize) -> String {
    text.chars().filter(|c| !c.is_control() && !is_bidi_control(*c)).take(limit).collect::<String>().trim().to_owned()
}

fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn api_ok(text: &str) -> bool {
    let Some((a, b)) = text.split_once('.') else { return false };
    let n = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) && s.parse::<u16>().is_ok();
    n(a) && n(b)
}

/// `av_mods::manifest::Manifest::parse`, in the same order of checks.
pub fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let probe: ApiProbe = toml::from_str(text).map_err(|e| format!("syntax: {}", e.message()))?;
    if let Some(toml::Value::String(api)) = &probe.api {
        if !api_ok(api) {
            return Err(format!("api {api:?}: expected <major>.<minor>, such as 1.0"));
        }
        if !SERVED_API.contains(&api.as_str()) {
            return Err(format!("written for API {api}; this engine serves {}", SERVED_API.join(", ")));
        }
    }
    let raw: RawManifest = toml::from_str(text).map_err(|e| format!("syntax: {}", e.message()))?;
    if !valid_id(&raw.id) {
        return Err(format!("syntax: invalid mod id {:?}", raw.id));
    }
    if !matches!(raw.kind.as_str(), "content" | "wasm" | "native") {
        return Err(format!("syntax: unknown kind {:?} (content, wasm or native)", raw.kind));
    }
    semver::Version::parse(&raw.version).map_err(|e| format!("version {:?}: {e}", raw.version))?;
    if raw.name.trim().is_empty() {
        return Err("the name is empty".into());
    }
    let mut dependencies = BTreeMap::new();
    let mut optional_dependencies = Vec::new();
    let mut pinned = BTreeMap::new();
    for (id, value) in &raw.dependencies {
        if !valid_id(id) {
            return Err(format!("syntax: invalid mod id {id:?}"));
        }
        let (req, pins) = match value {
            toml::Value::String(req) => (req.clone(), BTreeMap::new()),
            toml::Value::Table(t) => {
                let known = |k: &str| matches!(k, "version" | "settings" | "config" | "optional");
                if let Some(unknown) = t.keys().find(|k| !known(k)) {
                    return Err(format!(
                        "dependencies.{id}: unknown field {unknown:?}; expected version, optional, settings or config"
                    ));
                }
                let req = t
                    .get("version")
                    .and_then(toml::Value::as_str)
                    .ok_or_else(|| format!("dependencies.{id}: version must be a requirement string"))?
                    .to_owned();
                match t.get("optional") {
                    None | Some(toml::Value::Boolean(false)) => {}
                    Some(toml::Value::Boolean(true)) => optional_dependencies.push(id.clone()),
                    Some(_) => return Err(format!("dependencies.{id}: optional must be true or false")),
                }
                // `settings = { ... }` and `[dependencies.<id>.config]` are the same static overrides.
                let mut pins = BTreeMap::new();
                for field in ["settings", "config"] {
                    match t.get(field) {
                        None => {}
                        Some(toml::Value::Table(table)) => {
                            for (k, v) in table {
                                let v = pinned_text(v);
                                if pins.get(k).is_some_and(|old| *old != v) {
                                    return Err(format!("dependencies.{id}: {k} is pinned twice, to different values"));
                                }
                                pins.insert(k.clone(), v);
                            }
                        }
                        Some(_) => return Err(format!("dependencies.{id}: {field} must be a table of key = value")),
                    }
                }
                (req, pins)
            }
            _ => return Err(format!("dependencies.{id}: expected a requirement string or a table")),
        };
        semver::VersionReq::parse(&req).map_err(|e| format!("dependencies.{id} {req:?}: {e}"))?;
        dependencies.insert(id.clone(), req);
        if !pins.is_empty() {
            pinned.insert(id.clone(), pins);
        }
    }
    let mut capabilities: Vec<String> = Vec::new();
    for c in raw.capabilities.iter().flatten() {
        let Some(name) = canonical_capability(c) else {
            return Err(format!(
                "syntax: unknown capability {c:?}; this launcher knows {}. A mod written for a newer Avenue needs \
                 a newer launcher",
                CAPABILITIES.join(", ")
            ));
        };
        if !capabilities.iter().any(|known| known == name) {
            capabilities.push(name.to_owned());
        }
    }
    let granted = |name: &str| capabilities.iter().any(|c| c == name);
    if raw.ui.is_some() && !granted("ui") {
        return Err("[ui] needs the capability \"ui\": add it to `capabilities`".into());
    }
    let mut shaders: Vec<ShaderEntry> = Vec::new();
    for sh in &raw.shaders {
        if !SHADER_SLOTS.contains(&sh.slot.as_str()) {
            return Err(format!("syntax: unknown shader slot {:?}", sh.slot));
        }
        if let Some(why) = unsafe_path(&sh.file) {
            return Err(format!("shader {}: {why}", sh.file));
        }
        if !granted("shaders") {
            return Err(format!("shader {}: [[shader]] needs the capability \"shaders\"", sh.file));
        }
        if shaders.iter().any(|k| k.slot == sh.slot) {
            return Err(format!("shader {}: the slot {} already has a file", sh.file, sh.slot));
        }
        shaders.push(ShaderEntry { slot: sh.slot.clone(), file: sh.file.clone() });
    }
    let mut ordered: Vec<(&String, &toml::Spanned<RawSetting>)> = raw.settings.iter().collect();
    ordered.sort_by_key(|(_, v)| v.span().start);
    let mut settings = Vec::new();
    for (key, spanned) in ordered {
        settings.push(setting_field(key, spanned.as_ref())?);
    }
    let wrong = |section: &str| Err(format!("a {} mod cannot have a [{section}] section", raw.kind));
    if raw.wasm.is_some() && raw.kind != "wasm" {
        return wrong("wasm");
    }
    if raw.native.is_some() != (raw.kind == "native") {
        return if raw.native.is_some() {
            wrong("native")
        } else {
            Err("a native mod needs a [native] section".into())
        };
    }
    if let Some(hash) = raw.wasm.as_ref().and_then(|w| w.sha256.as_ref()) {
        if !is_sha256(hash) {
            return Err(format!("wasm.sha256 {hash:?}: expected 64 lowercase hex digits"));
        }
    }
    let load = raw.load.unwrap_or(RawLoad { after: vec![], before: vec![], priority: 0 });
    let neighbours = dependencies.keys().chain(&raw.conflicts).chain(&load.after).chain(&load.before);
    for n in neighbours {
        if !valid_id(n) {
            return Err(format!("syntax: invalid mod id {n:?}"));
        }
        if *n == raw.id {
            return Err(format!("{} refers to itself", raw.id));
        }
    }
    if let Some(d) = dependencies.keys().find(|d| raw.conflicts.contains(d)) {
        return Err(format!("{d} is both a dependency and a conflict"));
    }
    let access_kind = match raw.kind.as_str() {
        "content" if raw.ui.is_some() || granted("ui") => "ui",
        kind => kind,
    }
    .to_owned();
    let has_save_data = granted("persistence");
    let compat = raw.compatibility.unwrap_or_default();
    let breaks_original_saves = match &compat.breaks_original_saves {
        RawBreaks::Flag(flag) => *flag,
        RawBreaks::Word(word) if word == BEYOND_ORIGINAL_SIZE => true,
        RawBreaks::Word(word) => {
            return Err(format!(
                "compatibility.breaks_original_saves: expected true, false or \"{BEYOND_ORIGINAL_SIZE}\", found {word:?}"
            ));
        }
    };
    let storage_scope = vec![format!("Mods/{}.{PACKAGE_EXTENSION}", raw.id), format!("ModSettings/{}.toml", raw.id)];
    let mut manifest = Manifest {
        id: raw.id,
        name: raw.name,
        version: raw.version,
        authors: raw.authors,
        description: raw.description,
        api: raw.api,
        kind: raw.kind,
        dependencies,
        optional_dependencies,
        pinned,
        conflicts: raw.conflicts,
        native_build: raw.native.map(|n| n.build),
        capabilities: Some(capabilities),
        access_kind,
        has_save_data,
        storage_scope,
        settings,
        shaders,
        ui_fragments: raw.ui.as_ref().map_or(0, |u| u.fragment.len()),
        breaks_original_saves,
        compatibility_reason: clean_text(&compat.reason, REASON_LIMIT),
        consent_key: String::new(),
        name_i18n: BTreeMap::new(),
        description_i18n: BTreeMap::new(),
        locale_issues: Vec::new(),
    };
    manifest.consent_key = manifest.compute_consent_key();
    Ok(manifest)
}

/// A pinned value as the window shows it: a string as its text, anything else as TOML writes it.
fn pinned_text(v: &toml::Value) -> String {
    match v {
        toml::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// A `[[shader]]` path must stay inside the package: relative, `/`-separated, no `..`, no drive.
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
    if file.starts_with('/') {
        return Some("the path is absolute");
    }
    if file.split('/').any(|part| part.is_empty() || part == "." || part == "..") {
        return Some("the path has an empty, '.' or '..' part");
    }
    None
}

fn number(v: &toml::Value) -> Option<f64> {
    match v {
        toml::Value::Float(x) => Some(*x),
        toml::Value::Integer(i) => Some(*i as f64),
        _ => None,
    }
}

/// One `[settings.<key>]` table as a field of the settings page, with the engine's checks.
fn setting_field(key: &str, raw: &RawSetting) -> Result<Field, String> {
    let bad = |m: &str| Err(format!("settings.{key}: {m}"));
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
        return bad("the key must be lowercase letters, digits and '_'");
    }
    let numeric = matches!(raw.kind.as_str(), "int" | "float");
    if !numeric && (raw.min.is_some() || raw.max.is_some()) {
        return bad("min and max are for int and float settings");
    }
    if raw.kind != "choice" && raw.options.is_some() {
        return bad("options are for choice settings");
    }
    if raw.kind != "string" && raw.max_len.is_some() {
        return bad("max_len is for string settings");
    }
    let kind = match raw.kind.as_str() {
        "bool" => match raw.default.as_bool() {
            Some(default) => FieldKind::Bool { default },
            None => return bad("default must be a boolean"),
        },
        "int" => {
            let int = |v: &toml::Value, what: &str| {
                v.as_integer().ok_or(format!("settings.{key}: {what} must be an integer"))
            };
            let default = int(&raw.default, "default")?;
            let min = raw.min.as_ref().map_or(Ok(i64::MIN), |v| int(v, "min"))?;
            let max = raw.max.as_ref().map_or(Ok(i64::MAX), |v| int(v, "max"))?;
            if min > max || default < min || default > max {
                return bad("the default must lie within min..=max");
            }
            FieldKind::Int { default, min, max }
        }
        "float" => {
            let num = |v: &toml::Value, what: &str| {
                number(v).filter(|x| x.is_finite()).ok_or(format!("settings.{key}: {what} must be a finite number"))
            };
            let default = num(&raw.default, "default")?;
            let min = raw.min.as_ref().map_or(Ok(f64::MIN), |v| num(v, "min"))?;
            let max = raw.max.as_ref().map_or(Ok(f64::MAX), |v| num(v, "max"))?;
            if min > max || default < min || default > max {
                return bad("the default must lie within min..=max");
            }
            FieldKind::Float { default, min, max }
        }
        "string" => {
            let Some(default) = raw.default.as_str() else { return bad("default must be a string") };
            let max_len = match &raw.max_len {
                None => None,
                Some(v) => match v.as_integer().and_then(|n| usize::try_from(n).ok()) {
                    Some(n) if (1..=MAX_TEXT_LEN).contains(&n) => Some(n),
                    _ => return bad(&format!("max_len must be 1 to {MAX_TEXT_LEN}")),
                },
            };
            if default.chars().count() > max_len.unwrap_or(MAX_TEXT_LEN) {
                return bad("the default is longer than max_len");
            }
            FieldKind::Text { default: default.to_owned(), max_len }
        }
        "choice" => {
            let options = raw.options.clone().unwrap_or_default();
            if options.is_empty() {
                return bad("a choice needs options");
            }
            let default = match &raw.default {
                toml::Value::String(name) => match options.iter().position(|o| o == name) {
                    Some(i) => i,
                    None => return bad("the default is not one of the options"),
                },
                toml::Value::Integer(i) if usize::try_from(*i).is_ok_and(|i| i < options.len()) => *i as usize,
                _ => return bad("default must be an option or its index"),
            };
            FieldKind::Choice { default, options }
        }
        other => return bad(&format!("unknown kind {other:?} (bool, int, float, string or choice)")),
    };
    let label = raw.label.shown();
    let label = if label.trim().is_empty() { key.replace('_', " ") } else { label };
    Ok(Field {
        key: key.to_owned(),
        label,
        description: raw.description.shown(),
        label_i18n: raw.label.by_locale(),
        description_i18n: raw.description.by_locale(),
        choices_i18n: BTreeMap::new(),
        kind,
    })
}

// ---------------------------------------------------------------------------------------------------------
// Settings schema
// ---------------------------------------------------------------------------------------------------------

/// `av_mods::settings::schema::FieldKind`, as the UI draws it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum FieldKind {
    Bool {
        default: bool,
    },
    Int {
        default: i64,
        min: i64,
        max: i64,
    },
    Float {
        default: f64,
        min: f64,
        max: f64,
    },
    /// `max_len` is the longest text in characters the manifest declares; the engine holds it to
    /// [`MAX_TEXT_LEN`] when there is none.
    Text {
        default: String,
        #[serde(default, rename = "maxLen", skip_serializing_if = "Option::is_none")]
        max_len: Option<usize>,
    },
    Choice {
        default: usize,
        options: Vec<String>,
    },
}

/// The longest text of any text setting, in characters (`av_mods::settings::declared::MAX_TEXT_LEN`).
pub const MAX_TEXT_LEN: usize = 4096;

/// The longest text a field of this kind takes, in characters: its `max_len`, else [`MAX_TEXT_LEN`].
fn text_limit(max_len: Option<usize>) -> usize {
    max_len.unwrap_or(MAX_TEXT_LEN)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Field {
    pub key: String,
    /// The label shown by default: the manifest's string, else its English translation, else its first one.
    pub label: String,
    /// The longer text of the manifest, chosen the same way; empty when it has none.
    #[serde(default)]
    pub description: String,
    /// The label's translations by locale tag (`en`, `pt-BR`, ...), when the manifest has them; the window picks
    /// the player's language and falls back to `label`.
    #[serde(default, rename = "labelI18n", skip_serializing_if = "BTreeMap::is_empty")]
    pub label_i18n: BTreeMap<String, String>,
    /// The description's translations, the same way.
    #[serde(default, rename = "descriptionI18n", skip_serializing_if = "BTreeMap::is_empty")]
    pub description_i18n: BTreeMap<String, String>,
    /// For a choice: the label of each option, in option order, by locale tag. Only what the window shows; the
    /// value saved is always the option itself.
    #[serde(default, rename = "choicesI18n", skip_serializing_if = "BTreeMap::is_empty")]
    pub choices_i18n: BTreeMap<String, Vec<String>>,
    #[serde(flatten)]
    pub kind: FieldKind,
}

/// A schema guessed from a saved values file: each scalar key becomes a field of its type, unbounded.
fn inferred_schema(table: &toml::Table) -> Vec<Field> {
    table
        .iter()
        .filter_map(|(k, v)| {
            let kind = match v {
                toml::Value::Boolean(b) => FieldKind::Bool { default: *b },
                toml::Value::Integer(i) => FieldKind::Int { default: *i, min: i64::MIN, max: i64::MAX },
                toml::Value::Float(f) => FieldKind::Float { default: *f, min: f64::MIN, max: f64::MAX },
                toml::Value::String(s) => FieldKind::Text { default: s.clone(), max_len: None },
                _ => return None,
            };
            Some(Field {
                key: k.clone(),
                label: k.replace('_', " "),
                description: String::new(),
                label_i18n: BTreeMap::new(),
                description_i18n: BTreeMap::new(),
                choices_i18n: BTreeMap::new(),
                kind,
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------
// Values (`av_mods::settings::values`)
// ---------------------------------------------------------------------------------------------------------

/// A value as the UI sends and receives it; a choice is its option's text.
pub type JsonValues = serde_json::Map<String, serde_json::Value>;

fn default_json(kind: &FieldKind) -> serde_json::Value {
    match kind {
        FieldKind::Bool { default } => (*default).into(),
        FieldKind::Int { default, .. } => (*default).into(),
        FieldKind::Float { default, .. } => (*default).into(),
        FieldKind::Text { default, .. } => default.clone().into(),
        FieldKind::Choice { default, options } => options[*default].clone().into(),
    }
}

/// `Values::from_toml`: the lenient read. Unknown keys are dropped, a wrong type falls back to the default,
/// an out-of-range number is clamped; each is an issue.
pub fn read_values(schema: &[Field], text: &str) -> (JsonValues, Vec<String>) {
    let mut out: JsonValues = schema.iter().map(|f| (f.key.clone(), default_json(&f.kind))).collect();
    let mut issues = Vec::new();
    let table: toml::Table = match toml::from_str(text) {
        Ok(t) => t,
        Err(e) => return (out, vec![format!("syntax: {}", e.message())]),
    };
    for (key, raw) in &table {
        let Some(f) = schema.iter().find(|f| &f.key == key) else {
            issues.push(format!("unknown key {key:?}"));
            continue;
        };
        let v: Option<serde_json::Value> = match (&f.kind, raw) {
            (FieldKind::Bool { .. }, toml::Value::Boolean(b)) => Some((*b).into()),
            (FieldKind::Text { max_len, .. }, toml::Value::String(s)) => {
                let limit = text_limit(*max_len);
                let chars = s.chars().count();
                if chars > limit {
                    issues.push(format!("{key}: the text has {chars} characters, at most {limit} are allowed"));
                }
                Some(s.chars().take(limit).collect::<String>().into())
            }
            (FieldKind::Int { min, max, .. }, toml::Value::Integer(i)) => {
                if i < min || i > max {
                    issues.push(format!("{key}: {i} is outside {min}..={max}"));
                }
                Some((*i).clamp(*min, *max).into())
            }
            (FieldKind::Float { min, max, .. }, toml::Value::Float(_) | toml::Value::Integer(_)) => {
                let x = match raw {
                    toml::Value::Float(x) => *x,
                    toml::Value::Integer(i) => *i as f64, // TOML writes `1` for `1.0` when edited by hand
                    _ => unreachable!(),
                };
                if !x.is_finite() {
                    issues.push(format!("{key}: not a finite number"));
                    None
                } else {
                    if x < *min || x > *max {
                        issues.push(format!("{key}: {x} is outside {min}..={max}"));
                    }
                    Some(x.clamp(*min, *max).into())
                }
            }
            (FieldKind::Choice { options, .. }, toml::Value::String(s)) => {
                if options.contains(s) {
                    Some(s.clone().into())
                } else {
                    issues.push(format!("{key}: {s:?} is not an option"));
                    None
                }
            }
            _ => {
                issues.push(format!("{key}: wrong type"));
                None
            }
        };
        if let Some(v) = v {
            out.insert(key.clone(), v);
        }
    }
    (out, issues)
}

/// The strict check of the settings page (`Values::set`): the value as the file writes it, or why not.
fn file_value(f: &Field, v: &serde_json::Value) -> Result<toml::Value, String> {
    let key = &f.key;
    match &f.kind {
        FieldKind::Bool { .. } => v.as_bool().map(toml::Value::Boolean).ok_or(format!("{key}: expected a boolean")),
        FieldKind::Text { max_len, .. } => {
            let s = v.as_str().ok_or(format!("{key}: expected a string"))?;
            let (chars, limit) = (s.chars().count(), text_limit(*max_len));
            if chars > limit {
                return Err(format!("{key}: the text has {chars} characters, at most {limit} are allowed"));
            }
            Ok(toml::Value::String(s.into()))
        }
        FieldKind::Int { min, max, .. } => {
            let i = v.as_i64().ok_or(format!("{key}: expected an integer"))?;
            if i < *min || i > *max {
                return Err(format!("{key}: {i} is outside {min}..={max}"));
            }
            Ok(toml::Value::Integer(i))
        }
        FieldKind::Float { min, max, .. } => {
            let x = v.as_f64().ok_or(format!("{key}: expected a number"))?;
            if !x.is_finite() || x < *min || x > *max {
                return Err(format!("{key}: {x} is outside {min}..={max}"));
            }
            Ok(toml::Value::Float(x))
        }
        FieldKind::Choice { options, .. } => {
            let s = match v {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Number(n) => n
                    .as_u64()
                    .and_then(|i| options.get(i as usize).cloned())
                    .ok_or(format!("{key}: {n} is not an option"))?,
                _ => return Err(format!("{key}: expected an option")),
            };
            if options.contains(&s) {
                Ok(toml::Value::String(s))
            } else {
                Err(format!("{key}: {s:?} is not an option"))
            }
        }
    }
}

/// `Values::to_toml`: every key in schema order, one `key = value` table per line.
pub fn values_to_toml(schema: &[Field], values: &JsonValues) -> Result<String, String> {
    let mut text = String::new();
    for f in schema {
        let v = values.get(&f.key).cloned().unwrap_or_else(|| default_json(&f.kind));
        let mut line = toml::Table::new();
        line.insert(f.key.clone(), file_value(f, &v)?);
        text.push_str(&toml::to_string(&line).map_err(|e| e.to_string())?);
    }
    Ok(text)
}

// ---------------------------------------------------------------------------------------------------------
// Choices (`av_mods::choices`)
// ---------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Choices {
    #[serde(default)]
    pub enabled: BTreeSet<String>,
    #[serde(default)]
    pub trusted: BTreeSet<String>,
}

/// `ChoiceStore::load`: no file is nothing enabled; a file that does not parse is an error (the engine then
/// runs with no mod on), so the launcher never overwrites it silently.
pub fn load_choices(settings_dir: &Path) -> Result<Choices, String> {
    let path = settings_dir.join(CHOICES_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Choices::default()),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let c: Choices = toml::from_str(&text).map_err(|e| format!("{}: {}", path.display(), e.message()))?;
    if let Some(bad) = c.enabled.iter().find(|id| !valid_id(id)) {
        return Err(format!("{}: invalid mod id {bad:?}", path.display()));
    }
    Ok(c)
}

/// `ChoiceStore::save`.
pub fn save_choices(settings_dir: &Path, c: &Choices) -> Result<(), String> {
    let text = toml::to_string(c).map_err(|e| e.to_string())?;
    write_atomic(&settings_dir.join(CHOICES_FILE), &text)
}

// Each state file of the launcher (`choices.toml`, `.avenue-consent.toml`, `.avenue-origin.toml`) is read, changed
// and written back by several commands, some of which run at the same time (registry installs run in parallel, the
// mod commands on the blocking pool). `write_atomic` makes each write whole, not the read-change-write: these locks
// make it one step, so no writer drops another's record. They are taken in this order only (choices, then consent,
// then origin), never the other way round. A second launcher process cannot race them: the single-instance lock
// (`instance.rs`) keeps it from starting.
static CHOICES_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
static CONSENT_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
static ORIGIN_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The turn of one state file. A panic while it was held leaves the file whole (`write_atomic`), so the lock is
/// taken back rather than refused.
fn turn(lock: &'static std::sync::Mutex<()>) -> std::sync::MutexGuard<'static, ()> {
    lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Reads `choices.toml`, lets `change` edit it, and writes it back when `change` says it changed something, all in
/// one turn of the choices lock. Returns whether it wrote.
pub fn update_choices(settings_dir: &Path, change: impl FnOnce(&mut Choices) -> bool) -> Result<bool, String> {
    let _turn = turn(&CHOICES_TURN);
    let mut c = load_choices(settings_dir)?;
    if !change(&mut c) {
        return Ok(false);
    }
    save_choices(settings_dir, &c)?;
    Ok(true)
}

// ---------------------------------------------------------------------------------------------------------
// Discovery
// ---------------------------------------------------------------------------------------------------------

/// Where a mod's files are.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Source {
    /// Compiled into the engine (`av_mods::Source::Linked`).
    Linked { path: String },
    /// A `.citymod` of the mods folder.
    Archive { path: String },
}

/// One row of the Mods page.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModInfo {
    #[serde(flatten)]
    pub manifest: Manifest,
    pub source: Source,
    pub trust_key: String,
    pub enabled: bool,
    pub trusted: bool,
    /// Native code runs only with the player's trust of this exact version (`Refused::NeedsTrust`).
    pub needs_trust: bool,
    /// `[native] build` must equal the engine build (`Refused::BuildMismatch`); `None` when unknown.
    pub build_ok: Option<bool>,
    /// A native mod that is only a package in the folder is not built into this engine (`Refused::NotBuilt`).
    pub not_built: bool,
    /// Where the local build of a native mod published as source stands; absent for every other mod.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_state: Option<NativeBuildState>,
    /// `manifest` (declared in `mod.toml`), `inferred` or `none`.
    pub schema_source: String,
    pub schema: Vec<Field>,
    pub values: JsonValues,
    pub settings_file: String,
    pub settings_issues: Vec<String>,
    /// The content package of a linked mod, when the folder has one.
    pub package: Option<String>,
    /// The player confirmed exactly this package (id, version and capabilities); linked mods are built into
    /// the engine and always count as confirmed.
    pub consented: bool,
    /// The mod is on but its package changed since the player confirmed it: it is turned off at the next launch.
    pub consent_missing: bool,
    /// Who vouches for the code: built into the engine, the registry's review, or nobody (a local file).
    pub origin: Origin,
    /// Built in or reviewed by Avenue ([`Origin::curated`]): turning it on trusts its native code at once.
    pub curated: bool,
    /// Turning it on asks the player first: native code Avenue did not review, or a package the player has not
    /// confirmed in its current form. [`set_enabled`] refuses it without that confirmation.
    pub needs_confirmation: bool,
    /// The required dependencies that are not installed, or not in a version the requirement takes: the engine
    /// refuses the mod at start until they are.
    pub missing_dependencies: Vec<MissingDependency>,
    /// Why the profile's mods profile refuses this mod (a native package, or one that needs one, under
    /// WASM-only: [`crate::mods_profile::refusals`]); absent when it may load.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub incompatible: Option<String>,
}

/// A required dependency a mod lacks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingDependency {
    pub id: String,
    /// The version requirement, as written (`^1.2`).
    pub requirement: String,
    /// The version installed, when it is one the requirement does not take; `None` when none is installed.
    pub installed: Option<String>,
}

/// The required dependencies of `m` that `installed` (mod id -> version) does not satisfy, in id order.
fn missing_dependencies(m: &Manifest, installed: &BTreeMap<String, String>) -> Vec<MissingDependency> {
    m.dependencies
        .iter()
        .filter(|(id, _)| !m.optional_dependencies.contains(id))
        .filter_map(|(id, requirement)| {
            let have = installed.get(id);
            let takes = |v: &String| {
                let req = semver::VersionReq::parse(requirement);
                req.is_ok_and(|r| semver::Version::parse(v).is_ok_and(|v| r.matches(&v)))
            };
            if have.is_some_and(takes) {
                return None;
            }
            Some(MissingDependency { id: id.clone(), requirement: requirement.clone(), installed: have.cloned() })
        })
        .collect()
}

/// Something found that cannot be used.
#[derive(Debug, Clone, Serialize)]
pub struct Problem {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModList {
    pub mods: Vec<ModInfo>,
    pub problems: Vec<Problem>,
    pub mods_dir: String,
    pub settings_dir: String,
    pub choices_error: Option<String>,
    pub profile_mods_enabled: bool,
    /// The HUD themes a profile's interface can pick (`ui_themes`).
    pub ui_themes: Vec<UiTheme>,
    /// The classic `Plugins` folder of the documents folder the game plays on ([`ModList::with_legacy_plugins`]).
    pub plugins_dir: Option<String>,
    /// The classic plugins placed by hand in that folder or in its `PluginsDisabled` folder ([`legacy_plugins`]).
    pub legacy_plugins: Vec<LegacyPlugin>,
    /// The profile's mods profile ([`ModList::with_mods_profile`]).
    pub mods_profile: crate::mods_profile::ModsProfile,
}

impl ModList {
    /// This list with the legacy plugins of `plugins_dir`, the `Plugins` folder every profile shares.
    /// The list with the build state of each native mod published as source, from the cached `builds`: only a mod
    /// with a library built for `target` counts as built.
    pub fn with_native_builds(
        mut self,
        builds: &[crate::native_build::cache::BuildRecord],
        target: &NativeTarget,
    ) -> Self {
        for info in &mut self.mods {
            let linked = matches!(info.source, Source::Linked { .. });
            if let Some(state) = native_build_state(&info.manifest, linked, builds, target) {
                info.build_state = Some(state);
                info.not_built = state != NativeBuildState::Ready;
            }
        }
        self
    }

    /// The list as `profile` loads it: each mod it refuses is marked [`ModInfo::incompatible`] and offers no
    /// native build. Compatibility marks nothing.
    pub fn with_mods_profile(mut self, profile: crate::mods_profile::ModsProfile) -> Self {
        self.mods_profile = profile;
        let mut refused = crate::mods_profile::refusals(profile, &self.mods);
        for info in &mut self.mods {
            if let Some(why) = refused.remove(&info.manifest.id) {
                info.incompatible = Some(why);
                info.build_state = None;
            }
        }
        self
    }

    pub fn with_legacy_plugins(mut self, plugins_dir: Option<&Path>) -> Self {
        self.plugins_dir = plugins_dir.map(|p| p.display().to_string());
        self.legacy_plugins = plugins_dir.map(legacy_plugins).unwrap_or_default();
        self
    }
}

/// The linked mods: the `[dependencies]` of `crates/mods/Cargo.toml` whose `path`'s parent folder is
/// `mods` (`generate.rs` `mod_crates`), in table order, each with its `mod.toml`.
pub(crate) fn linked_manifests(repo: Option<&Path>) -> Vec<(String, Result<String, String>)> {
    if let Some(repo) = repo {
        if let Ok(text) = std::fs::read_to_string(repo.join("crates/mods/Cargo.toml")) {
            if let Ok(doc) = toml::from_str::<toml::Table>(&text) {
                let mut out = Vec::new();
                if let Some(deps) = doc.get("dependencies").and_then(|d| d.as_table()) {
                    for spec in deps.values() {
                        let Some(path) = spec.get("path").and_then(|p| p.as_str()) else { continue };
                        let p = Path::new(path);
                        if p.parent().and_then(Path::file_name).and_then(|n| n.to_str()) != Some("mods") {
                            continue;
                        }
                        let dir = repo.join("crates/mods").join(p);
                        let manifest = dir.join(MANIFEST_FILE);
                        let shown = dir.canonicalize().unwrap_or(dir).display().to_string();
                        out.push((shown, std::fs::read_to_string(&manifest).map_err(|e| e.to_string())));
                    }
                }
                return out;
            }
        }
    }
    BUNDLED_LINKED.iter().map(|(p, t)| ((*p).to_owned(), Ok((*t).to_owned()))).collect()
}

/// Reads `mod.toml` from a `.citymod` (a zip archive with the manifest at its root).
pub fn read_package_manifest(path: &Path) -> Result<Manifest, String> {
    read_manifest_from(std::fs::File::open(path).map_err(|e| e.to_string())?)
}

/// [`read_package_manifest`] of a package held in memory or in any seekable source. A package of more than
/// [`MAX_ENTRIES`] entries is refused, as the engine refuses it, and a `mod.toml` over [`MANIFEST_LIMIT`] whatever
/// size the archive claims for it. The `locales/*.toml` files are read one at a time, each bounded.
pub fn read_manifest_from(source: impl Read + std::io::Seek) -> Result<Manifest, String> {
    let mut zip = zip::ZipArchive::new(source).map_err(|e| format!("not a zip archive: {e}"))?;
    if zip.len() > MAX_ENTRIES {
        return Err(format!("the package has {} entries, more than the {MAX_ENTRIES} a package may have", zip.len()));
    }
    let entry = zip.by_name(MANIFEST_FILE).map_err(|_| "no mod.toml in the package".to_string())?;
    let mut bytes = Vec::new();
    entry.take(MANIFEST_LIMIT + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MANIFEST_LIMIT {
        return Err(format!("mod.toml is larger than {} KiB", MANIFEST_LIMIT >> 10));
    }
    let mut manifest = parse_manifest(&String::from_utf8(bytes).map_err(|_| "mod.toml is not UTF-8".to_string())?)?;
    let mut names: Vec<String> =
        zip.file_names().filter_map(Result::ok).filter(|n| is_locale_file(n)).map(|n| n.into_owned()).collect();
    names.sort();
    let files = names.into_iter().map(|name| {
        let bytes = match zip.by_name(&name) {
            Ok(entry) => read_limited(entry, LOCALE_LIMIT),
            Err(e) => Err(e.to_string()),
        };
        (name, bytes)
    });
    apply_locales(&mut manifest, files);
    Ok(manifest)
}

/// The longest translated name or option label kept, in characters.
const LOCALE_LABEL_LIMIT: usize = 120;
/// The longest translated summary or description kept, in characters.
const LOCALE_TEXT_LIMIT: usize = 2000;

/// Whether `path` (an archive entry, `/`-separated) is a `locales/<file>.toml` right inside `locales/`; deeper
/// files are not locale files.
fn is_locale_file(path: &str) -> bool {
    let file = path.strip_prefix(LOCALES_FOLDER).and_then(|p| p.strip_prefix('/'));
    file.is_some_and(|file| !file.contains('/') && file.ends_with(".toml"))
}

/// The bytes of `source`, refused when it holds more than `limit`, whatever size it claims.
fn read_limited(source: impl Read, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    source.take(limit + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(format!("larger than {} KiB", limit >> 10));
    }
    Ok(bytes)
}

/// The `locales/*.toml` files of an unpacked mod folder (a linked mod), by name, with their bytes.
fn locale_files_of_dir(dir: &Path) -> Vec<(String, Result<Vec<u8>, String>)> {
    let Ok(entries) = std::fs::read_dir(dir.join(LOCALES_FOLDER)) else { return Vec::new() };
    let mut files: Vec<(String, Result<Vec<u8>, String>)> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let name = format!("{LOCALES_FOLDER}/{}", e.file_name().to_str()?);
            if !is_locale_file(&name) {
                return None;
            }
            let bytes =
                std::fs::File::open(e.path()).map_err(|e| e.to_string()).and_then(|f| read_limited(f, LOCALE_LIMIT));
            Some((name, bytes))
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

/// Overlays each `locales/<tag>.toml` on the manifest's texts for `<tag>`: `[mod]` `name` and `summary`, and per
/// `[settings.<key>]` its `label`, `description` and `choices` (the option labels: a list in option order, or a
/// table by option). A locale file wins over a translation written inline in `mod.toml`. What a file gets wrong is
/// skipped and noted in [`Manifest::locale_issues`]; the rest of the file, and the mod, are unaffected.
fn apply_locales(m: &mut Manifest, files: impl IntoIterator<Item = (String, Result<Vec<u8>, String>)>) {
    for (path, bytes) in files {
        let mut note = |what: String| m.locale_issues.push(format!("{path}: {what}"));
        let file = path.rsplit('/').next().unwrap_or_default();
        let tag = file.strip_suffix(".toml").unwrap_or(file);
        if !valid_locale_tag(tag) {
            note("the file name is not a locale tag such as pt-BR.toml".into());
            continue;
        }
        let text = match bytes.map(String::from_utf8) {
            Ok(Ok(text)) => text,
            Ok(Err(_)) => {
                note("not UTF-8".into());
                continue;
            }
            Err(e) => {
                note(e);
                continue;
            }
        };
        let table = match toml::from_str::<toml::Table>(&text) {
            Ok(t) => t,
            Err(e) => {
                note(format!("syntax: {}", e.message()));
                continue;
            }
        };
        let mut issues = Vec::new();
        overlay_locale(m, tag, &table, &mut issues);
        m.locale_issues.extend(issues.into_iter().map(|what| format!("{path}: {what}")));
    }
}

/// The text of one translated key, cleaned, or why it is skipped; an empty text counts as absent.
fn locale_text(value: &toml::Value, what: &str, limit: usize) -> Result<Option<String>, String> {
    match value.as_str() {
        Some(text) => Ok(Some(clean_text(text, limit)).filter(|t| !t.is_empty())),
        None => Err(format!("{what} must be a string")),
    }
}

/// Stores one translated text of the file under `tag` in `out` when the file has it, or notes why it is skipped.
fn put_text(
    out: &mut BTreeMap<String, String>,
    tag: &str,
    value: Option<&toml::Value>,
    what: &str,
    limit: usize,
    issues: &mut Vec<String>,
) {
    match value.map(|v| locale_text(v, what, limit)) {
        Some(Ok(Some(text))) => {
            out.insert(tag.to_owned(), text);
        }
        Some(Err(e)) => issues.push(e),
        Some(Ok(None)) | None => {}
    }
}

/// [`apply_locales`] for one parsed file of the locale `tag`.
fn overlay_locale(m: &mut Manifest, tag: &str, table: &toml::Table, issues: &mut Vec<String>) {
    match table.get("mod") {
        Some(toml::Value::Table(about)) => {
            put_text(&mut m.name_i18n, tag, about.get("name"), "[mod] name", LOCALE_LABEL_LIMIT, issues);
            put_text(&mut m.description_i18n, tag, about.get("summary"), "[mod] summary", LOCALE_TEXT_LIMIT, issues);
        }
        Some(_) => issues.push("[mod] must be a table".into()),
        None => {}
    }
    let settings = match table.get("settings") {
        Some(toml::Value::Table(settings)) => settings,
        Some(_) => {
            issues.push("[settings] must be a table".into());
            return;
        }
        None => return,
    };
    for (key, texts) in settings {
        let Some(field) = m.settings.iter_mut().find(|f| f.key == *key) else {
            issues.push(format!("settings.{key}: mod.toml has no such setting"));
            continue;
        };
        let Some(texts) = texts.as_table() else {
            issues.push(format!("settings.{key} must be a table"));
            continue;
        };
        let label = format!("settings.{key}.label");
        put_text(&mut field.label_i18n, tag, texts.get("label"), &label, LOCALE_LABEL_LIMIT, issues);
        let description = format!("settings.{key}.description");
        put_text(&mut field.description_i18n, tag, texts.get("description"), &description, LOCALE_TEXT_LIMIT, issues);
        if let Some(choices) = texts.get("choices") {
            match choice_labels(&field.kind, choices) {
                Ok(labels) => {
                    field.choices_i18n.insert(tag.to_owned(), labels);
                }
                Err(e) => issues.push(format!("settings.{key}.choices: {e}")),
            }
        }
    }
}

/// The translated label of each option of a choice setting, in option order: from a list with one label per
/// option, or from a table by option where an option left out keeps its own text.
fn choice_labels(kind: &FieldKind, choices: &toml::Value) -> Result<Vec<String>, String> {
    let FieldKind::Choice { options, .. } = kind else { return Err("only a choice setting has choices".into()) };
    let label = |v: &toml::Value| v.as_str().map(|t| clean_text(t, LOCALE_LABEL_LIMIT)).filter(|t| !t.is_empty());
    match choices {
        toml::Value::Array(list) => {
            if list.len() != options.len() {
                return Err(format!("{} labels for {} options", list.len(), options.len()));
            }
            list.iter().map(|v| label(v).ok_or_else(|| "each label must be a non-empty string".to_owned())).collect()
        }
        toml::Value::Table(by_option) => {
            if let Some(unknown) = by_option.keys().find(|k| !options.contains(k)) {
                return Err(format!("{unknown:?} is not one of the options"));
            }
            options
                .iter()
                .map(|o| match by_option.get(o) {
                    Some(v) => label(v).ok_or_else(|| format!("the label of {o:?} must be a non-empty string")),
                    None => Ok(o.clone()),
                })
                .collect()
        }
        _ => Err("expected a list of labels in option order, or a table by option".into()),
    }
}

/// The engine build the native mods must match (`[native] build` = `avenue` `CARGO_PKG_VERSION`).
pub fn engine_build(repo: Option<&Path>) -> Option<String> {
    let text = std::fs::read_to_string(repo?.join("crates/avenue/Cargo.toml")).ok()?;
    let doc: toml::Table = toml::from_str(&text).ok()?;
    doc.get("package")?.get("version")?.as_str().map(str::to_owned)
}

/// The whole Mods page for one settings folder.
pub fn list(repo: Option<&Path>, mods_dir: &Path, settings_dir: &Path, profile_mods_enabled: bool) -> ModList {
    let mut problems = Vec::new();
    let (choices, choices_error) = match load_choices(settings_dir) {
        Ok(c) => (c, None),
        Err(e) => (Choices::default(), Some(e)),
    };
    let build = engine_build(repo);
    // No consent file yet: what is already on is grandfathered (`enforce_consent` records it at launch).
    let consent = load_consent(settings_dir);
    let origins = load_origins(mods_dir);
    let mut found: Vec<(Manifest, Source)> = Vec::new();
    let mut packages: BTreeMap<String, String> = BTreeMap::new();

    for (path, text) in linked_manifests(repo) {
        match text.and_then(|t| parse_manifest(&t)) {
            Ok(m) if m.kind != "native" => {
                problems.push(Problem { path, message: "a linked mod must be kind = \"native\"".into() })
            }
            Ok(mut m) => {
                // A linked mod is a folder of the repository: its translations are files next to its `mod.toml`.
                if repo.is_some() {
                    apply_locales(&mut m, locale_files_of_dir(Path::new(&path)));
                }
                push(&mut found, &mut problems, m, Source::Linked { path })
            }
            Err(message) => problems.push(Problem { path, message }),
        }
    }

    if let Ok(entries) = std::fs::read_dir(mods_dir) {
        let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
        paths.sort_by(|a, b| a.as_os_str().as_encoded_bytes().cmp(b.as_os_str().as_encoded_bytes()));
        for path in paths {
            let shown = path.display().to_string();
            if path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.')) {
                continue;
            }
            if path.is_dir() {
                let hint = if path.join(MANIFEST_FILE).is_file() {
                    "an unpacked mod folder: the engine loads only .citymod packages (zip the folder's files)"
                } else {
                    "not a package"
                };
                problems.push(Problem { path: shown, message: hint.into() });
                continue;
            }
            if path.extension().is_none_or(|e| e != PACKAGE_EXTENSION) {
                continue;
            }
            match read_package_manifest(&path) {
                Ok(m) => {
                    let linked = found.iter().any(|(f, s)| f.id == m.id && matches!(s, Source::Linked { .. }));
                    if m.kind == "native" && linked {
                        packages.entry(m.id.clone()).or_insert(shown);
                    } else {
                        push(&mut found, &mut problems, m, Source::Archive { path: shown });
                    }
                }
                Err(message) => problems.push(Problem { path: shown, message }),
            }
        }
    }

    let versions: BTreeMap<String, String> = found.iter().map(|(m, _)| (m.id.clone(), m.version.clone())).collect();
    let mods = found
        .into_iter()
        .map(|(m, source)| {
            let settings_file = settings_dir.join(format!("{}.toml", m.id));
            let saved = std::fs::read_to_string(&settings_file).ok();
            let (schema_source, schema) = if !m.settings.is_empty() {
                ("manifest", m.settings.clone())
            } else {
                match saved.as_deref().and_then(|t| toml::from_str::<toml::Table>(t).ok()) {
                    Some(t) if !t.is_empty() => ("inferred", inferred_schema(&t)),
                    _ => ("none", Vec::new()),
                }
            };
            let (values, settings_issues) = match &saved {
                Some(t) => read_values(&schema, t),
                None => read_values(&schema, ""),
            };
            let is_native = m.kind == "native";
            let linked = matches!(source, Source::Linked { .. });
            let enabled = choices.enabled.contains(&m.id);
            let consented = linked
                || match &consent {
                    Some(keys) => keys.contains(&m.consent_key),
                    None => enabled,
                };
            let origin = match &source {
                Source::Linked { .. } => Origin::BuiltIn,
                Source::Archive { path } => package_origin(Path::new(path), &m, &origins),
            };
            ModInfo {
                consented,
                consent_missing: enabled && !consented,
                origin,
                curated: origin.curated(),
                needs_confirmation: (is_native && !origin.curated()) || !consented,
                trust_key: m.trust_key(),
                enabled,
                trusted: choices.trusted.contains(&m.trust_key()),
                needs_trust: is_native,
                build_ok: match (&m.native_build, &build) {
                    (Some(want), Some(have)) => Some(want == have),
                    _ => None,
                },
                not_built: is_native && !linked,
                build_state: native_build_state(&m, linked, &[], &NativeTarget::current()),
                schema_source: schema_source.into(),
                schema,
                values,
                settings_file: settings_file.display().to_string(),
                settings_issues,
                package: packages.get(&m.id).cloned(),
                missing_dependencies: missing_dependencies(&m, &versions),
                incompatible: None,
                source,
                manifest: m,
            }
        })
        .collect();

    ModList {
        mods,
        problems,
        mods_dir: mods_dir.display().to_string(),
        settings_dir: settings_dir.display().to_string(),
        choices_error,
        profile_mods_enabled,
        ui_themes: ui_themes(repo, mods_dir),
        plugins_dir: None,
        legacy_plugins: Vec::new(),
        mods_profile: crate::mods_profile::ModsProfile::default(),
    }
}

/// `Catalog::push`: a repeated id is a duplicate, the first one stays.
fn push(found: &mut Vec<(Manifest, Source)>, problems: &mut Vec<Problem>, m: Manifest, source: Source) {
    let describe = |s: &Source| match s {
        Source::Linked { .. } => "a linked mod".to_owned(),
        Source::Archive { path } => path.clone(),
    };
    if let Some((_, first)) = found.iter().find(|(f, _)| f.id == m.id) {
        problems.push(Problem {
            path: describe(&source),
            message: format!("duplicate id {}: already provided by {}", m.id, describe(first)),
        });
    } else {
        found.push((m, source));
    }
}

// ---------------------------------------------------------------------------------------------------------
// UI themes
// ---------------------------------------------------------------------------------------------------------

/// The engine's built-in HUD theme (`--ui-theme default`); a theme folder `extends` it unless it names another.
pub const DEFAULT_THEME: &str = "default";
/// The older name of [`DEFAULT_THEME`], still accepted in profiles and theme folders.
pub const CONSOLE_ALIAS: &str = "console";
/// The native classic UI: the game's own panels. Always the default.
pub const CLASSIC_THEME: &str = "classic";
/// The file that makes a folder a UI theme.
pub const THEME_FILE: &str = "theme.toml";

#[derive(Deserialize)]
struct RawTheme {
    id: String,
    #[serde(default)]
    name: String,
    kind: String,
    extends: Option<String>,
}

/// A HUD theme the player can pick for a profile.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UiTheme {
    pub id: String,
    pub name: String,
    /// The theme this one builds on (`--ui-theme` value of the engine); `default` for the built-in itself.
    pub base: String,
    /// The folder handed to the engine as `AVENUE_HTML_UI_DIR`; `None` for the built-in default theme.
    pub dir: Option<String>,
}

/// The theme `id` names: [`CONSOLE_ALIAS`] is the built-in default theme; any other id is itself.
pub fn canonical_theme(id: &str) -> &str {
    if id == CONSOLE_ALIAS { DEFAULT_THEME } else { id }
}

fn read_theme(dir: &Path) -> Option<UiTheme> {
    let text = std::fs::read_to_string(dir.join(THEME_FILE)).ok()?;
    let raw: RawTheme = toml::from_str(&text).ok()?;
    if raw.kind != "ui-theme" || !valid_id(&raw.id) || raw.id == CLASSIC_THEME || raw.id == CONSOLE_ALIAS {
        return None;
    }
    let name = if raw.name.trim().is_empty() { raw.id.clone() } else { raw.name };
    Some(UiTheme {
        id: raw.id,
        name,
        base: raw
            .extends
            .filter(|e| valid_id(e))
            .map_or_else(|| DEFAULT_THEME.to_owned(), |e| canonical_theme(&e).to_owned()),
        dir: Some(dir.display().to_string()),
    })
}

/// Every HUD theme found: the built-in default theme, then the `theme/` folder of each mod and example mod of the
/// repository (`mods/`, `examples/mods/`) and each folder of the mods folder that holds a `theme.toml` (itself or in
/// `theme/`). A repeated id keeps the first.
pub fn ui_themes(repo: Option<&Path>, mods_dir: &Path) -> Vec<UiTheme> {
    let mut out =
        vec![UiTheme { id: DEFAULT_THEME.into(), name: "Default".into(), base: DEFAULT_THEME.into(), dir: None }];
    let mut roots: Vec<PathBuf> = Vec::new();
    let repo_dirs = repo.into_iter().flat_map(|r| [r.join("mods"), r.join("examples/mods")]);
    for parent in repo_dirs.chain([mods_dir.to_path_buf()]) {
        let Ok(entries) = std::fs::read_dir(&parent) else { continue };
        let mut dirs: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for d in dirs {
            roots.push(d.join("theme"));
            roots.push(d);
        }
    }
    for dir in roots {
        if let Some(t) = read_theme(&dir)
            && !out.iter().any(|o| o.id == t.id)
        {
            out.push(t);
        }
    }
    out
}

/// The `--ui-theme` value and the theme folder (`AVENUE_HTML_UI_DIR`) a profile launches with. The classic UI
/// is the default: it is used for an empty, unknown or `classic` choice, and a custom folder wins over the list.
/// `console`, the default theme's older name, picks the default theme.
pub fn resolve_ui_theme(choice: &str, custom_dir: Option<&str>, themes: &[UiTheme]) -> (String, Option<String>) {
    let choice = canonical_theme(choice.trim());
    if choice.is_empty() || choice.eq_ignore_ascii_case(CLASSIC_THEME) {
        return (CLASSIC_THEME.into(), None);
    }
    if let Some(dir) = custom_dir.map(str::trim).filter(|d| !d.is_empty()) {
        return (choice.to_owned(), Some(dir.to_owned()));
    }
    match themes.iter().find(|t| t.id == choice) {
        Some(t) => (t.base.clone(), t.dir.clone()),
        None => (CLASSIC_THEME.into(), None),
    }
}

/// The mod and its schema, or why it cannot be edited.
pub fn find<'a>(list: &'a ModList, id: &str) -> Result<&'a ModInfo, String> {
    list.mods.iter().find(|m| m.manifest.id == id).ok_or_else(|| format!("no mod {id:?}"))
}

/// Writes `<settings>/<id>.toml` from the page's values (checked strictly, like the in-game page).
pub fn save_values(settings_dir: &Path, info: &ModInfo, values: &JsonValues) -> Result<JsonValues, String> {
    if info.schema.is_empty() {
        return Err(format!("{} has no settings the launcher knows", info.manifest.name));
    }
    let text = values_to_toml(&info.schema, values)?;
    write_atomic(&settings_dir.join(format!("{}.toml", info.manifest.id)), &text)?;
    Ok(read_values(&info.schema, &text).0)
}

/// Removes `<settings>/<id>.toml`: no file is every setting at its default (`Values::load`).
pub fn reset_values(settings_dir: &Path, info: &ModInfo) -> Result<JsonValues, String> {
    let path = settings_dir.join(format!("{}.toml", info.manifest.id));
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("{}: {e}", path.display())),
    }
    Ok(read_values(&info.schema, "").0)
}

// ---------------------------------------------------------------------------------------------------------
// Consent
// ---------------------------------------------------------------------------------------------------------

/// The launcher's own record of what the player confirmed, next to `choices.toml` (the engine's file has no room
/// for it). Not a valid id, so no mod's settings file can be this one.
pub const CONSENT_FILE: &str = ".avenue-consent.toml";

#[derive(Default, Serialize, Deserialize)]
struct ConsentFile {
    #[serde(default)]
    allowed: BTreeSet<String>,
}

/// The consent keys the player confirmed in this settings folder. `None`: no record yet. A record that does not
/// parse is an empty one (nothing is confirmed), never a reason to trust more.
pub fn load_consent(settings_dir: &Path) -> Option<BTreeSet<String>> {
    let text = match std::fs::read_to_string(settings_dir.join(CONSENT_FILE)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => return Some(BTreeSet::new()),
    };
    Some(toml::from_str::<ConsentFile>(&text).map(|f| f.allowed).unwrap_or_default())
}

fn save_consent(settings_dir: &Path, allowed: BTreeSet<String>) -> Result<(), String> {
    std::fs::create_dir_all(settings_dir).map_err(|e| format!("{}: {e}", settings_dir.display()))?;
    let text = toml::to_string(&ConsentFile { allowed }).map_err(|e| e.to_string())?;
    write_atomic(&settings_dir.join(CONSENT_FILE), &text)
}

/// Records that the player confirmed the package with this consent key.
pub fn grant_consent(settings_dir: &Path, key: &str) -> Result<(), String> {
    let _turn = turn(&CONSENT_TURN);
    let mut allowed = load_consent(settings_dir).unwrap_or_default();
    allowed.insert(key.to_owned());
    save_consent(settings_dir, allowed)
}

/// Forgets the confirmation of these consent keys. Without a record there is nothing to forget.
pub fn revoke_consent(settings_dir: &Path, keys: &BTreeSet<String>) -> Result<(), String> {
    let _turn = turn(&CONSENT_TURN);
    let Some(mut allowed) = load_consent(settings_dir) else { return Ok(()) };
    let before = allowed.len();
    allowed.retain(|k| !keys.contains(k));
    if allowed.len() == before { Ok(()) } else { save_consent(settings_dir, allowed) }
}

/// Turns off every package mod whose current package the player never confirmed (a replaced package, or one that
/// asks for other capabilities), so a file dropped over an enabled mod never inherits its `enabled`. Without a
/// record yet, what is on now is recorded as confirmed. Returns the ids turned off.
pub fn enforce_consent(repo: Option<&Path>, mods_dir: &Path, settings_dir: &Path) -> Result<Vec<String>, String> {
    let _choices_turn = turn(&CHOICES_TURN);
    let Ok(mut choices) = load_choices(settings_dir) else { return Ok(Vec::new()) };
    let listed = list(repo, mods_dir, settings_dir, true);
    let consent_turn = turn(&CONSENT_TURN);
    let allowed = match load_consent(settings_dir) {
        Some(keys) => keys,
        None => {
            let keys: BTreeSet<String> = listed
                .mods
                .iter()
                .filter(|m| m.enabled && matches!(m.source, Source::Archive { .. }))
                .map(|m| m.manifest.consent_key.clone())
                .collect();
            save_consent(settings_dir, keys.clone())?;
            keys
        }
    };
    drop(consent_turn);
    let mut off = Vec::new();
    for m in &listed.mods {
        if m.enabled && matches!(m.source, Source::Archive { .. }) && !allowed.contains(&m.manifest.consent_key) {
            choices.enabled.remove(&m.manifest.id);
            off.push(m.manifest.id.clone());
        }
    }
    if !off.is_empty() {
        save_choices(settings_dir, &choices)?;
    }
    Ok(off)
}

// ---------------------------------------------------------------------------------------------------------
// Origin
// ---------------------------------------------------------------------------------------------------------

/// Who vouches for a mod's code. Built-in and verified mods are curated: Avenue built or reviewed their source, so
/// turning one on trusts it at once. Native code from anywhere else asks the player first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    /// Compiled into the engine from Avenue's own source.
    BuiltIn,
    /// Installed from the registry, whose team reviewed this exact package.
    Verified,
    /// Installed from the registry without a review.
    Unverified,
    /// A file from outside the store: picked, dropped on the window, or copied into the mods folder by hand.
    Local,
}

impl Origin {
    pub fn curated(self) -> bool {
        matches!(self, Origin::BuiltIn | Origin::Verified)
    }

    /// The registry installed exactly these bytes, reviewed or not: the only packages a registry release may
    /// replace on its own.
    pub fn from_registry(self) -> bool {
        matches!(self, Origin::Verified | Origin::Unverified)
    }
}

/// The launcher's record of the packages it installed from the registry, in the mods folder. A dot file: the
/// engine and the Mods page skip it, and it is not a valid mod id.
pub const ORIGIN_FILE: &str = ".avenue-origin.toml";

/// One registry install: the bytes it wrote and whether the registry had reviewed them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct OriginEntry {
    version: String,
    sha256: String,
    size: u64,
    verified: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct OriginFile {
    #[serde(default)]
    packages: BTreeMap<String, OriginEntry>,
}

/// The registry installs by mod id. A missing or damaged record vouches for nothing.
fn load_origins(mods_dir: &Path) -> BTreeMap<String, OriginEntry> {
    std::fs::read_to_string(mods_dir.join(ORIGIN_FILE))
        .ok()
        .and_then(|t| toml::from_str::<OriginFile>(&t).ok())
        .map(|f| f.packages)
        .unwrap_or_default()
}

fn save_origins(mods_dir: &Path, packages: BTreeMap<String, OriginEntry>) -> Result<(), String> {
    let text = toml::to_string(&OriginFile { packages }).map_err(|e| e.to_string())?;
    write_atomic(&mods_dir.join(ORIGIN_FILE), &text)
}

/// Records that the registry installed `manifest`'s package (`sha256`, `size` bytes), reviewed or not. It replaces
/// what an earlier install of the same mod recorded.
pub fn record_origin(
    mods_dir: &Path,
    manifest: &Manifest,
    sha256: &str,
    size: u64,
    verified: bool,
) -> Result<(), String> {
    let _turn = turn(&ORIGIN_TURN);
    let mut packages = load_origins(mods_dir);
    let entry = OriginEntry { version: manifest.version.clone(), sha256: sha256.to_ascii_lowercase(), size, verified };
    packages.insert(manifest.id.clone(), entry);
    save_origins(mods_dir, packages)
}

/// Forgets the registry install of `id`: its package counts as a local file from now on.
pub fn forget_origin(mods_dir: &Path, id: &str) -> Result<(), String> {
    let _turn = turn(&ORIGIN_TURN);
    let mut packages = load_origins(mods_dir);
    if packages.remove(id).is_some() { save_origins(mods_dir, packages) } else { Ok(()) }
}

#[cfg(test)]
thread_local! {
    /// How many packages this thread read and hashed (the cache test counts them).
    static ORIGIN_HASHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The SHA-256 of each package hashed so far, with the length and change time the file had then.
type DigestCache = BTreeMap<PathBuf, (u64, std::time::SystemTime, String)>;
static PACKAGE_DIGESTS: std::sync::Mutex<DigestCache> = std::sync::Mutex::new(BTreeMap::new());

/// The SHA-256 (lowercase hex) of a package file, or `None` when it cannot be read. A file whose length and change
/// time are the ones it had when it was last hashed is not read again: listing the mods runs on every switch and
/// settings save, and re-reading every package each time froze the launcher as the mod count grew. A file without
/// a change time (an unusual file system) is always hashed.
pub fn package_digest(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let stamp = meta.modified().ok().map(|time| (meta.len(), time));
    let cached = |digests: &DigestCache| {
        let (len, time) = stamp?;
        digests.get(path).filter(|(l, t, _)| (*l, *t) == (len, time)).map(|(_, _, digest)| digest.clone())
    };
    if let Some(digest) = cached(&PACKAGE_DIGESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)) {
        return Some(digest);
    }
    #[cfg(test)]
    ORIGIN_HASHES.with(|n| n.set(n.get() + 1));
    let digest = crate::registry::sha256_hex(&std::fs::read(path).ok()?);
    if let Some((len, time)) = stamp {
        let mut digests = PACKAGE_DIGESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        digests.insert(path.to_path_buf(), (len, time, digest.clone()));
    }
    Some(digest)
}

/// A package's origin: the registry's verdict while the file holds exactly the bytes the registry installed, else
/// a local file (replaced, edited, or never installed by the launcher).
fn package_origin(path: &Path, m: &Manifest, origins: &BTreeMap<String, OriginEntry>) -> Origin {
    let Some(entry) = origins.get(&m.id).filter(|e| e.version == m.version) else { return Origin::Local };
    if std::fs::metadata(path).map(|meta| meta.len()).ok() != Some(entry.size) {
        return Origin::Local;
    }
    match package_digest(path) {
        Some(digest) if digest == entry.sha256 => {
            if entry.verified {
                Origin::Verified
            } else {
                Origin::Unverified
            }
        }
        _ => Origin::Local,
    }
}

// ---------------------------------------------------------------------------------------------------------
// On and off
// ---------------------------------------------------------------------------------------------------------

/// Turns a mod on or off with one write of `choices.toml`, so the engine never sees a mod that is on but waiting.
///
/// On: a native mod is trusted for this exact version in the same write (the engine runs native code only when it
/// is trusted). A mod with [`ModInfo::needs_confirmation`] turns on only with `confirmed`, which also records the
/// player's confirmation of its package. Off: the mod is disabled, and a native mod that is not curated loses its
/// trust, so turning it on again asks again.
pub fn set_enabled(list: &ModList, settings_dir: &Path, id: &str, on: bool, confirmed: bool) -> Result<(), String> {
    if let Some(e) = &list.choices_error {
        return Err(format!("The choices file does not parse, fix or delete it first: {e}"));
    }
    let info = find(list, id)?;
    let _turn = turn(&CHOICES_TURN);
    let mut c = load_choices(settings_dir)?;
    if on {
        if info.needs_confirmation && !confirmed {
            return Err(format!("{} needs your confirmation before it turns on", info.manifest.name));
        }
        if !info.consented {
            grant_consent(settings_dir, &info.manifest.consent_key)?;
        }
        c.enabled.insert(info.manifest.id.clone());
        if info.needs_trust {
            c.trusted.insert(info.trust_key.clone());
        }
    } else {
        c.enabled.remove(&info.manifest.id);
        if info.needs_trust && !info.curated {
            c.trusted.remove(&info.trust_key);
        }
    }
    save_choices(settings_dir, &c)
}

/// Clears the half-on state the engine refuses (`Refused::NeedsTrust`): an enabled curated native mod gets its
/// trust, and an enabled native mod the player never confirmed turns off. Returns the ids it changed.
pub fn reconcile_trust(list: &ModList, settings_dir: &Path) -> Result<Vec<String>, String> {
    if list.choices_error.is_some() || !list.profile_mods_enabled {
        return Ok(Vec::new());
    }
    let half_on: Vec<&ModInfo> = list.mods.iter().filter(|m| m.enabled && m.needs_trust && !m.trusted).collect();
    if half_on.is_empty() {
        return Ok(Vec::new());
    }
    let _turn = turn(&CHOICES_TURN);
    let mut c = load_choices(settings_dir)?;
    for m in &half_on {
        if m.curated {
            c.trusted.insert(m.trust_key.clone());
        } else {
            c.enabled.remove(&m.manifest.id);
        }
    }
    save_choices(settings_dir, &c)?;
    Ok(half_on.iter().map(|m| m.manifest.id.clone()).collect())
}

/// Writes `preset` into a settings folder that has no choices file yet: each built-in mod of the list on and
/// trusted. A folder with a choices file (the player's own choices, "nothing on" included) stays as it is, and so
/// does one when no mod of the preset is built into this engine. Returns the ids turned on.
pub fn seed_preset(list: &ModList, settings_dir: &Path, preset: &[&str]) -> Result<Vec<String>, String> {
    if preset.is_empty() || !list.profile_mods_enabled {
        return Ok(Vec::new());
    }
    let _turn = turn(&CHOICES_TURN);
    // Only a choices file known to be absent is a new folder: an error reading it is never a reason to write.
    if !matches!(settings_dir.join(CHOICES_FILE).try_exists(), Ok(false)) {
        return Ok(Vec::new());
    }
    let mut c = Choices::default();
    for m in list.mods.iter().filter(|m| m.origin == Origin::BuiltIn && preset.contains(&m.manifest.id.as_str())) {
        c.enabled.insert(m.manifest.id.clone());
        if m.needs_trust {
            c.trusted.insert(m.trust_key.clone());
        }
    }
    if c.enabled.is_empty() {
        return Ok(Vec::new());
    }
    save_choices(settings_dir, &c)?;
    Ok(c.enabled.into_iter().collect())
}

/// Readies a profile's settings folder before the Mods page or the engine reads it: the profile's preset into a new
/// folder ([`seed_preset`]), then no mod left on but untrusted ([`reconcile_trust`]). Returns the ids it changed.
pub fn prepare_profile(
    repo: Option<&Path>,
    mods_dir: &Path,
    settings_dir: &Path,
    preset: &[&str],
) -> Result<Vec<String>, String> {
    let listed = list(repo, mods_dir, settings_dir, true);
    let mut changed = seed_preset(&listed, settings_dir, preset)?;
    let listed = if changed.is_empty() { listed } else { list(repo, mods_dir, settings_dir, true) };
    for id in reconcile_trust(&listed, settings_dir)? {
        if !changed.contains(&id) {
            changed.push(id);
        }
    }
    Ok(changed)
}

/// After an install the player confirmed: records that confirmation, then turns the mod on unless it still needs a
/// question of its own (native code Avenue did not review). Returns whether the mod is now on.
pub fn confirm_install(
    repo: Option<&Path>,
    mods_dir: &Path,
    settings_dir: &Path,
    manifest: &Manifest,
) -> Result<bool, String> {
    let listed = list(repo, mods_dir, settings_dir, true);
    if listed.choices_error.is_some() {
        return Err("the choices file does not parse".into());
    }
    find(&listed, &manifest.id)?;
    grant_consent(settings_dir, &manifest.consent_key)?;
    let listed = list(repo, mods_dir, settings_dir, true);
    if find(&listed, &manifest.id)?.needs_confirmation {
        return Ok(false);
    }
    set_enabled(&listed, settings_dir, &manifest.id, true, false)?;
    Ok(true)
}

/// Installs a package from outside the store after the player confirmed `consent_key` (the key shown in the
/// warning): the package is copied ([`install_package_checked`]), the confirmation recorded, and any registry
/// origin of that mod id forgotten, so the mod counts as a local file ([`Origin::Local`]) and native code in it
/// asks again before it turns on. The mod stays off.
pub fn install_local(src: &Path, mods_dir: &Path, settings_dir: &Path, consent_key: &str) -> Result<Manifest, String> {
    let m = install_package_checked(src, mods_dir, Some(settings_dir), Some(consent_key))?;
    forget_origin(mods_dir, &m.id)?;
    grant_consent(settings_dir, &m.consent_key)?;
    Ok(m)
}

/// How old a hidden `.part` file of the mods folder must be before an install removes it. An install writes its
/// part from memory and renames it within seconds, so a part this old was left by an install that was killed.
pub const STALE_PART_AGE: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Removes the hidden `.part` files of `mods_dir` (`.<name>.part`, `.registry-<digest>-<id>.part`) that are at
/// least [`STALE_PART_AGE`] old: leftovers of installs killed before their rename. A younger part may belong to
/// an install in progress and is kept; folders, links and every other file are never touched.
pub fn remove_stale_parts(mods_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(mods_dir) else { return };
    let now = std::time::SystemTime::now();
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.starts_with('.') || !name.ends_with(".part") {
            continue;
        }
        // The entry's own metadata: a link is not followed, and counts as no file.
        let Ok(meta) = entry.metadata() else { continue };
        let age = meta.modified().ok().and_then(|at| now.duration_since(at).ok());
        if meta.is_file() && age.is_some_and(|age| age >= STALE_PART_AGE) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The most bytes a content mod's package may have (plugin files and textures, no code).
const CONTENT_PACKAGE_LIMIT: u64 = 900 << 20;

/// The most bytes a wasm or native mod's package may have.
const CODE_PACKAGE_LIMIT: u64 = 128 << 20;

/// The biggest package the launcher reads from a path the player picked: the limit of the largest kind. Once the
/// manifest is read, the package is held to the limit of its own kind ([`check_package_size`]).
pub const LOCAL_PACKAGE_LIMIT: u64 = CONTENT_PACKAGE_LIMIT;

/// Refuses a package of `len` bytes that is larger than a mod of `kind` may be: 900 MiB for a content mod, 128 MiB
/// for a wasm or native one. These are the limits the engine and the registry scanner hold packages to.
fn check_package_size(len: u64, kind: &str) -> Result<(), String> {
    let limit = if kind == "content" { CONTENT_PACKAGE_LIMIT } else { CODE_PACKAGE_LIMIT };
    if len > limit {
        return Err(format!("the package is larger than {} MiB, the limit of a {kind} mod", limit >> 20));
    }
    Ok(())
}

/// Copies a `.citymod` into the mods folder after checking its manifest. It refuses to replace a package of
/// another mod with the same file name, and refuses a mod id another package of the folder already provides (a
/// second copy would shadow, or be shadowed by, the first one). Without a settings folder nothing else is touched.
pub fn install_package(src: &Path, mods_dir: &Path) -> Result<Manifest, String> {
    install_package_checked(src, mods_dir, None, None)
}

/// [`install_package`] for a package the player confirmed: `expected_consent` is the consent key shown in the
/// confirmation and must be the key of the bytes copied (the file may have changed since), and the mod's id is
/// dropped from the `enabled` of `settings_dir`, so a newly dropped file never silently inherits `enabled = true`.
pub fn install_package_checked(
    src: &Path,
    mods_dir: &Path,
    settings_dir: Option<&Path>,
    expected_consent: Option<&str>,
) -> Result<Manifest, String> {
    if src.extension().is_none_or(|e| e != PACKAGE_EXTENSION) {
        return Err(format!("not a .{PACKAGE_EXTENSION} file"));
    }
    let meta = std::fs::metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a file", src.display()));
    }
    if meta.len() > LOCAL_PACKAGE_LIMIT {
        return Err(format!("the package is larger than {} MiB", LOCAL_PACKAGE_LIMIT >> 20));
    }
    // Read once: the manifest that is checked and confirmed is the one of the bytes that get written.
    let bytes = std::fs::read(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let m = read_manifest_from(std::io::Cursor::new(&bytes))?;
    check_package_size(bytes.len() as u64, &m.kind)?;
    if let Some(key) = expected_consent {
        if m.consent_key != key {
            return Err("the package changed since it was shown to you; nothing was installed".into());
        }
    }
    std::fs::create_dir_all(mods_dir).map_err(|e| format!("{}: {e}", mods_dir.display()))?;
    let name = src.file_name().ok_or("no file name")?;
    let dest = mods_dir.join(name);
    if let Ok(entries) = std::fs::read_dir(mods_dir) {
        for path in entries.filter_map(Result::ok).map(|e| e.path()) {
            if path == dest || path.extension().is_none_or(|e| e != PACKAGE_EXTENSION) {
                continue;
            }
            if read_package_manifest(&path).is_ok_and(|other| other.id == m.id) {
                return Err(format!(
                    "{} already provides the mod {}; remove that package first (a second copy would shadow it)",
                    path.display(),
                    m.id
                ));
            }
        }
    }
    if dest.exists() {
        if let Ok(old) = read_package_manifest(&dest) {
            if old.id != m.id {
                return Err(format!("{} already holds the mod {}", dest.display(), old.id));
            }
        }
    }
    remove_stale_parts(mods_dir);
    let tmp = mods_dir.join(format!(".{}.part", name.to_string_lossy()));
    std::fs::write(&tmp, &bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    if let Err(e) = std::fs::rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    if let Some(dir) = settings_dir {
        // A choices file that does not parse is left as it is (the engine then runs with no mod on).
        if load_choices(dir).is_ok() {
            update_choices(dir, |c| c.enabled.remove(&m.id))?;
        }
    }
    Ok(m)
}

// ---------------------------------------------------------------------------------------------------------
// Legacy plugins
// ---------------------------------------------------------------------------------------------------------

/// Where a legacy plugin goes when the player turns it off: a folder next to `Plugins`, so the game's walk of
/// `Plugins` (and of every folder under it) never reaches it.
pub const DISABLED_PLUGINS_FOLDER: &str = "PluginsDisabled";
/// The extensions of classic plugin files, compared without regard to case.
pub const LEGACY_PLUGIN_EXTENSIONS: &[&str] = &["dat", "sc4lot", "sc4desc", "sc4model", "sc4plugin"];
/// How deep a legacy plugin folder is searched for plugin files.
const LEGACY_DEPTH_LIMIT: usize = 32;

/// A classic plugin the player placed by hand: one file or folder at the top of `Plugins/` (on) or of
/// `PluginsDisabled/` (off). Hidden entries and symbolic links are never listed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyPlugin {
    /// The file or folder name, which is also what [`set_legacy_plugin_enabled`] takes.
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    /// How many plugin files it holds: 1 for a file, the files under it for a folder.
    pub files: u32,
    /// The total size in bytes of those plugin files.
    pub size: u64,
    /// In `Plugins/`, where the game loads it.
    pub enabled: bool,
}

/// The `PluginsDisabled` folder that goes with `plugins_dir`.
pub fn disabled_plugins_dir(plugins_dir: &Path) -> Option<PathBuf> {
    Some(plugins_dir.parent()?.join(DISABLED_PLUGINS_FOLDER))
}

fn is_legacy_plugin_file(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| LEGACY_PLUGIN_EXTENSIONS.iter().any(|p| p.eq_ignore_ascii_case(e)))
}

/// The plugin files under `dir` and their total size. Hidden entries and symbolic links are skipped, never
/// followed, so the count stays inside the folder and a link loop cannot hang it.
fn plugin_files_under(dir: &Path, depth: usize) -> (u32, u64) {
    let (mut files, mut size) = (0u32, 0u64);
    if depth > LEGACY_DEPTH_LIMIT {
        return (files, size);
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return (files, size) };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Ok(kind) = entry.file_type() else { continue };
        if name.starts_with('.') || kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            let (f, s) = plugin_files_under(&entry.path(), depth + 1);
            files = files.saturating_add(f);
            size = size.saturating_add(s);
        } else if kind.is_file() && is_legacy_plugin_file(name) {
            files = files.saturating_add(1);
            size = size.saturating_add(entry.metadata().map_or(0, |m| m.len()));
        }
    }
    (files, size)
}

/// The legacy plugins at the top of `dir`, in the order the game loads them: by name compared in ASCII upper
/// case, ties by the raw bytes.
fn legacy_plugins_in(dir: &Path, enabled: bool) -> Vec<LegacyPlugin> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<LegacyPlugin> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let kind = entry.file_type().ok()?;
            if name.starts_with('.') || kind.is_symlink() {
                return None;
            }
            let path = entry.path();
            let (files, size) = if kind.is_dir() {
                plugin_files_under(&path, 1)
            } else if kind.is_file() && is_legacy_plugin_file(&name) {
                (1, entry.metadata().ok()?.len())
            } else {
                return None;
            };
            (files > 0).then(|| LegacyPlugin {
                name,
                path: path.display().to_string(),
                is_dir: kind.is_dir(),
                files,
                size,
                enabled,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        let upper = |s: &str| s.bytes().map(|c| c.to_ascii_uppercase()).collect::<Vec<u8>>();
        upper(&a.name).cmp(&upper(&b.name)).then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// The legacy plugins of `plugins_dir` (on), then those of its `PluginsDisabled` folder (off). Reads only:
/// a missing folder lists nothing and is not created.
pub fn legacy_plugins(plugins_dir: &Path) -> Vec<LegacyPlugin> {
    let mut out = legacy_plugins_in(plugins_dir, true);
    if let Some(disabled) = disabled_plugins_dir(plugins_dir) {
        out.extend(legacy_plugins_in(&disabled, false));
    }
    out
}

/// `name` if it is one plain, visible entry name: no separator, no `..`, no drive prefix, no control character.
fn plain_entry_name(name: &str) -> Result<&str, String> {
    let mut parts = Path::new(name).components();
    let single = matches!((parts.next(), parts.next()), (Some(std::path::Component::Normal(_)), None));
    let clean = !name.contains(['/', '\\', ':']) && !name.chars().any(char::is_control) && name.len() <= 255;
    if single && clean && !name.starts_with('.') {
        Ok(name)
    } else {
        Err(format!("{name:?} is not the name of a plugin in the plugins folder"))
    }
}

/// Where the legacy plugin `name` is: in `plugins_dir` when `enabled`, else in its `PluginsDisabled` folder.
/// Only a plugin file or a folder that is a direct entry of that folder counts; a symbolic link or a path is
/// refused.
pub fn legacy_plugin_path(plugins_dir: &Path, name: &str, enabled: bool) -> Result<PathBuf, String> {
    let name = plain_entry_name(name)?;
    let dir = if enabled {
        plugins_dir.to_path_buf()
    } else {
        disabled_plugins_dir(plugins_dir).ok_or("the plugins folder has no parent folder")?
    };
    let path = dir.join(name);
    let meta = std::fs::symlink_metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!("{} is a link; move it yourself", path.display()));
    }
    if !(meta.is_dir() || (meta.is_file() && is_legacy_plugin_file(name))) {
        return Err(format!("{} is not a plugin file or folder", path.display()));
    }
    Ok(path)
}

/// Turns the legacy plugin `name` on (moves it from `PluginsDisabled/` into `Plugins/`) or off (the other way),
/// and returns where it is now. Only a plugin file or a folder that is a direct entry of the source folder moves;
/// a symbolic link, a path, or an entry already present at the destination is refused and nothing changes. When the
/// two folders are on different drives the plugin is copied, checked and then removed from where it was.
pub fn set_legacy_plugin_enabled(plugins_dir: &Path, name: &str, on: bool) -> Result<PathBuf, String> {
    set_legacy_plugin_enabled_with(plugins_dir, name, on, |from, to| std::fs::rename(from, to))
}

/// [`set_legacy_plugin_enabled`] with the rename it tries first (tests make it fail the way a junction to another
/// drive does).
fn set_legacy_plugin_enabled_with(
    plugins_dir: &Path,
    name: &str,
    on: bool,
    rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> Result<PathBuf, String> {
    let src = legacy_plugin_path(plugins_dir, name, !on)?;
    let disabled = disabled_plugins_dir(plugins_dir).ok_or("the plugins folder has no parent folder")?;
    let to = if on { plugins_dir.to_path_buf() } else { disabled };
    let dest = to.join(name);
    if std::fs::symlink_metadata(&dest).is_ok() {
        return Err(format!("{} is already in {}", name, to.display()));
    }
    std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
    match rename(&src, &dest) {
        Ok(()) => {}
        // `Plugins` is a junction or a link to another drive: a rename cannot cross it, a checked copy can.
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => move_by_copy(&src, &dest)?,
        Err(e) => return Err(format!("{}: {e}", src.display())),
    }
    Ok(dest)
}

/// Moves `src` (a file or a folder) to `dest` on another drive: copies it, checks the copy byte for byte, and only
/// then removes the original. A folder holding a symbolic link is refused (a copy would not keep the link), and a
/// copy that fails or does not match is removed again, leaving the original as it was.
fn move_by_copy(src: &Path, dest: &Path) -> Result<(), String> {
    if let Some(link) = first_symlink(src) {
        return Err(format!(
            "{} holds a symbolic link ({}), which cannot be copied to another drive; move it yourself",
            src.display(),
            link.display()
        ));
    }
    let copied = copy_tree(src, dest).and_then(|()| match same_tree(src, dest) {
        Ok(true) => Ok(()),
        Ok(false) => Err(std::io::Error::other("the copy does not match the original")),
        Err(e) => Err(e),
    });
    if let Err(e) = copied {
        let _ = if dest.is_dir() { std::fs::remove_dir_all(dest) } else { std::fs::remove_file(dest) };
        return Err(format!("{} could not be copied to {}: {e}", src.display(), dest.display()));
    }
    let removed = if src.is_dir() { std::fs::remove_dir_all(src) } else { std::fs::remove_file(src) };
    removed.map_err(|e| {
        format!(
            "{} was copied to {}, but the original could not be removed ({e}); remove it yourself",
            src.display(),
            dest.display()
        )
    })
}

/// The first symbolic link at or inside `path`, if any.
fn first_symlink(path: &Path) -> Option<PathBuf> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() {
        return Some(path.to_path_buf());
    }
    if !meta.is_dir() {
        return None;
    }
    std::fs::read_dir(path).ok()?.filter_map(Result::ok).find_map(|e| first_symlink(&e.path()))
}

/// Copies the file or folder `src` to `dest` (which does not exist yet), empty folders included.
fn copy_tree(src: &Path, dest: &Path) -> std::io::Result<()> {
    if !std::fs::symlink_metadata(src)?.is_dir() {
        return std::fs::copy(src, dest).map(drop);
    }
    std::fs::create_dir(dest)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        copy_tree(&entry.path(), &dest.join(entry.file_name()))?;
    }
    Ok(())
}

/// Whether `a` and `b` hold the same folders and files with the same bytes.
fn same_tree(a: &Path, b: &Path) -> std::io::Result<bool> {
    let (ma, mb) = (std::fs::symlink_metadata(a)?, std::fs::symlink_metadata(b)?);
    if ma.is_dir() != mb.is_dir() {
        return Ok(false);
    }
    if !ma.is_dir() {
        return same_bytes(a, b);
    }
    let names = |dir: &Path| -> std::io::Result<Vec<std::ffi::OsString>> {
        let mut names = std::fs::read_dir(dir)?.map(|e| e.map(|e| e.file_name())).collect::<Result<Vec<_>, _>>()?;
        names.sort();
        Ok(names)
    };
    let (na, nb) = (names(a)?, names(b)?);
    if na != nb {
        return Ok(false);
    }
    for name in na {
        if !same_tree(&a.join(&name), &b.join(&name))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether two files hold the same bytes, read a block at a time.
fn same_bytes(a: &Path, b: &Path) -> std::io::Result<bool> {
    let (mut fa, mut fb) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    if fa.metadata()?.len() != fb.metadata()?.len() {
        return Ok(false);
    }
    let (mut ba, mut bb) = (vec![0u8; 64 << 10], vec![0u8; 64 << 10]);
    loop {
        let n = fa.read(&mut ba)?;
        if n == 0 {
            return Ok(fb.read(&mut bb[..1])? == 0);
        }
        fb.read_exact(&mut bb[..n])?;
        if ba[..n] != bb[..n] {
            return Ok(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example mod with every kind of setting (`examples/mods/monthly_report`); the game does not link it.
    const MONTHLY_REPORT: &str = include_str!("../../../examples/mods/monthly_report/mod.toml");

    /// Inline fixtures shaped like the standalone official mods' manifests.
    const FIXES_FIXTURE: &str = "id = \"community_fixes\"\nname = \"Community Fixes\"\nversion = \"0.1.2\"\n\
        api = \"1.0\"\nkind = \"wasm\"\n[settings.b0401_no_commute_loop]\nkind = \"bool\"\ndefault = true\n";
    const NAM_FIXTURE: &str = "id = \"nam\"\nname = \"NAM\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\n\
        [dependencies.community_fixes]\nversion = \"^0.1\"\nsettings = { b0401_no_commute_loop = true }\n\
        [settings.nam_dll_version]\nkind = \"string\"\ndefault = \"1.3.1\"\nmax_len = 16\n";

    /// Every `examples/mods/*/mod.toml` of the repository parses: a manifest the launcher cannot read is drift.
    #[test]
    fn every_example_manifest_parses() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut seen = Vec::new();
        for entry in std::fs::read_dir(repo.join("examples/mods")).expect("the folder").filter_map(Result::ok) {
            let file = entry.path().join(MANIFEST_FILE);
            if !file.is_file() {
                continue;
            }
            let text = std::fs::read_to_string(&file).unwrap();
            let m = parse_manifest(&text).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
            assert_eq!(entry.file_name().to_string_lossy(), m.id, "the folder is named after the id");
            seen.push(m.id);
        }
        seen.sort();
        assert_eq!(seen, ["monthly_report", "save_stamp_demo", "template", "ui_examples"]);
    }

    /// The pure vanilla engine links no mods: without a repository the launcher lists none.
    #[test]
    fn the_pure_vanilla_engine_links_no_mods() {
        assert!(BUNDLED_LINKED.is_empty());
        assert!(linked_manifests(None).is_empty());
    }

    #[test]
    fn the_enhanced_preset_leaves_saves_breaking_mods_off() {
        for left_out in ["giant_city", "nam"] {
            assert!(!ENHANCED_PRESET.contains(&left_out), "{left_out}");
        }
    }

    #[test]
    fn manifests_read_settings_and_pins_from_inline_fixtures() {
        let nam = parse_manifest(NAM_FIXTURE).unwrap();
        let fixes = parse_manifest(FIXES_FIXTURE).unwrap();
        assert!(!nam.settings.is_empty() && !fixes.settings.is_empty());
        let wanted = semver::VersionReq::parse(&nam.dependencies["community_fixes"]).unwrap();
        assert!(wanted.matches(&semver::Version::parse(&fixes.version).unwrap()));
        assert_eq!(nam.pinned["community_fixes"]["b0401_no_commute_loop"], "true");
        let report = parse_manifest(MONTHLY_REPORT).unwrap();
        let keys: Vec<_> = report.settings.iter().map(|f| f.key.as_str()).collect();
        assert_eq!(keys, ["enabled", "every", "style", "prefix"], "file order");
    }

    #[test]
    fn table_dependencies_pin_settings_and_conflicts_are_listed() {
        let text = "id = \"p\"\nname = \"P\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\n\
            conflicts = [\"old\"]\n[dependencies]\nlib = \"^1.2\"\n\
            [dependencies.community_fixes]\nversion = \">=0.1\"\nsettings = { some_fix = true, max_vehicles = 200 }\n";
        let m = parse_manifest(text).unwrap();
        assert_eq!((m.dependencies["lib"].as_str(), m.dependencies["community_fixes"].as_str()), ("^1.2", ">=0.1"));
        assert!(!m.pinned.contains_key("lib"), "a string requirement pins nothing");
        assert_eq!(m.pinned["community_fixes"]["some_fix"], "true");
        assert_eq!(m.pinned["community_fixes"]["max_vehicles"], "200");
        assert_eq!(m.conflicts, ["old"]);
        let clash = text.replace("conflicts = [\"old\"]", "conflicts = [\"lib\"]");
        assert!(parse_manifest(&clash).unwrap_err().contains("both a dependency and a conflict"));
    }

    #[test]
    fn a_ui_mod_manifest_and_forward_fields_are_accepted() {
        let text = "id = \"u\"\nname = \"U\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"wasm\"\n\
            capabilities = [\"ui\", \"shaders\"]\nfuture_field = 3\n\
            [dependencies]\nother = \"^1\"\nfixes = { version = \"^0.1\" }\n\
            [ui]\n[[ui.fragment]]\nslot = \"key-bar\"\nentry = \"a.html\"\n\
            [[shader]]\nslot = \"fog\"\nfile = \"fog.wgsl\"\n\
            [settings.level]\nkind = \"int\"\ndefault = 1\nmin = 0\nmax = 3\nfuture = true\n";
        let m = parse_manifest(text).unwrap();
        assert_eq!((m.ui_fragments, m.shaders.len(), m.settings.len()), (1, 1, 1));
        assert_eq!(m.dependencies.len(), 2);
    }

    #[test]
    fn themes_of_the_repository_are_found_and_classic_is_the_default() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let themes = ui_themes(Some(&repo), Path::new("/nonexistent"));
        assert_eq!((themes[0].id.as_str(), themes[0].name.as_str()), ("default", "Default"));
        let examples = themes.iter().find(|t| t.id == "ui_examples").expect("the example theme");
        assert_eq!(examples.base, "default");
        assert_eq!((canonical_theme("console"), canonical_theme("mine")), ("default", "mine"), "the older name");
        assert!(examples.dir.as_deref().is_some_and(|d| d.ends_with("theme")));
        assert_eq!(resolve_ui_theme("", None, &themes), ("classic".into(), None));
        assert_eq!(resolve_ui_theme("Classic", Some("/x"), &themes), ("classic".into(), None));
        assert_eq!(resolve_ui_theme("default", None, &themes), ("default".into(), None));
        assert_eq!(resolve_ui_theme("console", None, &themes), ("default".into(), None), "the older name");
        assert_eq!(resolve_ui_theme("ui_examples", None, &themes), ("default".into(), examples.dir.clone()));
        assert_eq!(resolve_ui_theme("gone", None, &themes), ("classic".into(), None), "unknown falls back to classic");
        assert_eq!(resolve_ui_theme("mine", Some("/t"), &themes), ("mine".into(), Some("/t".into())));
    }

    #[test]
    fn manifest_rules_match_sc4mods() {
        let min = "id = \"m\"\nname = \"M\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n";
        assert!(parse_manifest(min).is_ok());
        assert!(parse_manifest(&format!("{min}future = 1")).is_ok(), "unknown fields are ignored");
        assert!(parse_manifest(&min.replace("1.0", "2.0")).unwrap_err().contains("serves"));
        assert!(parse_manifest(&min.replace("content", "native")).is_err(), "native needs [native]");
        assert!(parse_manifest(&format!("{min}conflicts = [\"m\"]")).is_err());
        assert!(parse_manifest(&min.replace("\"m\"", "\"Bad Id\"")).is_err());
    }

    #[test]
    fn values_round_trip_like_the_engine() {
        let schema = parse_manifest(MONTHLY_REPORT).unwrap().settings;
        let (mut v, issues) = read_values(&schema, "");
        assert!(issues.is_empty());
        v.insert("style".into(), "long".into());
        v.insert("every".into(), 3.into());
        let text = values_to_toml(&schema, &v).unwrap();
        assert_eq!(text, "enabled = true\nevery = 3\nstyle = \"long\"\nprefix = \"Month\"\n");
        let (back, issues) = read_values(&schema, "every = 99\nstyle = \"odd\"\nextra = 1\n");
        assert_eq!(back["every"], 12, "clamped");
        assert_eq!(back["style"], "short", "default");
        assert_eq!(issues.len(), 3);
        v.insert("every".into(), 13.into());
        assert!(values_to_toml(&schema, &v).is_err(), "the page is strict");
    }

    /// Behaviour: a string setting may declare `max_len` (characters, not bytes): the field sends it to the window
    /// as `maxLen`, and the nam mod's version declares the 16 characters the game keeps of it. `max_len` must be
    /// 1 to 4096, the default must fit, and it is only for string settings, as the engine's manifest reader holds.
    /// Why: the launcher reads only `mod.toml`; without the limit it would save a version the game cuts.
    #[test]
    fn a_string_setting_may_declare_max_len() {
        let text = format!(
            "{MIN}[settings.short]\nkind = \"string\"\ndefault = \"çãõé\"\nmax_len = 4\n\
             [settings.open]\nkind = \"string\"\ndefault = \"x\"\n"
        );
        let m = parse_manifest(&text).expect("max_len parses");
        assert_eq!(m.settings[0].kind, FieldKind::Text { default: "çãõé".into(), max_len: Some(4) });
        assert_eq!(m.settings[1].kind, FieldKind::Text { default: "x".into(), max_len: None });
        let json = serde_json::to_value(&m.settings).unwrap();
        assert_eq!(json[0]["maxLen"], 4);
        assert!(json[1].get("maxLen").is_none(), "no limit declared, none sent");
        let nam = parse_manifest(NAM_FIXTURE).unwrap();
        let version = nam.settings.iter().find(|f| f.key == "nam_dll_version").expect("the version setting");
        assert_eq!(version.kind, FieldKind::Text { default: "1.3.1".into(), max_len: Some(16) });
        for bad in [
            "kind = \"string\"\ndefault = \"\"\nmax_len = 0",
            "kind = \"string\"\ndefault = \"\"\nmax_len = -1",
            "kind = \"string\"\ndefault = \"\"\nmax_len = 4097",
            "kind = \"string\"\ndefault = \"\"\nmax_len = 1.5",
            "kind = \"string\"\ndefault = \"\"\nmax_len = \"16\"",
            "kind = \"string\"\ndefault = \"çãõ\"\nmax_len = 2",
            "kind = \"bool\"\ndefault = true\nmax_len = 4",
            "kind = \"int\"\ndefault = 1\nmax_len = 4",
            "kind = \"choice\"\noptions = [\"a\"]\ndefault = \"a\"\nmax_len = 4",
        ] {
            assert!(parse_manifest(&format!("{MIN}[settings.k]\n{bad}\n")).is_err(), "{bad}");
        }
    }

    /// Behaviour: the settings page refuses a text longer than its setting's `max_len` (4096 when the manifest
    /// declares none), counted in characters; a hand-edited file with a longer one is cut to it, with an issue.
    /// Why: the engine's `Values::set` and `Values::from_toml` do the same, so the launcher saves what the game keeps.
    #[test]
    fn a_text_over_max_len_is_refused_and_cut_when_read() {
        let schema = parse_manifest(&format!("{MIN}[settings.t]\nkind = \"string\"\ndefault = \"\"\nmax_len = 3\n"))
            .unwrap()
            .settings;
        let mut v = JsonValues::new();
        v.insert("t".into(), "ãéî".into());
        assert_eq!(values_to_toml(&schema, &v).unwrap(), "t = \"ãéî\"\n", "three characters, six bytes");
        v.insert("t".into(), "ãéîõ".into());
        assert!(values_to_toml(&schema, &v).is_err(), "four characters");
        let (back, issues) = read_values(&schema, "t = \"ãéîõü\"\n");
        assert_eq!(back["t"], "ãéî");
        assert_eq!(issues.len(), 1);
        let open = parse_manifest(&format!("{MIN}[settings.t]\nkind = \"string\"\ndefault = \"\"\n")).unwrap().settings;
        v.insert("t".into(), "é".repeat(4096).into());
        assert!(values_to_toml(&open, &v).is_ok());
        v.insert("t".into(), "é".repeat(4097).into());
        assert!(values_to_toml(&open, &v).is_err(), "the cap of every text setting");
    }

    #[test]
    fn choices_serialize_like_choice_store() {
        let mut c = Choices::default();
        c.enabled.insert("visual_clarity".into());
        c.enabled.insert("monthly_report".into());
        c.trusted.insert("visual_clarity@0.1.0".into());
        let text = toml::to_string(&c).unwrap();
        assert_eq!(text, "enabled = [\"monthly_report\", \"visual_clarity\"]\ntrusted = [\"visual_clarity@0.1.0\"]\n");
        assert!(toml::from_str::<Choices>("other = []").is_err());
    }

    const MIN: &str = "id = \"m\"\nname = \"M\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n";

    fn package_with(manifest: &str) -> std::io::Cursor<Vec<u8>> {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zip.start_file(MANIFEST_FILE, opts).unwrap();
        zip.write_all(manifest.as_bytes()).unwrap();
        zip.finish().unwrap();
        buf.set_position(0);
        buf
    }

    /// Behaviour: a setting's `label` and `description` are a plain string or a table of translations by locale; the
    /// shown text is English, else the first one written, and every translation is kept for the player's language.
    /// Why: a mod declares its settings once, in the manifest, for every language the launcher speaks.
    #[test]
    fn setting_texts_are_plain_or_translated() {
        let text = format!(
            "{MIN}[settings.every]\nkind = \"int\"\ndefault = 3\n\
             label = {{ \"pt-BR\" = \"Intervalo\", en = \"Interval\" }}\n\
             description = {{ \"pt-BR\" = \"Meses entre dois relatórios\", de = \"Monate\" }}\n\
             [settings.plain]\nkind = \"bool\"\ndefault = true\nlabel = \"Plain\"\ndescription = \"Text\"\n"
        );
        let m = parse_manifest(&text).expect("a translated label parses");
        let (every, plain) = (&m.settings[0], &m.settings[1]);
        assert_eq!(every.label, "Interval", "English first");
        assert_eq!(every.description, "Meses entre dois relatórios", "else the first one written");
        assert_eq!((plain.label.as_str(), plain.description.as_str()), ("Plain", "Text"));
    }

    /// Behaviour: a dependency table may say `optional = true` and carry static `config` overrides of the dependency's
    /// settings (`[dependencies.<id>.config]`, the same pins as `settings`).
    /// Why: a mod that only improves with another one must still list, and a pinned setting reads the same however
    /// the manifest spells it.
    #[test]
    fn optional_dependencies_and_config_overrides_parse() {
        let text = format!(
            "{MIN}[dependencies.fixes]\nversion = \"^0.1\"\noptional = true\n\
             [dependencies.fixes.config]\nsome_fix = true\nmax = 3\n[dependencies.lib]\nversion = \"^1\"\n"
        );
        let m = parse_manifest(&text).expect("optional and config parse");
        assert_eq!((m.dependencies["fixes"].as_str(), m.dependencies["lib"].as_str()), ("^0.1", "^1"));
        assert_eq!((m.pinned["fixes"]["some_fix"].as_str(), m.pinned["fixes"]["max"].as_str()), ("true", "3"));
        assert!(parse_manifest(&format!("{MIN}[dependencies.d]\nversion = \"1\"\noptional = \"yes\"\n")).is_err());
    }

    #[test]
    fn a_manifest_over_64_kib_is_refused_not_truncated() {
        let pad = |len: usize| format!("{MIN}#{}", "x".repeat(len - MIN.len() - 1));
        let limit = MANIFEST_LIMIT as usize;
        assert_eq!(limit, 65_536);
        assert!(read_manifest_from(package_with(&pad(limit))).is_ok());
        let err = read_manifest_from(package_with(&pad(limit + 1))).unwrap_err();
        assert!(err.contains("larger than 64 KiB"), "{err}");
    }

    /// Behaviour: a local `.citymod` is read up to 900 MiB, then held to the limit of the kind its manifest declares:
    /// a content mod up to 900 MiB, a wasm or native mod up to 128 MiB.
    /// Why: these are the limits the engine (`av_mods::PackageLimits`) and the registry scanner (`avenue_scan::Limits`)
    /// hold packages to; the launcher's old flat 256 MiB cap refused content mods the engine and the registry accept.
    #[test]
    fn local_packages_are_held_to_the_limit_of_their_kind() {
        const MIB: u64 = 1 << 20;
        assert_eq!(LOCAL_PACKAGE_LIMIT, 900 * MIB, "the largest kind's limit");
        for len in [0, 256 * MIB + 1, 300 * MIB, 900 * MIB] {
            assert_eq!(check_package_size(len, "content"), Ok(()), "a content package of {len} bytes");
        }
        let err = check_package_size(900 * MIB + 1, "content").unwrap_err();
        assert!(err.contains("larger than 900 MiB"), "{err}");
        for kind in ["wasm", "native"] {
            assert_eq!(check_package_size(128 * MIB, kind), Ok(()), "a {kind} package at its limit");
            let err = check_package_size(128 * MIB + 1, kind).unwrap_err();
            assert!(err.contains("larger than 128 MiB"), "{kind}: {err}");
        }
    }

    /// Behaviour: a small content package picked from disk installs and keeps its kind.
    /// Why: the per-kind check runs on the manifest of the bytes that are copied, after the 900 MiB read limit.
    #[test]
    fn a_local_content_package_installs() {
        let dir = std::env::temp_dir().join(format!("avenue-launcher-local-limit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join(format!("m.{PACKAGE_EXTENSION}"));
        std::fs::write(&src, package_with(MIN).into_inner()).unwrap();
        let m = install_package(&src, &dir.join("Mods")).unwrap();
        assert_eq!((m.id.as_str(), m.kind.as_str()), ("m", "content"));
        assert!(dir.join("Mods").join(format!("m.{PACKAGE_EXTENSION}")).is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn choices_is_not_a_mod_id() {
        assert!(!valid_id("choices"));
        assert!(valid_id("choices2"));
        assert!(parse_manifest(&MIN.replace("\"m\"", "\"choices\"")).is_err());
        assert!(parse_manifest(&format!("{MIN}conflicts = [\"choices\"]")).is_err());
    }

    #[test]
    fn non_finite_float_defaults_and_bounds_are_refused() {
        for field in ["default = nan", "default = inf", "default = 0.0\nmin = -inf", "default = 0.0\nmax = nan"] {
            let text = format!("{MIN}[settings.x]\nkind = \"float\"\n{field}\n");
            assert!(parse_manifest(&text).is_err(), "{field}");
        }
    }

    #[test]
    fn shader_and_ui_sections_need_their_capability() {
        let shader = "[[shader]]\nslot = \"fog\"\nfile = \"fog.wgsl\"\n";
        for caps in ["", "capabilities = []\n", "capabilities = [\"input\"]\n"] {
            assert!(parse_manifest(&format!("{MIN}{caps}{shader}")).is_err(), "shader with {caps:?}");
            assert!(parse_manifest(&format!("{MIN}{caps}[ui]\ntheme = \"console\"\n")).is_err(), "ui with {caps:?}");
        }
        assert!(parse_manifest(&format!("{MIN}capabilities = [\"shaders\"]\n{shader}")).is_ok());
        assert!(parse_manifest(&format!("{MIN}capabilities = [\"ui\"]\n[ui]\n")).is_ok());
    }

    #[test]
    fn capabilities_badge_and_storage_scope_reach_the_window() {
        let json = |text: &str| serde_json::to_value(parse_manifest(text).unwrap()).unwrap();
        let plain = json(MIN);
        assert_eq!(plain["capabilities"], serde_json::json!([]), "no field grants nothing");
        assert_eq!(plain["accessKind"], "content");
        assert_eq!(plain["hasSaveData"], false);
        assert_eq!(plain["storageScope"], serde_json::json!(["Mods/m.citymod", "ModSettings/m.toml"]));
        let hud = json(&format!("{MIN}capabilities = [\"ui\", \"ui\", \"persistence\"]\n"));
        assert_eq!(hud["capabilities"], serde_json::json!(["ui", "persistence"]));
        assert_eq!(hud["accessKind"], "ui");
        assert_eq!(hud["hasSaveData"], true);
        assert_eq!(json(&MIN.replace("content", "wasm"))["accessKind"], "wasm");
        let native = format!("{}[native]\nbuild = \"1\"\n", MIN.replace("content", "native"));
        assert_eq!(json(&native)["accessKind"], "native");
    }

    #[test]
    fn pinned_strings_are_shown_without_quotes() {
        let text = format!(
            "{MIN}conflicts = [\"c\"]\n[dependencies.d]\nversion = \"^1\"\n\
             settings = {{ mode = 'say \"hi\"', n = 2, on = true }}\n"
        );
        let m = serde_json::to_value(parse_manifest(&text).unwrap()).unwrap();
        assert_eq!(m["pinned"]["d"], serde_json::json!({"mode": "say \"hi\"", "n": "2", "on": "true"}));
        assert_eq!(m["dependencies"]["d"], "^1");
        assert_eq!(m["conflicts"][0], "c");
    }

    /// A fresh `<root>/SimCity 4/Plugins` folder for one legacy plugin test; `<root>` is removed by the caller.
    fn plugins_scratch(tag: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("avenue-launcher-legacy-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let plugins = root.join("SimCity 4").join("Plugins");
        std::fs::create_dir_all(&plugins).unwrap();
        (root, plugins)
    }

    fn write_bytes(path: &Path, len: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![b'x'; len]).unwrap();
    }

    fn legacy(name: &str, path: &Path, is_dir: bool, files: u32, size: u64, enabled: bool) -> LegacyPlugin {
        LegacyPlugin { name: name.into(), path: path.display().to_string(), is_dir, files, size, enabled }
    }

    /// Behaviour: classic plugin files and folders placed by hand in `Plugins/` are listed as legacy plugins, one
    /// row per top-level entry, with the number and total size of the plugin files they hold; what the game does
    /// not load (other extensions, hidden files, folders without a plugin file) is not listed.
    /// Why: players still install classic plugins by copying them into `Plugins/`, and the launcher shows them so
    /// the Mods page reflects everything the game loads.
    #[test]
    fn manual_plugin_files_in_plugins_are_listed_as_legacy() {
        let (root, plugins) = plugins_scratch("list");
        write_bytes(&plugins.join("a.dat"), 10);
        write_bytes(&plugins.join("B.SC4Lot"), 5);
        write_bytes(&plugins.join("c.sc4desc"), 2);
        write_bytes(&plugins.join("d.SC4Model"), 3);
        write_bytes(&plugins.join("e.sc4plugin"), 4);
        write_bytes(&plugins.join("NAM").join("x.dat"), 3);
        write_bytes(&plugins.join("NAM").join("sub").join("y.sc4model"), 4);
        write_bytes(&plugins.join("NAM").join("readme.txt"), 100);
        write_bytes(&plugins.join("NAM").join(".hidden.dat"), 50);
        write_bytes(&plugins.join("notes.txt"), 7);
        write_bytes(&plugins.join(".DS_Store"), 9);
        write_bytes(&plugins.join(".hidden.dat"), 9);
        write_bytes(&plugins.join("docs").join("readme.txt"), 1);
        std::fs::create_dir_all(plugins.join("empty")).unwrap();

        assert_eq!(
            legacy_plugins(&plugins),
            vec![
                legacy("a.dat", &plugins.join("a.dat"), false, 1, 10, true),
                legacy("B.SC4Lot", &plugins.join("B.SC4Lot"), false, 1, 5, true),
                legacy("c.sc4desc", &plugins.join("c.sc4desc"), false, 1, 2, true),
                legacy("d.SC4Model", &plugins.join("d.SC4Model"), false, 1, 3, true),
                legacy("e.sc4plugin", &plugins.join("e.sc4plugin"), false, 1, 4, true),
                legacy("NAM", &plugins.join("NAM"), true, 2, 7, true),
            ]
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Behaviour: entries in the `PluginsDisabled` folder next to `Plugins` are listed as legacy plugins that are
    /// off, after the ones that are on; a missing `Plugins` folder lists nothing and is not created.
    /// Why: turning a legacy plugin off moves it there, outside the folder the game walks, and it must stay on the
    /// page so the player can turn it back on.
    #[test]
    fn plugins_in_the_disabled_folder_are_listed_as_off() {
        let (root, plugins) = plugins_scratch("disabled");
        let disabled = plugins.parent().unwrap().join(DISABLED_PLUGINS_FOLDER);
        write_bytes(&plugins.join("on.dat"), 1);
        write_bytes(&disabled.join("Off.SC4Lot"), 6);
        write_bytes(&disabled.join("Pack").join("p.sc4desc"), 8);
        assert_eq!(
            legacy_plugins(&plugins),
            vec![
                legacy("on.dat", &plugins.join("on.dat"), false, 1, 1, true),
                legacy("Off.SC4Lot", &disabled.join("Off.SC4Lot"), false, 1, 6, false),
                legacy("Pack", &disabled.join("Pack"), true, 1, 8, false),
            ]
        );

        let missing = root.join("Nowhere").join("Plugins");
        assert!(legacy_plugins(&missing).is_empty());
        assert!(!missing.exists(), "listing creates no folder");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Behaviour: turning a legacy plugin off moves it from `Plugins/` to `PluginsDisabled/`, and on moves it back,
    /// with its contents; an entry already at the destination is never overwritten.
    /// Why: the game loads every plugin under `Plugins/`, so moving the entry out is the only way to turn it off
    /// without deleting the player's files.
    #[test]
    fn turning_a_legacy_plugin_off_and_on_moves_it_between_the_folders() {
        let (root, plugins) = plugins_scratch("toggle");
        let disabled = plugins.parent().unwrap().join(DISABLED_PLUGINS_FOLDER);
        write_bytes(&plugins.join("a.dat"), 4);
        write_bytes(&plugins.join("NAM").join("x.dat"), 3);

        assert_eq!(set_legacy_plugin_enabled(&plugins, "a.dat", false), Ok(disabled.join("a.dat")));
        assert!(!plugins.join("a.dat").exists() && disabled.join("a.dat").is_file());
        assert_eq!(set_legacy_plugin_enabled(&plugins, "NAM", false), Ok(disabled.join("NAM")));
        assert!(disabled.join("NAM").join("x.dat").is_file());
        assert!(legacy_plugins(&plugins).iter().all(|p| !p.enabled));

        assert_eq!(set_legacy_plugin_enabled(&plugins, "a.dat", true), Ok(plugins.join("a.dat")));
        assert_eq!(std::fs::read(plugins.join("a.dat")).unwrap(), b"xxxx");

        write_bytes(&plugins.join("NAM").join("other.dat"), 1);
        let err = set_legacy_plugin_enabled(&plugins, "NAM", true).unwrap_err();
        assert!(err.contains("already"), "{err}");
        assert!(disabled.join("NAM").join("x.dat").is_file() && plugins.join("NAM").join("other.dat").is_file());

        let err = set_legacy_plugin_enabled(&plugins, "gone.dat", false).unwrap_err();
        assert!(err.contains("gone.dat"), "{err}");
        write_bytes(&plugins.join("notes.txt"), 1);
        assert!(set_legacy_plugin_enabled(&plugins, "notes.txt", false).is_err(), "only plugin entries move");
        assert!(plugins.join("notes.txt").is_file());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Behaviour: a name that is not one plain entry of the folder (a path, `..`, a hidden or empty name) is
    /// refused and nothing moves.
    /// Why: the name comes from the window; a crafted one must not move files from outside the plugin folders.
    #[test]
    fn legacy_plugin_names_cannot_leave_the_plugin_folders() {
        let (root, plugins) = plugins_scratch("traversal");
        let docs = plugins.parent().unwrap();
        write_bytes(&docs.join("outside.dat"), 1);
        write_bytes(&plugins.join("NAM").join("x.dat"), 1);
        for bad in [
            "",
            ".",
            "..",
            "../outside.dat",
            "NAM/x.dat",
            "NAM\\x.dat",
            ".hidden.dat",
            "/etc/hosts.dat",
            "C:x.dat",
            "a\0.dat",
        ] {
            assert!(set_legacy_plugin_enabled(&plugins, bad, false).is_err(), "{bad:?}");
            assert!(set_legacy_plugin_enabled(&plugins, bad, true).is_err(), "{bad:?}");
            assert!(legacy_plugin_path(&plugins, bad, true).is_err(), "{bad:?}");
        }
        assert!(docs.join("outside.dat").is_file() && plugins.join("NAM").join("x.dat").is_file());
        assert!(!docs.join(DISABLED_PLUGINS_FOLDER).exists(), "a refused move creates no folder");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Behaviour: symbolic links in the plugin folders are neither listed, nor counted inside a folder, nor moved.
    /// Why: a link can point anywhere on the disk (or at itself); following it would report and move files that
    /// are not in the player's plugin folder.
    #[cfg(unix)]
    #[test]
    fn legacy_plugins_never_follow_symbolic_links() {
        use std::os::unix::fs::symlink;
        let (root, plugins) = plugins_scratch("links");
        let outside = root.join("outside");
        write_bytes(&outside.join("real.dat"), 64);
        write_bytes(&outside.join("pack").join("p.dat"), 32);
        symlink(outside.join("real.dat"), plugins.join("link.dat")).unwrap();
        symlink(outside.join("pack"), plugins.join("LinkedPack")).unwrap();
        write_bytes(&plugins.join("NAM").join("x.dat"), 3);
        symlink(outside.join("real.dat"), plugins.join("NAM").join("inner.dat")).unwrap();
        symlink(plugins.join("NAM"), plugins.join("NAM").join("loop")).unwrap();

        assert_eq!(legacy_plugins(&plugins), vec![legacy("NAM", &plugins.join("NAM"), true, 1, 3, true)]);
        for name in ["link.dat", "LinkedPack"] {
            assert!(set_legacy_plugin_enabled(&plugins, name, false).is_err(), "{name}");
            assert!(plugins.join(name).symlink_metadata().is_ok(), "{name} stays");
        }
        assert!(outside.join("real.dat").is_file() && outside.join("pack").join("p.dat").is_file());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A rename that fails the way one between two drives does (`Plugins` a junction to another disk).
    fn across_drives(_: &Path, _: &Path) -> std::io::Result<()> {
        Err(std::io::Error::from(std::io::ErrorKind::CrossesDevices))
    }

    /// Behaviour: when `Plugins/` and `PluginsDisabled/` are on two drives (the rename fails with "crosses devices"),
    /// turning a legacy plugin off or on copies it, checks the copy byte for byte, then removes the original; a file
    /// and a folder with nested files both move with their exact bytes.
    /// Why: players point `Plugins` at another disk with a junction or a symbolic link to save space on the system
    /// drive, and there a plain rename always fails, so the toggle never worked for them.
    #[test]
    fn a_legacy_plugin_moves_between_drives_by_copy_and_check() {
        let (root, plugins) = plugins_scratch("cross-device");
        let disabled = plugins.parent().unwrap().join(DISABLED_PLUGINS_FOLDER);
        std::fs::write(plugins.join("a.dat"), b"plugin bytes").unwrap();
        write_bytes(&plugins.join("NAM").join("x.dat"), 300);
        write_bytes(&plugins.join("NAM").join("sub").join("y.sc4model"), 5);
        std::fs::create_dir_all(plugins.join("NAM").join("empty")).unwrap();

        let moved = set_legacy_plugin_enabled_with(&plugins, "a.dat", false, across_drives);
        assert_eq!(moved, Ok(disabled.join("a.dat")));
        assert!(!plugins.join("a.dat").exists(), "the original is removed after the copy checks");
        assert_eq!(std::fs::read(disabled.join("a.dat")).unwrap(), b"plugin bytes");

        let moved = set_legacy_plugin_enabled_with(&plugins, "NAM", false, across_drives);
        assert_eq!(moved, Ok(disabled.join("NAM")));
        assert!(!plugins.join("NAM").exists());
        assert_eq!(std::fs::read(disabled.join("NAM").join("x.dat")).unwrap(), vec![b'x'; 300]);
        assert_eq!(std::fs::read(disabled.join("NAM").join("sub").join("y.sc4model")).unwrap(), b"xxxxx");
        assert!(disabled.join("NAM").join("empty").is_dir(), "empty folders come along");

        assert_eq!(set_legacy_plugin_enabled_with(&plugins, "a.dat", true, across_drives), Ok(plugins.join("a.dat")));
        assert_eq!(std::fs::read(plugins.join("a.dat")).unwrap(), b"plugin bytes");
        assert!(!disabled.join("a.dat").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Behaviour: any other failure of the rename (a locked file, no permission) is reported and nothing is copied;
    /// a folder holding a symbolic link is not copied across drives either (a copy would lose the link), and the
    /// original stays untouched.
    /// Why: the copy fallback is only for the one error it fixes; it must never turn a refused move into a half copy.
    #[test]
    fn only_a_cross_drive_rename_falls_back_to_a_copy() {
        let (root, plugins) = plugins_scratch("cross-device-refused");
        let disabled = plugins.parent().unwrap().join(DISABLED_PLUGINS_FOLDER);
        std::fs::write(plugins.join("a.dat"), b"keep").unwrap();
        let denied = |_: &Path, _: &Path| Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        let err = set_legacy_plugin_enabled_with(&plugins, "a.dat", false, denied).unwrap_err();
        assert!(err.contains("a.dat"), "the refused move is reported with the plugin it was for: {err}");
        assert_eq!(std::fs::read(plugins.join("a.dat")).unwrap(), b"keep");
        assert!(!disabled.join("a.dat").exists(), "nothing is copied for another error");

        #[cfg(unix)]
        {
            write_bytes(&plugins.join("Pack").join("p.dat"), 4);
            std::os::unix::fs::symlink(plugins.join("a.dat"), plugins.join("Pack").join("link.dat")).unwrap();
            let err = set_legacy_plugin_enabled_with(&plugins, "Pack", false, across_drives).unwrap_err();
            assert!(err.contains("symbolic link"), "{err}");
            assert!(plugins.join("Pack").join("p.dat").is_file(), "the original stays");
            assert!(!disabled.join("Pack").exists(), "no half copy is left");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A `.citymod` with its `mod.toml` and the other files given (path in the archive, bytes).
    fn package_with_files(manifest: &str, files: &[(&str, &[u8])]) -> std::io::Cursor<Vec<u8>> {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zip.start_file(MANIFEST_FILE, opts).unwrap();
        zip.write_all(manifest.as_bytes()).unwrap();
        for (name, bytes) in files {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        buf.set_position(0);
        buf
    }

    /// A content mod with English texts in `mod.toml`: a name, a summary, and an int, a choice and a bool setting.
    const LOCALIZED: &str = "id = \"report\"\nname = \"Monthly Report\"\nversion = \"1.0.0\"\napi = \"1.0\"\n\
        kind = \"content\"\ndescription = \"A report every month.\"\n\
        [settings.every]\nkind = \"int\"\ndefault = 3\nlabel = { en = \"Interval\", \"pt-BR\" = \"Interv.\" }\n\
        description = \"Months between two reports\"\n\
        [settings.style]\nkind = \"choice\"\ndefault = \"Short\"\noptions = [\"Short\", \"Long\"]\nlabel = \"Style\"\n\
        [settings.sound]\nkind = \"bool\"\ndefault = true\nlabel = \"Sound\"\ndescription = \"Plays a chime\"\n";

    const PT_BR: &str = "[mod]\nname = \"Relatório Mensal\"\nsummary = \"Um relatório por mês.\"\n\
        [settings.every]\nlabel = \"Intervalo\"\ndescription = \"Meses entre dois relatórios\"\n\
        [settings.style]\nlabel = \"Estilo\"\nchoices = [\"Curto\", \"Longo\"]\n";

    /// Behaviour: `locales/pt-BR.toml` in a package overlays its texts for `pt-BR` on top of `mod.toml`: `[mod]` name
    /// and summary, and each `[settings.<key>]` label, description and option labels (`choices`, a list in option
    /// order or a table by option). It wins over a translation written inline in `mod.toml`. `mod.toml`'s English
    /// texts stay the defaults, and whatever a locale file leaves out (a key, a field, an option, a whole language)
    /// has no entry, so the window shows the `mod.toml` text. The saved value of a choice is still its option.
    /// Why: translators work on one file per language instead of editing `mod.toml`, and a partial translation must
    /// never blank a text the player sees.
    #[test]
    fn a_locale_file_overlays_the_mod_texts_for_its_language() {
        let de = "[mod]\nsummary = \"Ein Bericht pro Monat.\"\n[settings.style]\nchoices = { Long = \"Lang\" }\n";
        let files: &[(&str, &[u8])] = &[("locales/pt-BR.toml", PT_BR.as_bytes()), ("locales/de.toml", de.as_bytes())];
        let m = read_manifest_from(package_with_files(LOCALIZED, files)).expect("the package reads");
        assert!(m.locale_issues.is_empty(), "{:?}", m.locale_issues);

        assert_eq!((m.name.as_str(), m.description.as_str()), ("Monthly Report", "A report every month."));
        assert_eq!(m.name_i18n, BTreeMap::from([("pt-BR".to_owned(), "Relatório Mensal".to_owned())]));
        assert_eq!(m.description_i18n["pt-BR"], "Um relatório por mês.");
        assert_eq!(m.description_i18n["de"], "Ein Bericht pro Monat.");
        assert!(!m.name_i18n.contains_key("de"), "de has no [mod] name: the window falls back to mod.toml");

        let [every, style, sound] = &m.settings[..] else { panic!("three settings: {:?}", m.settings) };
        assert_eq!((every.label.as_str(), every.description.as_str()), ("Interval", "Months between two reports"));
        assert_eq!(every.label_i18n["pt-BR"], "Intervalo", "the locale file wins over the inline translation");
        assert_eq!(every.label_i18n["en"], "Interval", "the inline translations stay");
        assert_eq!(every.description_i18n["pt-BR"], "Meses entre dois relatórios");
        assert_eq!(style.label_i18n["pt-BR"], "Estilo");
        assert_eq!(style.choices_i18n["pt-BR"], ["Curto", "Longo"]);
        assert_eq!(style.choices_i18n["de"], ["Short", "Lang"], "an option the table leaves out keeps its own text");
        assert!(!style.label_i18n.contains_key("de"));
        assert!(sound.label_i18n.is_empty() && sound.description_i18n.is_empty(), "pt-BR does not translate sound");
        assert!(matches!(&style.kind, FieldKind::Choice { options, .. } if options == &["Short", "Long"]));
        assert_eq!(read_values(&m.settings, "style = \"Long\"\n").0["style"], "Long", "the option is what is saved");

        let json = serde_json::to_value(&m).unwrap();
        assert_eq!(json["nameI18n"]["pt-BR"], "Relatório Mensal");
        assert_eq!(json["settings"][1]["choicesI18n"]["pt-BR"][1], "Longo");
        let plain = serde_json::to_value(read_manifest_from(package_with(LOCALIZED)).unwrap()).unwrap();
        assert!(plain.get("nameI18n").is_none() && plain["settings"][1].get("choicesI18n").is_none());
    }

    /// Behaviour: a broken locale file never drops the mod or another language: a file that is not TOML, not UTF-8,
    /// over 64 KiB or not named after a locale tag is skipped, and inside a file a text of the wrong type, a
    /// `choices` list of the wrong length, a choice that is not an option and a setting the mod does not have are
    /// each skipped. Each is noted in `locale_issues`; everything else of that file still applies. Files deeper than
    /// `locales/` are not locale files.
    /// Why: a translation is contributed text, often by someone other than the mod's author; a typo in it must cost
    /// at most that text, never the mod or the settings page.
    #[test]
    fn a_malformed_locale_file_never_drops_the_mod() {
        let es = "[mod]\nname = [1]\nsummary = \"Un informe al mes.\"\n\
                  [settings.every]\nlabel = 5\ndescription = \"Meses\"\n\
                  [settings.style]\nchoices = [\"Uno\"]\n[settings.sound]\nchoices = { Loud = \"Fuerte\" }\n\
                  [settings.nope]\nlabel = \"X\"\n";
        let big = format!("[mod]\nname = \"{}\"\n", "x".repeat(LOCALE_LIMIT as usize));
        let files: &[(&str, &[u8])] = &[
            ("locales/pt-BR.toml", b"[settings.every\nlabel = "),
            ("locales/es.toml", es.as_bytes()),
            ("locales/bad tag!.toml", b"[mod]\nname = \"X\"\n"),
            ("locales/de.toml", b"[mod]\nname = \"\xff\xfe\"\n"),
            ("locales/ru.toml", big.as_bytes()),
            ("locales/fr/extra.toml", b"[mod]\nname = \"Rapport\"\n"),
            ("locales/zh-CN.toml", "[mod]\nname = \"月报\"\n".as_bytes()),
        ];
        let m = read_manifest_from(package_with_files(LOCALIZED, files)).expect("the mod still reads");
        assert_eq!((m.id.as_str(), m.settings.len()), ("report", 3));
        assert_eq!(m.name_i18n, BTreeMap::from([("zh-CN".to_owned(), "月报".to_owned())]), "only the good name");
        assert_eq!(m.description_i18n["es"], "Un informe al mes.", "the rest of a file with a bad text applies");
        assert_eq!(m.settings[0].description_i18n["es"], "Meses");
        assert_eq!(m.settings[0].label_i18n.get("es"), None);
        assert_eq!(m.settings[0].label_i18n["pt-BR"], "Interv.", "a broken pt-BR file leaves mod.toml's pt-BR");
        assert!(m.settings[1].choices_i18n.is_empty() && m.settings[2].choices_i18n.is_empty());

        let issues = m.locale_issues.join("\n");
        for needle in [
            "locales/pt-BR.toml",
            "locales/es.toml: [mod] name",
            "locales/es.toml: settings.every.label",
            "locales/es.toml: settings.style.choices",
            "locales/es.toml: settings.sound.choices",
            "locales/es.toml: settings.nope",
            "locales/bad tag!.toml",
            "locales/de.toml",
            "locales/ru.toml",
        ] {
            assert!(issues.contains(needle), "{needle} is noted in:\n{issues}");
        }
        assert!(!issues.contains("fr/extra"), "{issues}");
        assert!(!issues.contains("zh-CN"), "{issues}");
    }

    /// Behaviour: the Mods page reads `locales/*.toml` next to `mod.toml` both in a linked mod's folder (the
    /// repository's `mods/<id>/locales/`) and in a `.citymod` of the mods folder, and the settings schema the
    /// window edits carries the overlay.
    /// Why: built-in mods are folders and installed mods are archives; a translation must reach the player either way.
    #[test]
    fn the_mods_page_reads_locales_of_folders_and_packages() {
        let root = std::env::temp_dir().join(format!("avenue-launcher-locales-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("repo");
        std::fs::create_dir_all(repo.join("crates/mods")).unwrap();
        std::fs::write(
            repo.join("crates/mods/Cargo.toml"),
            "[dependencies]\nbuilt = { path = \"../../mods/built\" }\n",
        )
        .unwrap();
        let built = repo.join("mods/built");
        std::fs::create_dir_all(built.join(LOCALES_FOLDER)).unwrap();
        let native = LOCALIZED.replace("\"report\"", "\"built\"").replace("\"content\"", "\"native\"")
            + "[native]\nbuild = \"0.1.0\"\n";
        std::fs::write(built.join(MANIFEST_FILE), &native).unwrap();
        std::fs::write(built.join(LOCALES_FOLDER).join("pt-BR.toml"), PT_BR).unwrap();
        let mods_dir = root.join("Mods");
        std::fs::create_dir_all(&mods_dir).unwrap();
        let files: &[(&str, &[u8])] = &[("locales/pt-BR.toml", PT_BR.as_bytes())];
        std::fs::write(mods_dir.join("report.citymod"), package_with_files(LOCALIZED, files).into_inner()).unwrap();

        let list = list(Some(&repo), &mods_dir, &root.join("settings"), true);
        assert!(list.problems.is_empty(), "{:?}", list.problems);
        for id in ["built", "report"] {
            let info = find(&list, id).unwrap();
            assert_eq!(info.manifest.name_i18n["pt-BR"], "Relatório Mensal", "{id}");
            assert_eq!(info.schema[0].label_i18n["pt-BR"], "Intervalo", "{id}");
            assert_eq!(info.schema[1].choices_i18n["pt-BR"], ["Curto", "Longo"], "{id}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A temp folder of its own, removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("avenue-mods-{name}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("mods")).unwrap();
            std::fs::create_dir_all(dir.join("settings")).unwrap();
            Scratch(dir)
        }
        fn mods(&self) -> PathBuf {
            self.0.join("mods")
        }
        fn settings(&self) -> PathBuf {
            self.0.join("settings")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn content_manifest(id: &str) -> String {
        format!("id = \"{id}\"\nname = \"N\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n")
    }

    fn zipped(text: &str) -> Vec<u8> {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            zip.start_file(MANIFEST_FILE, opts).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    /// A package the registry installed: the file in the mods folder and its origin record.
    fn registry_package(mods_dir: &Path, id: &str) -> PathBuf {
        let text = content_manifest(id);
        let bytes = zipped(&text);
        let path = mods_dir.join(format!("{id}.{PACKAGE_EXTENSION}"));
        std::fs::write(&path, &bytes).unwrap();
        let m = parse_manifest(&text).unwrap();
        record_origin(mods_dir, &m, &crate::registry::sha256_hex(&bytes), bytes.len() as u64, true).unwrap();
        path
    }

    /// Behaviour: listing the mods (every switch, every settings save) reads and hashes each registry package only
    /// once while its length and change time stay the same; a package that changes is hashed again. Without the
    /// cache each command re-read every package, which froze the window as the mod count grew.
    #[test]
    fn list_hashes_each_registry_package_once_until_it_changes() {
        let dirs = Scratch::new("hash-once");
        let paths: Vec<PathBuf> = ["one", "two", "three"].iter().map(|id| registry_package(&dirs.mods(), id)).collect();
        let hashed = || ORIGIN_HASHES.with(std::cell::Cell::get);
        let start = hashed();
        for _ in 0..3 {
            let listed = list(None, &dirs.mods(), &dirs.settings(), true);
            for id in ["one", "two", "three"] {
                assert_eq!(find(&listed, id).unwrap().origin, Origin::Verified, "{id}");
            }
        }
        assert_eq!(hashed() - start, 3, "three packages, three hashes, however many lists");
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
        std::fs::File::options().write(true).open(&paths[1]).and_then(|f| f.set_modified(later)).unwrap();
        let listed = list(None, &dirs.mods(), &dirs.settings(), true);
        assert_eq!(find(&listed, "two").unwrap().origin, Origin::Verified, "same bytes, still verified");
        assert_eq!(hashed() - start, 4, "only the touched package is hashed again");
        let mut bytes = std::fs::read(&paths[2]).unwrap();
        bytes.push(0);
        std::fs::write(&paths[2], &bytes).unwrap();
        let listed = list(None, &dirs.mods(), &dirs.settings(), true);
        assert_eq!(find(&listed, "three").unwrap().origin, Origin::Local, "other bytes are a local file");
    }

    /// Behaviour: installs, consents and switches that finish at the same moment all keep their record. Each one
    /// reads its state file, changes it and writes it back; without a lock around the three steps the last writer
    /// dropped the others' records (a verified mod turned Local and was never updated again, a consent was lost).
    #[test]
    fn concurrent_origin_records_are_all_kept() {
        const THREADS: usize = 16;
        for round in 0..20 {
            let dirs = Scratch::new(&format!("concurrent-{round}"));
            let barrier = std::sync::Barrier::new(THREADS);
            std::thread::scope(|scope| {
                for i in 0..THREADS {
                    let (barrier, mods_dir, settings) = (&barrier, dirs.mods(), dirs.settings());
                    scope.spawn(move || {
                        let m = parse_manifest(&content_manifest(&format!("mod-{i}"))).unwrap();
                        barrier.wait();
                        record_origin(&mods_dir, &m, &"ab".repeat(32), 10, true).unwrap();
                        grant_consent(&settings, &m.consent_key).unwrap();
                    });
                }
            });
            assert_eq!(load_origins(&dirs.mods()).len(), THREADS, "round {round}: every origin record is kept");
            assert_eq!(load_consent(&dirs.settings()).unwrap().len(), THREADS, "round {round}: every consent");
        }
    }

    /// Behaviour: switches turned on at the same moment all stay on (`choices.toml` is read, changed and written
    /// under one lock).
    #[test]
    fn concurrent_switches_are_all_kept() {
        const THREADS: usize = 16;
        for round in 0..10 {
            let dirs = Scratch::new(&format!("switches-{round}"));
            for i in 0..THREADS {
                std::fs::write(
                    dirs.mods().join(format!("mod-{i}.{PACKAGE_EXTENSION}")),
                    zipped(&content_manifest(&format!("mod-{i}"))),
                )
                .unwrap();
            }
            let listed = list(None, &dirs.mods(), &dirs.settings(), true);
            let barrier = std::sync::Barrier::new(THREADS);
            std::thread::scope(|scope| {
                for i in 0..THREADS {
                    let (barrier, listed, settings) = (&barrier, &listed, dirs.settings());
                    scope.spawn(move || {
                        barrier.wait();
                        set_enabled(listed, &settings, &format!("mod-{i}"), true, true).unwrap();
                    });
                }
            });
            assert_eq!(load_choices(&dirs.settings()).unwrap().enabled.len(), THREADS, "round {round}");
            assert_eq!(load_consent(&dirs.settings()).unwrap().len(), THREADS, "round {round}");
        }
    }
}

#[cfg(test)]
mod native_build_state_tests {
    use super::*;
    use crate::native_build::cache::{BuildKey, BuildRecord};

    fn native_manifest(id: &str, version: &str, build: &str) -> String {
        format!(
            "id = \"{id}\"\nname = \"N {id}\"\nversion = \"{version}\"\napi = \"1.0\"\nkind = \"native\"\n\
             [native]\nbuild = \"{build}\"\n"
        )
    }

    fn zipped(text: &str) -> Vec<u8> {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            zip.start_file(MANIFEST_FILE, opts).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    fn target() -> NativeTarget {
        NativeTarget { api_line: "1.0".into(), abi: 1, target: "aarch64-apple-darwin".into() }
    }

    fn record(id: &str, version: &str, api_line: &str) -> BuildRecord {
        BuildRecord {
            format: 1,
            key: BuildKey {
                source_sha256: "ab".repeat(32),
                api_line: api_line.into(),
                abi: 1,
                target: "aarch64-apple-darwin".into(),
            },
            mod_id: id.into(),
            version: version.into(),
            toolchain: "rustc 1.99.1".into(),
            built_at: 1,
            library: "libx.dylib".into(),
            library_sha256: "cd".repeat(32),
            last_used: 1,
        }
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str, packages: &[(&str, String)]) -> Folder {
            let d = std::env::temp_dir().join(format!("avenue-native-state-{name}-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(d.join("mods")).unwrap();
            std::fs::create_dir_all(d.join("settings")).unwrap();
            for (id, text) in packages {
                std::fs::write(d.join("mods").join(format!("{id}.{PACKAGE_EXTENSION}")), zipped(text)).unwrap();
            }
            Folder(d)
        }
        fn list(&self) -> ModList {
            list(None, &self.0.join("mods"), &self.0.join("settings"), true)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn state_of(list: &ModList, id: &str) -> (Option<NativeBuildState>, bool) {
        let m = find(list, id).unwrap();
        (m.build_state, m.not_built)
    }

    /// Behaviour: a native mod published as source (`[native] build = "source"`) needs a build until the launcher
    /// has one for exactly this mod version, game API line, native ABI and target; a build made for another API
    /// line is stale; native mods of another kind and every non-native mod have no build state at all.
    /// Why: the Mods page offers Build, Rebuild or nothing from this state, and the engine refuses a native mod
    /// without a library, so `not_built` must say so for exactly the same mods.
    #[test]
    fn a_source_published_native_mod_needs_a_build_until_one_for_this_game_is_cached() {
        let f = Folder::new(
            "states",
            &[
                ("built", native_manifest("built", "1.0.0", "source")),
                ("stale", native_manifest("stale", "1.0.0", "source")),
                ("fresh", native_manifest("fresh", "2.0.0", "source")),
                ("linked_kind", native_manifest("linked_kind", "1.0.0", "0.1.0")),
                (
                    "plain",
                    "id = \"plain\"\nname = \"P\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n".into(),
                ),
            ],
        );
        let bare = f.list();
        assert_eq!(state_of(&bare, "built"), (Some(NativeBuildState::NeedsBuild), true), "nothing is known yet");
        assert_eq!(state_of(&bare, "linked_kind"), (None, true), "a native mod not published as source");
        assert_eq!(state_of(&bare, "plain"), (None, false));

        let builds = [
            record("built", "1.0.0", "1.0"),
            record("stale", "1.0.0", "0.9"),
            record("fresh", "1.0.0", "1.0"), // another version of the mod
        ];
        let listed = f.list().with_native_builds(&builds, &target());
        assert_eq!(state_of(&listed, "built"), (Some(NativeBuildState::Ready), false));
        assert_eq!(state_of(&listed, "stale"), (Some(NativeBuildState::Stale), true));
        assert_eq!(state_of(&listed, "fresh"), (Some(NativeBuildState::NeedsBuild), true));
        assert_eq!(state_of(&listed, "linked_kind"), (None, true));
        assert_eq!(state_of(&listed, "plain"), (None, false));

        let other_target = NativeTarget { target: "x86_64-pc-windows-msvc".into(), ..target() };
        let listed = f.list().with_native_builds(&builds, &other_target);
        assert_eq!(state_of(&listed, "built"), (Some(NativeBuildState::Stale), true), "built for another machine");
        let other_abi = NativeTarget { abi: 2, ..target() };
        let listed = f.list().with_native_builds(&builds, &other_abi);
        assert_eq!(state_of(&listed, "built"), (Some(NativeBuildState::Stale), true), "built for another ABI");
    }

    /// Behaviour: the window gets `buildState` in camelCase (`needsBuild`, `ready`, ...), and no `buildState` key at
    /// all for a mod the launcher does not build.
    /// Why: `NativeBuildState` in `src/types.ts` is that union, and `buildAction` offers nothing when it is absent.
    #[test]
    fn the_build_state_reaches_the_window_as_its_type_names_it() {
        let f = Folder::new(
            "json",
            &[
                ("src", native_manifest("src", "1.0.0", "source")),
                ("c", "id = \"c\"\nname = \"C\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n".into()),
            ],
        );
        let json = serde_json::to_value(f.list()).unwrap();
        let of = |id: &str| json["mods"].as_array().unwrap().iter().find(|m| m["id"] == id).cloned().unwrap();
        assert_eq!(of("src")["buildState"], "needsBuild");
        assert!(of("c").get("buildState").is_none());
        let names: Vec<String> = [
            NativeBuildState::NotNeeded,
            NativeBuildState::NeedsToolchain,
            NativeBuildState::NeedsBuild,
            NativeBuildState::Building,
            NativeBuildState::Ready,
            NativeBuildState::Stale,
            NativeBuildState::Failed,
        ]
        .iter()
        .map(|s| serde_json::to_value(s).unwrap().as_str().unwrap().to_owned())
        .collect();
        assert_eq!(names, ["notNeeded", "needsToolchain", "needsBuild", "building", "ready", "stale", "failed"]);
    }

    /// Behaviour: the launcher's own target is the game's mod API line it serves, native ABI 1 and the triple the
    /// launcher was built for.
    /// Why: a library is only loaded by an engine of exactly that line, ABI and machine.
    #[test]
    fn the_current_native_target_is_this_launchers_game() {
        let t = NativeTarget::current();
        assert_eq!(t.api_line, *SERVED_API.last().unwrap());
        assert_eq!(t.abi, NATIVE_ABI);
        assert_eq!(t.target, crate::native_build::toolchain::launcher_host());
    }
}
