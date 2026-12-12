//! Errors of the mod host. Every fallible function returns one of these; nothing in this crate panics
//! on bad input (a broken manifest, a corrupt settings file, a missing folder). The game shows the
//! error on the Mods screen and goes on with the mod off.

use std::path::PathBuf;

use avenue_mod_api::Hook;
use avenue_mod_api::support::OpId;

use crate::id::ModId;
use crate::manifest::{Capability, ModKind};
use crate::names::{MODS_ENV, PACKAGE_EXTENSION};

/// A problem in a manifest.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ManifestError {
    #[error("not valid TOML or a field has the wrong type: {0}")]
    Syntax(String),
    #[error(
        "invalid mod id {0:?}: 1 to 64 characters, lowercase ASCII letters, digits, '_', '-' or '.', starting with a letter or digit"
    )]
    InvalidId(String),
    #[error("the name is empty")]
    EmptyName,
    #[error("invalid version {value:?}: {message}")]
    InvalidVersion { value: String, message: String },
    #[error("invalid value {value:?} for {field}: {message}")]
    InvalidRequirement { field: String, value: String, message: String },
    /// `served` is `<major>.<minor>`; the message names its major so the author knows which mod-api to rebuild with.
    #[error(
        "the mod wants mod API {required}; this Avenue serves {served}: rebuild against mod-api {}.x or update Avenue",
        served.split('.').next().unwrap_or(served)
    )]
    ApiNotServed { required: String, served: String },
    /// A capability only code can use, listed by a content mod (from API 1.1).
    #[error("the capability \"{capability}\" is for mods with code; a content mod cannot list it")]
    CapabilityNeedsCode { capability: Capability },
    /// A key or table added in a later API line than the one the manifest says.
    #[error("{key} needs mod API {since} or later: raise `api` in mod.toml")]
    KeyNeedsApi { key: String, since: String },
    #[error("{0} lists itself as a dependency, a conflict or a load-order neighbour")]
    SelfReference(ModId),
    #[error("{0} is both a dependency and a conflict")]
    DependsAndConflicts(ModId),
    #[error("the [{section}] section does not fit a {kind} mod, or is missing from it")]
    KindSection { kind: ModKind, section: &'static str },
    #[error("[settings.{key}]: {message}")]
    Setting { key: String, message: String },
    #[error("[[shader]] {file:?}: {message}")]
    Shader { file: String, message: String },
    #[error("{message}")]
    Ui { message: String },
    /// A problem in a `locales/<tag>.toml` file: its name or its content.
    #[error("locales/{tag}.toml: {message}")]
    Locale { tag: String, message: String },
    #[error("[dependencies.{id}]: {message}")]
    Dependency { id: ModId, message: String },
    /// A setting pinned in `[dependencies.<dep>] settings` that the dependency does not declare in its manifest, or a
    /// value that does not fit the setting; found when the mods are ordered, since it needs the dependency's manifest.
    #[error("[dependencies.{dep}] settings.{key}: {message}")]
    Pin { dep: ModId, key: String, message: String },
}

/// A problem in a per-mod settings file or in a value set from the settings page.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SettingError {
    #[error("unknown setting {0:?}")]
    UnknownKey(String),
    #[error("setting {key:?} expects {expected}, got {got}")]
    WrongType { key: String, expected: &'static str, got: &'static str },
    #[error("setting {key:?}: {value} is outside {min}..={max}")]
    OutOfRange { key: String, value: String, min: String, max: String },
    #[error("setting {key:?}: {value:?} is not one of the options")]
    NotAnOption { key: String, value: String },
    /// A text longer than its setting's `max_len`, both in characters.
    #[error("setting {key:?}: the text has {chars} characters, at most {max} are allowed")]
    TooLong { key: String, chars: usize, max: usize },
    #[error("settings file is not valid TOML: {0}")]
    Syntax(String),
    /// An edit of a setting that an enabled mod pins through its `[dependencies.<id>] settings`.
    #[error("setting {key:?} is pinned by {by}")]
    Pinned { key: String, by: String },
}

/// A problem in a package file.
#[derive(Debug, thiserror::Error)]
pub enum PackageError {
    #[error("{0}")]
    Io(#[source] std::io::Error),
    #[error("not a zip archive: {0}")]
    NotAZip(String),
    #[error("the package has no manifest")]
    MissingManifest,
    #[error("a wasm mod's package has no code")]
    MissingCode,
    #[error("the code's hash is {found}, the manifest says {expected}")]
    HashMismatch { expected: String, found: String },
    #[error("{entry} is {bytes} bytes, more than a package entry may be")]
    TooLarge { entry: String, bytes: u64 },
    #[error("the package has {0} entries, more than a package may have")]
    TooManyEntries(usize),
    #[error("the content unpacks to more than {limit} bytes")]
    ContentTooLarge { limit: u64 },
    #[error("the package file is {bytes} bytes, more than the {limit} a package of its kind may be")]
    PackageTooLarge { bytes: u64, limit: u64 },
    #[error("the entry {0:?} would be unpacked outside the mod's folder")]
    UnsafeEntry(String),
}

/// A problem loading or starting a wasm mod.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum WasmError {
    #[error("the code does not compile: {0}")]
    Compile(String),
    #[error("the code lacks the export {0}")]
    MissingExport(&'static str),
    #[error("the code was built for mod API {}.{}, which this game does not serve", .found >> 16, .found & 0xffff)]
    ApiNotServed { found: u32 },
    #[error("the code speaks wasm calling convention {found}, which this game does not serve")]
    AbiNotServed { found: u32 },
    #[error("the mod did not start: {0}")]
    Start(String),
}

/// Any error of the mod host.
#[derive(Debug, thiserror::Error)]
pub enum ModError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{origin}: {source}")]
    Manifest {
        origin: String,
        #[source]
        source: ManifestError,
    },
    #[error("{path}: {source}")]
    Package {
        path: PathBuf,
        #[source]
        source: PackageError,
    },
    #[error("{path}: {source}")]
    Setting {
        path: PathBuf,
        #[source]
        source: SettingError,
    },
    #[error("{path}: the choices file is not valid: {message}")]
    Store { path: PathBuf, message: String },
    #[error("no per-user folder for mods on this system (no home directory); set {}", MODS_ENV)]
    NoUserFolder,
    #[error("{path}: a folder in the mods folder; a mod is a .{} file", PACKAGE_EXTENSION)]
    NotAPackage { path: PathBuf },
    #[error("{id} is provided twice: {first} and {second}; the first is kept")]
    Duplicate { id: ModId, first: String, second: String },
    #[error("no mod {0:?} is installed")]
    UnknownMod(String),
    #[error("{id}: {source}; it is off for this run")]
    Wasm {
        id: ModId,
        #[source]
        source: WasmError,
    },
    #[error("{id}: {message}")]
    Declaration { id: ModId, message: String },
    /// A mod left off for this run because a dependency it needs (not an optional one) did not load: it was
    /// refused, failed to start, or was itself left off for the same reason.
    #[error("{id}: off for this run: it needs {dep}, which did not load ({why})")]
    DependencyDown { id: ModId, dep: ModId, why: String },
    /// A live enable, disable or reload that did not happen; the running set is as it was.
    #[error("{id}: {message}")]
    Live { id: ModId, message: String },
}

/// Something about a mod that does not stop it loading but that its author should hear about.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ModWarning {
    /// The mod subscribes to a hook the game has no call site for yet: the subscription is kept (the hook will be
    /// wired in a later version), but it never runs in this one.
    #[error("{id}: subscribes to the hook {}, which this game does not call yet; it will not run", .hook.name())]
    UnwiredHook { id: ModId, hook: Hook },
    /// The mod's `mod.toml` has a table no part of the game reads yet (`network_policy`, `resources`): the table is
    /// parsed and kept, but it changes nothing, so a save made with the mod is not stamped for it.
    #[error("{id}: the table [{table}] in mod.toml is not read by this game yet; it changes nothing")]
    NotWired { id: ModId, table: &'static str },
    /// `register()` declares a setting `mod.toml` (or `settings_schema()`) already declares, differently: the
    /// manifest's declaration is used. Settings belong in `mod.toml` alone.
    #[error("{id}: setting {key:?}: {why}")]
    SettingRedeclared { id: ModId, key: String, why: String },
    /// The mod declares an operation this game does not run (a decision site it never asks, ...): the declaration
    /// is kept, so the mod works unchanged once the game runs it, but in this game it does nothing. `why` is the
    /// API's support table's reason (`avenue_mod_api::support`).
    #[error("{id}: declares {op}, which this game does not run: {why}")]
    Unsupported { id: ModId, op: OpId, why: &'static str },
}

impl ModError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        ModError::Io { path: path.into(), source }
    }
}
