//! The mod host: it finds the packages, orders and loads the mods, and is the one object (`Mods`) a hook site
//! hands an event to. It runs native and wasm mods under time limits, keeps their jobs, settings and records,
//! and holds the model of the Mods screen.
//!
//! Thread role: sim. `Mods` is a field of the game state; a mod's job runs on a worker through the spawner
//! `LoadOptions` carries. The game reaches the world through [`WorldView`], which a crate above implements.

pub mod bundled;
pub mod jobs;
pub mod names;
pub mod narrow;
pub mod native_abi;
pub mod provider;
pub mod services;
pub mod site;
pub mod site_objects;
pub mod site_slots;

mod choices;
mod discovery;
mod error;
mod file_name;
mod id;
mod locales;
mod manifest;
mod order;
mod package;
mod paths;
mod profile;
mod rules;
mod runtime;
mod screen;
mod settings;
mod thread_state;
mod wasm;
mod watcher;
mod world;

pub use choices::{ChoiceStore, Choices};
pub use discovery::{Available, Catalog, Linked, Source, discover, discover_with};
pub use error::{ManifestError, ModError, ModWarning, PackageError, SettingError, WasmError};
pub use id::ModId;
pub use manifest::{
    COMPATIBILITY_REASON_MAX, Capability, Compatibility, Dependency, GoalSpec, InitialState, Interface, InterfaceRole,
    LoadOrder, Manifest, ManifestSetting, ModKind, Network, NetworkPolicy, Resources, Ruleset, SERVED, Shader,
    ShaderSlot, UiFragmentSpec, UiSection,
};
pub use order::{LoadPlan, Pin, Pins, SkipReason, dependency_closure, resolve};
pub use package::{ENTRY_LIMIT, Package, PackageLimits};
pub use paths::ModPaths;
pub use profile::{ModsProfile, PROFILE_ENV, current_profile, with_profile};
pub use rules::RuleStore;
pub use runtime::{
    ANSWER_BYTES, ATTACHMENT_BYTES, ActiveShader, ActiveShaders, CALL_DEADLINE_US, CALL_FUEL, CODE_BYTES,
    COMMAND_BYTES, CUT_LIMIT, CUT_WINDOW_TICKS, CheatSpec, DECLARATION_BYTES, Disabled, DispatchCounters,
    EPOCH_DEADLINE_TICKS, EPOCH_TICK_US, EXPORT_SESSION_BYTES, GATHER_ITEMS, GridOverlayRef, GroundShapeRef, HookSet,
    JOB_FUEL, JOB_INPUT_BYTES, JOBS_PER_MOD, Job, LARGE_COMMAND_BYTES, LOG_LINE_BYTES, LOG_LINES, LoadOptions,
    MEMORY_LIMIT, ModControl, ModControlTx, ModKey, ModStats, Mods, Owned, RECORD_TYPE, RECORD_VERSION, Refused,
    RenderHints, RunState, SHADER_BYTES, SHARE_CAP, STEP_DOWN_CLEAN_STEPS, SavedRecord, Spawn, TABLE_ELEMENTS_LIMIT,
    TabWidgets, Timing, Toast, ToggleMode, UNWIRED_HOOKS, UiInput, UiState, added_system_id, is_wired, quota_per_frame,
    record_key, run_inline, slot_number,
};
pub use runtime::{CompatEntry, ORIGINAL_MAX_CITY_CELLS, SavedRuleset, compat_stamp_key, encode_compat_stamp};
pub use runtime::{ConfirmSpec, RegionButtonSpec, RegionProgress};
pub use runtime::{
    JOB_BOUNDS, JobBounds, REGION_JOB_BOUNDS, REGION_JOB_INPUT_BYTES, REGION_JOB_OUTPUT_BYTES, REGION_JOB_STORE_BYTES,
};
pub use screen::{ModRow, ModStatus};
pub use settings::{
    Control, Field, FieldKind, MAX_CHOICE_OPTIONS, MAX_DESCRIPTION_CHARS, MAX_LABEL_CHARS, MAX_LOCALE_TAG_CHARS,
    MAX_LOCALES, MAX_SCHEMA_JSON_BYTES, MAX_SETTINGS, MAX_TEXT_LEN, Schema, SchemaError, SettingsPage,
    SettingsSchemaError, SettingsSource, UnifiedSettings, Values, Widget, field_of, is_hidden_or_control,
    manifest_setting_def, parse_settings_schema, unified_settings, validate_settings_schema,
};
pub use wasm::{
    DESCRIBE_FUEL, DESCRIBE_MEMORY_BYTES, DESCRIBE_TABLE_ELEMENTS, DESCRIBE_TABLES, SettingsExtract,
    SettingsExtractError, describe_wasm_settings, extract_wasm_settings,
};
pub use watcher::{LiveWatcher, POLL_INTERVAL, Scanner};
pub use world::{BaseSystem, HolderKind, Order, WorldView};

/// Compile-time checks that what crosses a thread is `Send`.
const _: () = {
    const fn send<T: Send>() {}
    send::<Mods>();
    send::<Order>();
    send::<SavedRecord>();
    send::<ModStats>();
    send::<Job>();
    send::<ModControlTx>();
    send::<ModControl>();
    send::<LiveWatcher>();
};
