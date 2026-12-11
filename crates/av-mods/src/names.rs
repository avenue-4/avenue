//! Every name the host and the outside world agree on lives here and nowhere else: the file names, the
//! environment variables, the folder, and the names the wasm guest and the host agree on. The rest of the crate
//! (and its tests) writes these constants.

/// The manifest inside a package.
pub const MANIFEST_FILE: &str = "mod.toml";
/// The folder of a mod (a package's root or a mod's source folder) with its per-language texts, one
/// `<locale tag>.toml` file each.
pub const LOCALES_FOLDER: &str = "locales";
/// The extension of a locale file.
pub const LOCALE_EXTENSION: &str = "toml";
/// The extension of a package file in the mods folder.
pub const PACKAGE_EXTENSION: &str = "citymod";
/// The compiled code of a wasm mod inside its package.
pub const WASM_FILE: &str = "mod.wasm";
/// The folder of the settings folder the content of the loaded mods is unpacked into, one folder per mod (the
/// resource manager registers folders, not archives).
pub const CONTENT_FOLDER: &str = "content";
/// The player's choices (enabled and trusted mods) in the settings folder.
pub const CHOICES_FILE: &str = "choices.toml";
/// Replaces the mods folder. Port deviation: `AVENUE_MODS` / `AVENUE_MODS_SETTINGS`, not `GAME_MODS*`; tools/sc4kit and `mod_boot::isolate` set these.
pub const MODS_ENV: &str = "AVENUE_MODS";
/// Replaces the settings folder.
pub const SETTINGS_ENV: &str = "AVENUE_MODS_SETTINGS";
/// The folder of the port under the per-user data and config folders.
pub const APP_FOLDER: &str = "sc4port";

/// The module a wasm guest imports the host's functions from.
pub(crate) const IMPORT_MODULE: &str = "host";
/// The guest's exports.
pub(crate) const EXPORT_API: &str = "mod_api";
pub(crate) const EXPORT_ALLOC: &str = "mod_alloc";
pub(crate) const EXPORT_FREE: &str = "mod_free";
pub(crate) const EXPORT_REGISTER: &str = "mod_register";
pub(crate) const EXPORT_CALL: &str = "mod_call";
pub(crate) const EXPORT_JOB: &str = "mod_job";
pub(crate) const EXPORT_MEMORY: &str = "memory";
