//! The launcher's own settings (`avenue-launcher.toml`) and every folder the engine reads.
//!
//! The settings file was JSON (`avenue-launcher.json`) until launcher config version 2. On the first start with
//! only the JSON file present, [`LauncherConfig::load`] reads it, writes the TOML file and renames the JSON file
//! to `avenue-launcher.json.bak` (it is never deleted).
//!
//! The launcher keeps its files in a folder named after its bundle identifier ([`APP_FOLDER`]), which is not the
//! engine's default one, so every launch passes the engine the launcher's folders and the game reads where the
//! launcher writes:
//! - mods / mod settings: `crates/av-mods/src/paths.rs` (`ModPaths::resolve`; `AVENUE_MODS`,
//!   `AVENUE_MODS_SETTINGS`, always passed);
//! - game data: `crates/framework/src/install_dir.rs` + `crates/framework/src/os/{macos,unix,windows}.rs`
//!   (`AVENUE_GAMEDATA`, else the default Steam install);
//! - regions and plugins: `crates/avenue/src/platform.rs` `documents_folder` (the sandbox [`documents_dir`],
//!   passed as `AVENUE_DOCUMENTS`, or the real `~/Documents` with `AVENUE_REAL_USER_DIR=1` / `--real-user-dir`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::mods_profile::ModsProfile;

/// The launcher's folder under the per-user data and config folders: its bundle identifier (`tauri.conf.json`),
/// the folder the download page's uninstall steps name.
pub const APP_FOLDER: &str = "dev.avenue4.launcher";
/// `av_mods::names::MODS_ENV`.
pub const MODS_ENV: &str = "AVENUE_MODS";
/// `av_mods::names::SETTINGS_ENV`.
pub const SETTINGS_ENV: &str = "AVENUE_MODS_SETTINGS";
/// `framework::install_dir::GAMEDATA_ENV`.
pub const GAMEDATA_ENV: &str = "AVENUE_GAMEDATA";
/// `avenue::platform::DOCUMENTS_ENV`.
pub const DOCUMENTS_ENV: &str = "AVENUE_DOCUMENTS";
/// The launcher's settings file, in `<config dir>/dev.avenue4.launcher/`.
pub const CONFIG_FILE: &str = "avenue-launcher.toml";
/// The settings file of launchers before config version 2, migrated by [`LauncherConfig::load`].
pub const LEGACY_CONFIG_FILE: &str = "avenue-launcher.json";
/// The current config version: 2 is the TOML file with `display.resolution`; 3 drops `registryUrl`, splits the
/// error reports consent in two and makes a profile's `modsEnabled` follow from whether it is Vanilla.
pub const CONFIG_VERSION: u32 = 3;
/// The id of the profile that edits the engine's own settings folder (the one the in-game Mods screen uses).
pub const DEFAULT_PROFILE: &str = "enhanced";
/// The id of the original game with no mods. It always exists, its mods are always off, it cannot be deleted.
pub const VANILLA_PROFILE: &str = "vanilla";
/// `language` value that follows the system's language instead of a fixed one.
pub const SYSTEM_LANGUAGE: &str = "system";
/// The engine's built-in default HUD theme (`--ui-theme default`), what the Enhanced profile starts with.
pub const DEFAULT_UI_THEME: &str = crate::mods::DEFAULT_THEME;

/// One launch profile: a named mod set. Each profile has its own enabled mods, trust and mod settings
/// ([`Paths::settings_dir`]); the Vanilla profile has none.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// No longer shown or edited (the window only names profiles); kept so older files round-trip.
    pub description: String,
    /// Off: the engine starts with an empty settings folder, so no mod is enabled (the game with no mods).
    /// Derived since config version 3: off for [`VANILLA_PROFILE`] only, on for every other profile
    /// ([`LauncherConfig::normalize`]).
    pub mods_enabled: bool,
    /// Accent of the profile card (`amber`, `indigo`, `slate`, `teal`).
    pub accent: String,
    /// The in-game UI: `classic` (the game's own panels, the default), `console` or the id of an installed UI
    /// theme mod (`mods::ui_themes`). The Vanilla profile is always classic. Missing in a file (read as empty):
    /// [`LauncherConfig::normalize`] gives Enhanced the modern HUD and every other profile the classic UI.
    #[serde(default)]
    pub ui_theme: String,
    /// A theme folder of the player's own (`AVENUE_HTML_UI_DIR`), used with a non-classic `ui_theme`.
    pub ui_theme_dir: Option<String>,
    /// Windows 32-bit parity mode (`AVENUE_WIN32_PARITY=1`): the engine follows the original 32-bit Windows game
    /// where platforms differ. Off by default, and off for files written before the switch existed.
    #[serde(default)]
    pub win32_parity: bool,
    /// Which kinds of mod this profile builds and loads ([`ModsProfile`]): `compatibility` (every kind, the
    /// default, and the value of files written before the choice existed) or `wasm-only` (never native code).
    #[serde(default)]
    pub mods_profile: ModsProfile,
}

impl Profile {
    /// The mods this profile's settings folder starts with (`mods::seed_preset`): the official curated set for
    /// Enhanced, none for any other profile. Vanilla never has mods.
    pub fn mod_preset(&self) -> &'static [&'static str] {
        if self.mods_enabled && self.id == DEFAULT_PROFILE { crate::mods::ENHANCED_PRESET } else { &[] }
    }
}

impl Default for Profile {
    fn default() -> Self {
        Profile {
            id: "custom".into(),
            name: "Custom".into(),
            description: String::new(),
            mods_enabled: true,
            accent: "slate".into(),
            ui_theme: crate::mods::CLASSIC_THEME.into(),
            ui_theme_dir: None,
            win32_parity: false,
            mods_profile: ModsProfile::default(),
        }
    }
}

/// `-w` / `-f` (`avenue::app::prefs`, "f" / "w" switches). The engine's full screen is already a
/// borderless desktop-sized window (`SDL_WINDOW_FULLSCREEN_DESKTOP`, avenue main.rs docs).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WindowMode {
    Windowed,
    Fullscreen,
}

/// Where the game's window size comes from.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Resolution {
    /// The size of the display the game opens on, in points, read when the game is launched
    /// (`launch::auto_resolution`), passed as `-r<w>x<h>x32` with `-CustomResolution:enabled`.
    Auto,
    /// No `-r`: the size saved in the game's video preferences.
    Saved,
    /// `width` x `height`.
    Custom,
}

/// The engine's frame-rate badge (`AVENUE_FPS_HUD`), for every profile: a display switch, never a mod.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FpsHudMode {
    /// No badge.
    #[default]
    Off,
    /// Frames per second.
    Fps,
    /// Frames per second and the frame time in milliseconds.
    FpsTime,
    /// Frame rate, frame time and the engine's per-phase timings.
    Advanced,
}

impl FpsHudMode {
    /// The value of `AVENUE_FPS_HUD` (the same name the settings file uses).
    pub const fn env_value(self) -> &'static str {
        match self {
            FpsHudMode::Off => "off",
            FpsHudMode::Fps => "fps",
            FpsHudMode::FpsTime => "fps_time",
            FpsHudMode::Advanced => "advanced",
        }
    }
}

/// Display, audio and engine flags.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Display {
    pub window_mode: WindowMode,
    /// Missing in files written before config version 2: [`LauncherConfig::normalize`] then picks `custom` when
    /// a width and height are set (the config keeps its size), else `auto` (the display's size). `saved` is only
    /// ever the player's own choice. (The field default is `None`, not [`Display::default`]'s `auto`, so a file
    /// with a size of its own is told apart.)
    #[serde(default)]
    pub resolution: Option<Resolution>,
    /// `-r<w>x<h>x32` when `resolution` is `custom`.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// `-CustomResolution:enabled`: accept a size that is not one of the display's modes.
    pub custom_resolution: bool,
    /// `AVENUE_VSYNC=1`.
    pub vsync: bool,
    /// `AVENUE_MAX_FPS=n`; 0 is no cap.
    pub max_fps: u32,
    /// `AVENUE_ORIGINAL_FPS_CAP=1`: the original 30/20/15 fps per sim speed.
    pub original_fps_cap: bool,
    /// `AVENUE_MUTE=1`.
    pub mute: bool,
    /// `-intro:off`.
    pub skip_intro: bool,
    /// `AVENUE_FPS_HUD`: the frame-rate badge. Missing in files written before it existed: off.
    #[serde(default)]
    pub fps_hud: FpsHudMode,
}

/// A new config plays full screen at the display's own size: the engine's full screen is a desktop-sized
/// borderless window, so nothing changes the display's mode. A saved config keeps its own `windowMode`.
impl Default for Display {
    fn default() -> Self {
        Display {
            window_mode: WindowMode::Fullscreen,
            resolution: Some(Resolution::Auto),
            width: None,
            height: None,
            custom_resolution: false,
            vsync: false,
            max_fps: 0,
            original_fps_cap: false,
            mute: false,
            skip_intro: false,
            fps_hud: FpsHudMode::Off,
        }
    }
}

/// What the launcher window does while the game runs. It comes back when the game exits.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WhilePlaying {
    #[default]
    Keep,
    Minimize,
    Hide,
}

/// Settings > Updates, also changed from the startup update dialog. The engine updates on its own unless the
/// player turns it off; every other switch starts off. An update that changes what a mod may do, the mod API, or
/// the save format is never applied on its own, whatever these switches say (`auto_update.rs`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Updates {
    /// The single switch of launchers before the per-part switches. Read only: [`LauncherConfig::normalize`]
    /// turns `true` into `auto_update_engine` and `auto_update_launcher`, then drops it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_install: Option<bool>,
    /// After an engine update, delete the installed engine versions other than the active one and the one
    /// before it (kept for a rollback).
    pub keep_two_engines: bool,
    /// Update installed mods at start when the update is safe: same capabilities or fewer, same mod API line,
    /// no breaking change, not native code, not pinned.
    pub auto_update_mods: bool,
    /// With `auto_update_mods`: only mods the Avenue team verified update on their own.
    pub auto_update_mods_verified_only: bool,
    /// Install a signed engine update at start when it has no breaking change and keeps the mod API line. On by
    /// default; a file that has the switch keeps its value.
    pub auto_update_engine: bool,
    /// Install a signed launcher update at start (it takes effect at the next start).
    pub auto_update_launcher: bool,
    /// Mod ids that never update on their own (the Mods page's pin).
    pub pinned_mods: BTreeSet<String>,
    /// The engine version the player chose to skip: the startup check does not offer it again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped_engine_version: Option<String>,
    /// The launcher version the player chose to skip.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped_launcher_version: Option<String>,
    /// Mod id -> the version of it the player chose to skip.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub skipped_mod_versions: BTreeMap<String, String>,
}

impl Default for Updates {
    fn default() -> Self {
        Updates {
            auto_install: None,
            keep_two_engines: true,
            auto_update_mods: false,
            auto_update_mods_verified_only: true,
            auto_update_engine: true,
            auto_update_launcher: false,
            pinned_mods: BTreeSet::new(),
            skipped_engine_version: None,
            skipped_launcher_version: None,
            skipped_mod_versions: BTreeMap::new(),
        }
    }
}

impl Updates {
    /// Folds the old single switch into the per-part ones and drops values that cannot be right: ids that are not
    /// mod ids and versions that are not semver.
    pub fn normalize(&mut self) {
        match self.auto_install.take() {
            Some(true) => {
                self.auto_update_engine = true;
                self.auto_update_launcher = true;
            }
            // A file from before the per-part switches, with the old switch off: the engine stays off too.
            Some(false) => self.auto_update_engine = false,
            None => {}
        }
        self.pinned_mods.retain(|id| crate::mods::valid_id(id));
        self.skipped_mod_versions.retain(|id, v| crate::mods::valid_id(id) && semver::Version::parse(v).is_ok());
        for v in [&mut self.skipped_engine_version, &mut self.skipped_launcher_version] {
            if v.as_deref().is_some_and(|s| semver::Version::parse(s.trim()).is_err()) {
                *v = None;
            }
        }
    }
}

/// One extra environment variable.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EnvVar {
    pub key: String,
    pub value: String,
}

impl Display {
    /// `resolution`, for a file that does not have it: `custom` when it has a width and height, else `auto`, so
    /// the game opens at the display's size instead of the size it saved (the old 1024x768).
    pub fn resolution_mode(&self) -> Resolution {
        self.resolution.unwrap_or(if self.width.is_some() && self.height.is_some() {
            Resolution::Custom
        } else {
            Resolution::Auto
        })
    }
}

/// Everything in `avenue-launcher.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct LauncherConfig {
    pub version: u32,
    /// Overrides the detected engine binary.
    pub binary_path: Option<String>,
    /// Overrides the detected game data folder (`AVENUE_GAMEDATA`).
    pub game_data_dir: Option<String>,
    /// Overrides the mods folder (`AVENUE_MODS`).
    pub mods_dir: Option<String>,
    /// `--real-user-dir`: play on the real `~/Documents/SimCity 4` instead of the engine's sandbox copy.
    pub real_user_dir: bool,
    pub active_profile: String,
    pub profiles: Vec<Profile>,
    pub display: Display,
    pub extra_args: String,
    pub extra_env: Vec<EnvVar>,
    // The registry URL is not a setting since config version 3: it is fixed at build time
    // (`registry::registry_url`). A `registryUrl` key in an older file is ignored.
    /// The launcher's language (one of `LANGUAGES`, or [`SYSTEM_LANGUAGE`]). `None` (the default, and what every
    /// migration leaves) means not chosen yet: the window shows its language picker first. `normalize` drops a
    /// code it does not know.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// What the launcher window does while the game runs.
    pub while_playing: WhilePlaying,
    pub updates: Updates,
    /// Consent for crash reports (the engine crashed or panicked; `crate::error_reports`). `None` (the default,
    /// and what every migration leaves) means never answered, so nothing is sent. Only
    /// `error_reports::grant` writes "granted"; `save_launcher_config` keeps the value already on disk whatever
    /// the window sends ([`LauncherConfig::keep_consent_of`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crash_reports: Option<crate::error_reports::ConsentRecord>,
    /// Consent for launcher error reports (a failure of the launcher itself). Same rules as `crash_reports`,
    /// and independent of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launcher_reports: Option<crate::error_reports::ConsentRecord>,
}

impl Default for LauncherConfig {
    fn default() -> Self {
        LauncherConfig {
            version: CONFIG_VERSION,
            binary_path: None,
            game_data_dir: None,
            mods_dir: None,
            real_user_dir: false,
            active_profile: DEFAULT_PROFILE.into(),
            profiles: vec![
                Profile {
                    id: VANILLA_PROFILE.into(),
                    name: "Vanilla 1:1".into(),
                    description: "The original game, no mods. Behaviour identical to SimCity 4 Deluxe.".into(),
                    mods_enabled: false,
                    accent: "slate".into(),
                    ..Profile::default()
                },
                // The official mods of `mods::ENHANCED_PRESET` (`Profile::mod_preset`). Every built-in profile of a
                // new config starts on the classic interface; a saved config keeps its own theme.
                Profile {
                    id: DEFAULT_PROFILE.into(),
                    name: "Enhanced".into(),
                    description: "Your mod set, shared with the in-game Mods screen.".into(),
                    mods_enabled: true,
                    accent: "amber".into(),
                    ..Profile::default()
                },
                Profile {
                    id: "custom".into(),
                    name: "Custom".into(),
                    description: "A separate mod set with its own choices and settings.".into(),
                    mods_enabled: true,
                    accent: "indigo".into(),
                    ..Profile::default()
                },
            ],
            display: Display::default(),
            extra_args: String::new(),
            extra_env: Vec::new(),
            language: None,
            while_playing: WhilePlaying::Keep,
            updates: Updates::default(),
            crash_reports: None,
            launcher_reports: None,
        }
    }
}

impl LauncherConfig {
    pub fn path() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join(APP_FOLDER).join(CONFIG_FILE))
    }

    /// The saved config, or the defaults when there is none. A file that does not parse is kept aside as
    /// `.bak` and the defaults are used, so a hand edit never locks the launcher out.
    pub fn load() -> LauncherConfig {
        match Self::path() {
            Some(path) => Self::load_from(&path),
            None => LauncherConfig::default(),
        }
    }

    /// [`LauncherConfig::load`] for the TOML file at `path`, migrating `avenue-launcher.json` next to it when
    /// only that one exists. A file that is there but cannot be used (not text, not valid TOML, unreadable) is set
    /// aside first ([`set_aside`]), so the next save never replaces the player's only copy.
    pub fn load_from(path: &Path) -> LauncherConfig {
        match std::fs::read(path) {
            Ok(bytes) => match std::str::from_utf8(&bytes).map_err(|e| e.to_string()).and_then(Self::from_toml) {
                Ok(cfg) => cfg,
                Err(_) => {
                    set_aside(path, Some(&bytes), "toml.bak", |from, to| std::fs::rename(from, to));
                    LauncherConfig::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let legacy = path.with_file_name(LEGACY_CONFIG_FILE);
                match std::fs::read_to_string(&legacy) {
                    Ok(text) => migrate_json(&text, path, &legacy),
                    Err(_) => LauncherConfig::default(),
                }
            }
            Err(_) => {
                set_aside(path, None, "toml.bak", |from, to| std::fs::rename(from, to));
                LauncherConfig::default()
            }
        }
    }

    pub fn from_toml(text: &str) -> Result<LauncherConfig, String> {
        let mut cfg: LauncherConfig = toml::from_str(text).map_err(|e| e.to_string())?;
        if cfg.version < 2 {
            // Auto did not exist before version 2; an `auto` here can only be the default of a missing table.
            cfg.display.resolution = None;
        }
        cfg.normalize();
        Ok(cfg)
    }

    /// The file's text: a header saying what the file is, then the settings, each table with a comment.
    pub fn to_toml(&self) -> Result<String, String> {
        let body = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        let mut out = String::from(TOML_HEADER);
        for line in body.lines() {
            if line.starts_with('[') && !out.ends_with("\n\n") {
                out.push('\n');
            }
            if let Some(comment) = TABLE_COMMENTS.iter().find(|(header, _)| line == *header).map(|(_, c)| c)
                && !out.contains(comment)
            {
                out.push_str(comment);
                out.push('\n');
            }
            out.push_str(line);
            out.push('\n');
        }
        Ok(out)
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::path().ok_or("no user config folder")?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        write_atomic(path, &self.to_toml()?)
    }

    /// Keeps the invariants the UI relies on: at least one profile, ids that are folder names and unique, an
    /// active one, a Vanilla profile with its mods off and every other profile with its mods on.
    pub fn normalize(&mut self) {
        if self.profiles.is_empty() {
            self.profiles = LauncherConfig::default().profiles;
        }
        let mut seen = std::collections::BTreeSet::new();
        for p in &mut self.profiles {
            p.id = sanitize_id(&p.id);
            let base = p.id.clone();
            let mut n = 2;
            while !seen.insert(p.id.clone()) {
                p.id = format!("{base}-{n}");
                n += 1;
            }
            p.mods_enabled = p.id != VANILLA_PROFILE;
            if p.name.trim().is_empty() {
                p.name = p.id.clone();
            }
            // The classic UI is the default, and the only one of the original game; Enhanced starts on the default
            // HUD theme, also when its file never named a theme. A file of an older launcher names that theme
            // `console`.
            if p.id == VANILLA_PROFILE {
                p.ui_theme = crate::mods::CLASSIC_THEME.into();
            } else if p.ui_theme.trim().is_empty() {
                p.ui_theme = if p.id == DEFAULT_PROFILE { DEFAULT_UI_THEME } else { crate::mods::CLASSIC_THEME }.into();
            } else if p.ui_theme.trim() == crate::mods::CONSOLE_ALIAS {
                p.ui_theme = DEFAULT_UI_THEME.into();
            }
            if p.id == VANILLA_PROFILE || p.ui_theme_dir.as_deref().is_some_and(|d| d.trim().is_empty()) {
                p.ui_theme_dir = None;
            }
        }
        if !self.profiles.iter().any(|p| p.id == VANILLA_PROFILE) {
            let vanilla = LauncherConfig::default().profiles.into_iter().find(|p| p.id == VANILLA_PROFILE);
            self.profiles.insert(0, vanilla.expect("the defaults have a Vanilla profile"));
        }
        if !self.profiles.iter().any(|p| p.id == self.active_profile) {
            self.active_profile = self.profiles[0].id.clone();
        }
        for field in [&mut self.binary_path, &mut self.game_data_dir, &mut self.mods_dir] {
            if field.as_deref().is_some_and(|s| s.trim().is_empty()) {
                *field = None;
            }
        }
        if self.language.as_deref().is_some_and(|code| code != SYSTEM_LANGUAGE && !LANGUAGES.contains(&code)) {
            self.language = None;
        }
        self.display.resolution = Some(self.display.resolution_mode());
        self.updates.normalize();
        self.version = CONFIG_VERSION;
    }

    /// A config the window sent, with the consent records this launcher holds (and wrote to disk) instead of
    /// whatever the window put there: only `set_error_reports_consent` changes them.
    pub fn keep_consent_of(&mut self, held: &LauncherConfig) {
        self.crash_reports = held.crash_reports.clone();
        self.launcher_reports = held.launcher_reports.clone();
    }

    /// A config the window sent, with the update preferences this launcher holds: only the update commands
    /// change them, so a window holding an older copy cannot undo a pin, a skipped version or the skip a
    /// rollback recorded.
    pub fn keep_update_preferences_of(&mut self, held: &LauncherConfig) {
        self.updates = held.updates.clone();
    }

    pub fn profile(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    pub fn active(&self) -> &Profile {
        self.profile(&self.active_profile).unwrap_or(&self.profiles[0])
    }
}

/// The top of `avenue-launcher.toml`.
/// The languages the window has (launcher/src/i18n), as BCP 47 codes.
pub const LANGUAGES: &[&str] = &["en", "es", "pt-BR", "ru", "zh-CN", "de"];

const TOML_HEADER: &str = "\
# Avenue Launcher settings.
#
# The launcher writes this file whenever you change something in its Settings or Profiles & data screens. You can
# edit it by hand while the launcher is closed. If it no longer parses, the launcher moves it to
# avenue-launcher.toml.bak and starts with the defaults.
#
# Paths left out (binaryPath, gameDataDir, modsDir) are detected. language is the launcher's language: en, es, pt-BR,
# ru, zh-CN, de or system (follow the computer). Left out, the launcher asks on its next start. whilePlaying is
# keep, minimize or hide.

";

/// A comment above the first line of each table.
const TABLE_COMMENTS: &[(&str, &str)] = &[
    (
        "[display]",
        "# How the game window opens (Settings > Display, Audio & startup). resolution is \"auto\" (the size of the\n\
         # display, read at each launch), \"saved\" (the size saved by the game) or \"custom\" (width x height).\n\
         # fpsHud is the frame-rate badge: \"off\", \"fps\", \"fps_time\" or \"advanced\".",
    ),
    (
        "[[profiles]]",
        "# Profiles (Profiles & data): each one is a named mod set with its own enabled mods, trust and settings.\n\
         # The vanilla profile is the original game with no mods (its modsEnabled is always false).",
    ),
    ("[updates]", "# Settings > Updates."),
    ("[[extraEnv]]", "# Extra environment variables passed to the engine (Settings > Engine)."),
    (
        "[crashReports]",
        "# Crash reports (Settings > Data & privacy). Sent only while consent = \"granted\", which only the launcher's\n\
         # own switch writes. Anything else, or no table at all, means nothing is sent.",
    ),
    (
        "[launcherReports]",
        "# Launcher error reports (Settings > Data & privacy). Same rules as crashReports, chosen separately.",
    ),
];

/// Reads a pre-version-2 `avenue-launcher.json`, writes `toml_path`, then renames the JSON file to
/// `avenue-launcher.json.bak` (or the next free `.bak.N`). The JSON file is never deleted; if the TOML file
/// cannot be written it stays where it is and the next start tries again. An error reports consent is never
/// carried over: the JSON format never had one, and a migration must not produce one.
fn migrate_json(text: &str, toml_path: &Path, json_path: &Path) -> LauncherConfig {
    let Ok(mut cfg) = serde_json::from_str::<LauncherConfig>(text) else {
        let _ = std::fs::rename(json_path, free_name(&json_path.with_extension("json.bak")));
        return LauncherConfig::default();
    };
    cfg.crash_reports = None;
    cfg.launcher_reports = None;
    // The JSON format had no resolution: keep the size it had as custom, else open at the display's size.
    cfg.display.resolution = None;
    cfg.normalize();
    if cfg.save_to(toml_path).is_ok() {
        let _ = std::fs::rename(json_path, free_name(&json_path.with_extension("json.bak")));
    }
    cfg
}

/// Moves a settings file that cannot be used to the next free `<name>.<backup_ext>` ([`free_name`]), retrying while
/// another program holds it. When it still cannot be renamed, the `bytes` already read from it are written there
/// instead, so a copy exists before the launcher starts on the defaults and its next save replaces the file.
fn set_aside(
    path: &Path,
    bytes: Option<&[u8]>,
    backup_ext: &str,
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) {
    let backup = free_name(&path.with_extension(backup_ext));
    if retry_while_locked(|| rename(path, &backup), std::thread::sleep).is_err()
        && let Some(bytes) = bytes
    {
        let _ = std::fs::write(&backup, bytes);
    }
}

/// `path`, or `path.1`, `path.2`, ... when it exists, so an older backup is never overwritten.
fn free_name(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    (1..)
        .map(|n| PathBuf::from(format!("{}.{n}", path.display())))
        .find(|p| !p.exists())
        .unwrap_or_else(|| path.to_path_buf())
}

/// A profile id usable as a folder name.
fn sanitize_id(id: &str) -> String {
    let s: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' })
        .collect();
    if s.is_empty() { "profile".into() } else { s }
}

/// How long a rename the OS refused because another program holds the file for a moment (an antivirus scan, a
/// search indexer) waits before each new try: four more tries, under a second in all.
pub const LOCK_BACKOFF: [std::time::Duration; 4] = [
    std::time::Duration::from_millis(50),
    std::time::Duration::from_millis(100),
    std::time::Duration::from_millis(200),
    std::time::Duration::from_millis(400),
];

/// Runs `op` (a rename) and, while it fails because the file is held by another program, tries again after each
/// delay of [`LOCK_BACKOFF`], waiting with `pause`. Any other error, or a lock that outlasts every try, is
/// returned as it is.
pub fn retry_while_locked(
    mut op: impl FnMut() -> std::io::Result<()>,
    mut pause: impl FnMut(std::time::Duration),
) -> std::io::Result<()> {
    let mut waits = LOCK_BACKOFF.iter();
    loop {
        match op() {
            Err(e) if held_by_another_program(&e) => match waits.next() {
                Some(&delay) => pause(delay),
                None => return Err(e),
            },
            done => return done,
        }
    }
}

/// Whether an error means another program holds the file for now, so the same call may succeed a moment later.
fn held_by_another_program(e: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    if matches!(e.kind(), ErrorKind::PermissionDenied | ErrorKind::ResourceBusy) {
        return true;
    }
    // A sharing or lock violation: another process has the file open without sharing it.
    #[cfg(target_os = "windows")]
    if matches!(e.raw_os_error(), Some(32 | 33)) {
        return true;
    }
    false
}

/// `av_mods::choices::write_atomic`: the whole text goes to a temporary file of this writer alone in the same
/// folder, is flushed to the disk, and only then renamed over `path`, so a reader (or a crash) never sees half a
/// file and two writers never share a temporary file.
pub fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    write_atomic_with(path, text, |from, to| std::fs::rename(from, to))
}

/// Held by each rename of [`write_atomic_with`], so this process's writers put their files in place one at a time.
/// Windows refuses to replace a file that another rename is replacing at that moment ("access denied"), and
/// writers racing each other could keep a file busy past every retry of [`retry_while_locked`]. Other programs
/// holding the file (an antivirus scan, a second launcher) are still covered by those retries.
static RENAME_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// [`write_atomic`] with the rename that puts the temporary file in place given by the caller (a test).
fn write_atomic_with(
    path: &Path,
    text: &str,
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), String> {
    use std::io::Write;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(path.file_name().unwrap_or_default());
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    tmp_name.push(format!(".{}-{n}.tmp", std::process::id()));
    let tmp = dir.join(tmp_name);
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()).and_then(|()| f.sync_all()))
        .map_err(|e| format!("{}: {e}", tmp.display()))
        .and_then(|()| {
            let _turn = RENAME_TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            retry_while_locked(|| rename(&tmp, path), std::thread::sleep)
                .map_err(|e| format!("{}: {e}", path.display()))
        });
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// An environment variable as `ModPaths::resolve` reads it: empty counts as unset.
fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The folders of one launch.
#[derive(Debug, Clone)]
pub struct Paths {
    pub mods_dir: PathBuf,
    /// The engine's own settings folder (`ModPaths` without `AVENUE_MODS_SETTINGS`).
    pub engine_settings_dir: PathBuf,
    /// Where the launcher keeps the folders of the profiles that are not the default one.
    pub profiles_dir: PathBuf,
}

impl Paths {
    pub fn resolve(cfg: &LauncherConfig) -> Result<Paths, String> {
        let data = dirs::data_dir().ok_or("no user data folder")?;
        let config = dirs::config_dir().ok_or("no user config folder")?;
        let mods_dir = cfg
            .mods_dir
            .as_ref()
            .map(PathBuf::from)
            .or_else(|| env_path(MODS_ENV))
            .unwrap_or_else(|| data.join(APP_FOLDER).join("Mods"));
        let engine_settings_dir = env_path(SETTINGS_ENV).unwrap_or_else(|| config.join(APP_FOLDER).join("ModSettings"));
        let profiles_dir = config.join(APP_FOLDER).join("LauncherProfiles");
        Ok(Paths { mods_dir, engine_settings_dir, profiles_dir })
    }

    /// The settings folder a profile's engine reads (`AVENUE_MODS_SETTINGS`): the engine's own one for the
    /// default profile, a folder of its own for the others, and an always-empty folder when the profile's
    /// mods are off (no `choices.toml` = nothing enabled, `av_mods::choices`).
    pub fn settings_dir(&self, profile: &Profile) -> PathBuf {
        if !profile.mods_enabled {
            return self.profiles_dir.join(&profile.id).join("NoMods");
        }
        if profile.id == DEFAULT_PROFILE {
            self.engine_settings_dir.clone()
        } else {
            self.profiles_dir.join(&profile.id).join("ModSettings")
        }
    }
}

/// The library folders a Steam `libraryfolders.vdf` lists (one `"path"` entry per drive the player added).
pub fn parse_steam_libraries(vdf: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for line in vdf.lines() {
        let mut quoted = line.trim().split('"').skip(1).step_by(2);
        if quoted.next() == Some("path")
            && let Some(value) = quoted.next()
        {
            // VDF escapes a backslash as `\\`.
            let path = PathBuf::from(value.replace("\\\\", "\\"));
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

/// Every Steam library of this computer: the Steam folders' own `steamapps` and each folder their
/// `libraryfolders.vdf` lists, so a game installed on another drive is found.
fn steam_libraries(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for root in roots {
        if !out.contains(root) {
            out.push(root.clone());
        }
        if let Ok(text) = std::fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) {
            for lib in parse_steam_libraries(&text) {
                if !out.contains(&lib) {
                    out.push(lib);
                }
            }
        }
    }
    out
}

/// The places the game's data may be (`framework::os::game_data_candidates` plus the other stores the player may
/// have bought it from): Steam on every drive its `libraryfolders.vdf` lists, GOG Galaxy, the EA App / Origin and
/// the default installer folders. `AVENUE_GAMEDATA` is read by the caller.
pub fn game_data_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let home = dirs::home_dir();
    if cfg!(target_os = "macos") {
        let mut roots = Vec::new();
        if let Some(h) = &home {
            roots.push(h.join("Library/Application Support/Steam"));
        }
        for lib in steam_libraries(&roots) {
            for name in ["SimCity 4 Deluxe", "SimCity 4 Deluxe Edition"] {
                out.push(
                    lib.join("steamapps/common").join(name).join("Sim City 4 Deluxe Edition.app/Contents/GameData"),
                );
                out.push(
                    lib.join("steamapps/common").join(name).join("SimCity 4 Deluxe Edition.app/Contents/GameData"),
                );
            }
        }
        for app in ["SimCity 4 Deluxe Edition.app", "Sim City 4 Deluxe Edition.app", "SimCity 4.app"] {
            out.push(PathBuf::from("/Applications").join(app).join("Contents/GameData"));
        }
        // The Mac App Store / GOG installers put the game in the Games folders.
        out.push(PathBuf::from(
            "/Applications/GOG Games/SimCity 4 Deluxe Edition/SimCity 4 Deluxe Edition.app/Contents/GameData",
        ));
    } else if cfg!(target_os = "windows") {
        let mut program_files: Vec<PathBuf> = Vec::new();
        for var in ["ProgramFiles(x86)", "ProgramFiles", "ProgramW6432"] {
            if let Some(pf) = std::env::var_os(var).map(PathBuf::from)
                && !program_files.contains(&pf)
            {
                program_files.push(pf);
            }
        }
        for fallback in [r"C:\Program Files (x86)", r"C:\Program Files"] {
            let pf = PathBuf::from(fallback);
            if !program_files.contains(&pf) {
                program_files.push(pf);
            }
        }
        let roots: Vec<PathBuf> = program_files.iter().map(|pf| pf.join("Steam")).collect();
        for lib in steam_libraries(&roots) {
            for name in ["SimCity 4 Deluxe", "SimCity 4 Deluxe Edition"] {
                out.push(lib.join(r"steamapps\common").join(name));
            }
        }
        for pf in &program_files {
            // GOG Galaxy, the EA App (`EA Games`), Origin and the original installers.
            for rel in [
                r"GOG Galaxy\Games\SimCity 4 Deluxe Edition",
                r"GOG Games\SimCity 4 Deluxe Edition",
                r"EA Games\SimCity 4 Deluxe Edition",
                r"EA Games\SimCity 4 Deluxe",
                r"Origin Games\SimCity 4 Deluxe Edition",
                r"Origin Games\SimCity 4 Deluxe",
                r"Maxis\SimCity 4 Deluxe",
                r"Maxis\SimCity 4",
            ] {
                out.push(pf.join(rel));
            }
        }
        for drive in ['C', 'D', 'E', 'F'] {
            out.push(PathBuf::from(format!(r"{drive}:\GOG Games\SimCity 4 Deluxe Edition")));
            out.push(PathBuf::from(format!(r"{drive}:\Games\SimCity 4 Deluxe Edition")));
        }
    } else {
        const APP: &str = "steamapps/common/SimCity 4 Deluxe";
        let mut roots = Vec::new();
        if let Some(d) = dirs::data_dir() {
            roots.push(d.join("Steam"));
        }
        if let Some(h) = &home {
            roots.push(h.join(".steam/steam"));
            roots.push(h.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
        }
        for lib in steam_libraries(&roots) {
            out.push(lib.join(APP));
        }
        if let Some(h) = &home {
            out.push(h.join("GOG Games/SimCity 4 Deluxe Edition/game"));
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    out.retain(|p| seen.insert(p.clone()));
    out
}

/// The Documents folder the engine plays on (`avenue::platform::documents_folder`): the player's real one with
/// `real_user_dir`, else the sandbox (`AVENUE_DOCUMENTS`, else `<data>/dev.avenue4.launcher/Documents`), which every
/// launch passes as `AVENUE_DOCUMENTS`.
pub fn documents_dir(real_user_dir: bool) -> Option<PathBuf> {
    if real_user_dir {
        dirs::document_dir()
    } else if let Some(d) = env_path(DOCUMENTS_ENV) {
        Some(d)
    } else if cfg!(target_os = "macos") {
        Some(dirs::home_dir()?.join("Library/Application Support").join(APP_FOLDER).join("Documents"))
    } else {
        Some(dirs::data_dir()?.join(APP_FOLDER).join("Documents"))
    }
}

/// The regions folder the engine plays on ([`documents_dir`] + "SimCity 4/Regions").
pub fn regions_dir(real_user_dir: bool) -> Option<PathBuf> {
    Some(documents_dir(real_user_dir)?.join("SimCity 4").join("Regions"))
}

/// The `Plugins` folder the engine reads classic plugins from: next to the regions, in the documents folder
/// the game plays on (the sandbox copy, or the real `Documents/SimCity 4` with `--real-user-dir`).
pub fn plugins_dir(real_user_dir: bool) -> Option<PathBuf> {
    Some(regions_dir(real_user_dir)?.parent()?.join("Plugins"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("avenue-cfg-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Behaviour: many writers of one file at once (two launcher windows, the update check racing a toggle) each
    /// replace it whole: every write succeeds, the file ends as exactly one writer's text, and no temporary file is
    /// left in the folder.
    /// Why: every writer used the same `<name>.tmp`, so one truncated another's half-written file, renamed it into
    /// place, and the other's rename then failed because its temporary file was gone.
    #[test]
    fn concurrent_atomic_writes_never_share_a_temporary_file() {
        let dir = tmp();
        let path = dir.join("choices.toml");
        let texts: Vec<String> =
            (0..8).map(|t| format!("enabled = [\"m{t}\"]\n#{}\n", "x".repeat(2048 * (t + 1)))).collect();
        let writers: Vec<_> = texts
            .iter()
            .cloned()
            .map(|text| {
                let path = path.clone();
                std::thread::spawn(move || {
                    (0..60).map(|_| write_atomic(&path, &text)).collect::<Result<Vec<()>, String>>()
                })
            })
            .collect();
        for w in writers {
            w.join().unwrap().expect("every write succeeds");
        }
        let end = std::fs::read_to_string(&path).unwrap();
        assert!(texts.contains(&end), "the file is one writer's whole text ({} bytes)", end.len());
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["choices.toml"], "no temporary file is left");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Behaviour: writers of one file in this process take turns at the rename that puts their text in place, so
    /// no two renames over the file ever run at once.
    /// Why: Windows refuses to replace a file that another rename is replacing at that moment ("access denied",
    /// os error 5). Eight writers racing each other kept the file busy past every retry of
    /// [`retry_while_locked`], so a settings write failed.
    #[test]
    fn renames_over_one_file_in_this_process_never_overlap() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let dir = tmp();
        let path = dir.join("choices.toml");
        let (in_flight, overlaps) =
            (std::sync::Arc::new(AtomicUsize::new(0)), std::sync::Arc::new(AtomicUsize::new(0)));
        let writers: Vec<_> = (0..8)
            .map(|t| {
                let (path, in_flight, overlaps) = (path.clone(), in_flight.clone(), overlaps.clone());
                std::thread::spawn(move || {
                    for _ in 0..20 {
                        write_atomic_with(&path, &format!("enabled = [\"m{t}\"]\n"), |from, to| {
                            if in_flight.fetch_add(1, SeqCst) > 0 {
                                overlaps.fetch_add(1, SeqCst);
                            }
                            std::thread::sleep(std::time::Duration::from_millis(1));
                            let renamed = std::fs::rename(from, to);
                            in_flight.fetch_sub(1, SeqCst);
                            renamed
                        })
                        .expect("every write succeeds");
                    }
                })
            })
            .collect();
        for w in writers {
            w.join().unwrap();
        }
        assert_eq!(overlaps.load(SeqCst), 0, "a rename started while another one over the same file was running");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Behaviour: a rename refused because another program holds the file is tried again after 50, 100, 200 and
    /// 400 ms and succeeds once the hold ends; a hold that outlasts the four tries, and any other error at once,
    /// are returned.
    /// Why: Windows Defender opens every new file to scan it, and a rename made in that moment fails with "access
    /// denied"; one failed try is not a reason to fail a settings write or an engine swap.
    #[test]
    fn a_rename_held_by_another_program_is_tried_again_with_backoff() {
        use std::io::{Error, ErrorKind};
        let run = |fails: u32, kind: ErrorKind| {
            let (mut tries, mut waits) = (0u32, Vec::new());
            let r = retry_while_locked(
                || {
                    tries += 1;
                    if tries <= fails { Err(Error::from(kind)) } else { Ok(()) }
                },
                |d| waits.push(d.as_millis()),
            );
            (r.map_err(|e| e.kind()), tries, waits)
        };
        assert_eq!(run(0, ErrorKind::PermissionDenied), (Ok(()), 1, vec![]));
        assert_eq!(run(2, ErrorKind::PermissionDenied), (Ok(()), 3, vec![50, 100]));
        assert_eq!(run(4, ErrorKind::PermissionDenied), (Ok(()), 5, vec![50, 100, 200, 400]));
        assert_eq!(run(5, ErrorKind::PermissionDenied), (Err(ErrorKind::PermissionDenied), 5, vec![50, 100, 200, 400]));
        assert_eq!(run(1, ErrorKind::ResourceBusy), (Ok(()), 2, vec![50]));
        assert_eq!(run(1, ErrorKind::NotFound), (Err(ErrorKind::NotFound), 1, vec![]), "only a hold is retried");
        assert_eq!(run(1, ErrorKind::CrossesDevices), (Err(ErrorKind::CrossesDevices), 1, vec![]));
    }

    #[test]
    fn toml_round_trip_is_commented_and_stable() {
        let mut cfg = LauncherConfig::default();
        cfg.extra_env.push(EnvVar { key: "RUST_LOG".into(), value: "info".into() });
        cfg.binary_path = Some("/opt/avenue/avenue".into());
        let text = cfg.to_toml().unwrap();
        assert!(text.starts_with("# Avenue Launcher settings."));
        for needle in [
            "activeProfile = \"enhanced\"",
            "whilePlaying = \"keep\"",
            "[updates]",
            "[display]",
            "resolution = \"auto\"",
            "[[profiles]]",
            "[[extraEnv]]",
            "binaryPath = ",
        ] {
            assert!(text.contains(needle), "{needle}\n{text}");
        }
        assert_eq!(text.matches("# Profiles (Profiles & data)").count(), 1);
        assert!(!text.contains("registryUrl") && !text.contains("crashReports") && !text.contains("launcherReports"));
        assert_eq!(LauncherConfig::from_toml(&text).unwrap(), cfg);
    }

    #[test]
    fn language_is_unset_until_chosen_and_unknown_codes_are_dropped() {
        let cfg = LauncherConfig::default();
        assert_eq!(cfg.language, None);
        assert!(!cfg.to_toml().unwrap().contains("\nlanguage = "));

        let mut chosen = LauncherConfig { language: Some("pt-BR".into()), ..LauncherConfig::default() };
        chosen.normalize();
        let text = chosen.to_toml().unwrap();
        assert!(text.contains("language = \"pt-BR\""), "{text}");
        assert_eq!(LauncherConfig::from_toml(&text).unwrap().language.as_deref(), Some("pt-BR"));

        let mut unknown = LauncherConfig { language: Some("klingon".into()), ..LauncherConfig::default() };
        unknown.normalize();
        assert_eq!(unknown.language, None);
    }

    #[test]
    fn json_is_migrated_once_and_kept_as_bak() {
        let dir = tmp();
        let json = dir.join(LEGACY_CONFIG_FILE);
        let toml_path = dir.join(CONFIG_FILE);
        std::fs::write(
            &json,
            r#"{"version":1,"activeProfile":"custom","registryUrl":"https://avenue.example/","display":{"windowMode":"fullscreen","width":1920,"height":1080,"mute":true},"extraArgs":"-CPUCount:1"}"#,
        )
        .unwrap();
        let cfg = LauncherConfig::load_from(&toml_path);
        assert_eq!(cfg.active_profile, "custom");
        assert_eq!(cfg.display.window_mode, WindowMode::Fullscreen);
        // An existing size stays a custom size; Auto is only for new configs.
        assert_eq!(cfg.display.resolution, Some(Resolution::Custom));
        assert_eq!((cfg.display.width, cfg.display.height), (Some(1920), Some(1080)));
        assert!(cfg.display.mute);
        assert!(!json.exists());
        assert!(dir.join("avenue-launcher.json.bak").exists());
        assert_eq!(LauncherConfig::load_from(&toml_path), cfg);
        // A second JSON file next to an old backup: the backup is not overwritten.
        std::fs::remove_file(&toml_path).unwrap();
        std::fs::write(&json, r#"{"version":1}"#).unwrap();
        let again = LauncherConfig::load_from(&toml_path);
        assert_eq!(again.display.resolution, Some(Resolution::Auto), "no size of its own: the display's size");
        assert!(dir.join("avenue-launcher.json.bak.1").exists());
    }

    /// A file without a resolution and without a size of its own opens at the display's size (Auto), not at the
    /// size the game saved (the old 1024x768 of the older Mac builds). A file with a size keeps it as Custom, and
    /// Saved stays when it is the player's choice.
    #[test]
    fn a_config_without_resolution_or_size_opens_at_the_display_size() {
        assert_eq!(LauncherConfig::default().display.resolution, Some(Resolution::Auto));
        let cfg = LauncherConfig::from_toml("version = 1\n[display]\nwindowMode = \"windowed\"\n").unwrap();
        assert_eq!(cfg.display.resolution, Some(Resolution::Auto));
        assert_eq!(cfg.version, CONFIG_VERSION);
        let sized = LauncherConfig::from_toml("version = 1\n[display]\nwidth = 1600\nheight = 900\n").unwrap();
        assert_eq!(sized.display.resolution, Some(Resolution::Custom));
        let chosen = LauncherConfig::from_toml("version = 3\n[display]\nresolution = \"saved\"\n").unwrap();
        assert_eq!(chosen.display.resolution, Some(Resolution::Saved), "an explicit choice is kept");
        let unset = Display { resolution: None, ..Display::default() };
        assert_eq!(unset.resolution_mode(), Resolution::Auto);
    }

    /// Behaviour: a new config plays full screen at the display's size; a saved config keeps its window mode.
    /// Why: a fresh install opened the game in a window, at a size the player never chose.
    #[test]
    fn a_new_config_plays_full_screen_at_the_display_size_and_a_saved_one_keeps_its_mode() {
        let d = LauncherConfig::default().display;
        assert_eq!((d.window_mode, d.resolution), (WindowMode::Fullscreen, Some(Resolution::Auto)));
        assert_eq!((d.width, d.height), (None, None));
        let windowed = LauncherConfig::from_toml("version = 3\n[display]\nwindowMode = \"windowed\"\n").unwrap();
        assert_eq!(windowed.display.window_mode, WindowMode::Windowed);
        let saved = LauncherConfig::from_toml(&windowed.to_toml().unwrap()).unwrap();
        assert_eq!(saved.display.window_mode, WindowMode::Windowed, "a saved config keeps what it had");
    }

    #[test]
    fn an_old_registry_url_is_ignored_and_dropped() {
        let cfg =
            LauncherConfig::from_toml("version = 2\nregistryUrl = \"https://evil.example\"\nextraArgs = \"-x\"\n")
                .unwrap();
        assert_eq!(cfg.extra_args, "-x");
        assert!(!cfg.to_toml().unwrap().contains("registryUrl"));
        assert!(!cfg.to_toml().unwrap().contains("evil.example"));
        // The old single consent table is ignored too (consent is asked again, per kind).
        let cfg = LauncherConfig::from_toml(
            "version = 2\n[errorReports]\nconsent = \"granted\"\nansweredAt = \"2026-01-01T00:00:00Z\"\nnoticeVersion = 1\n\
             installId = \"0123456789abcdef0123456789abcdef\"\n",
        )
        .unwrap();
        assert_eq!((cfg.crash_reports, cfg.launcher_reports), (None, None));
    }

    #[test]
    fn vanilla_always_exists_with_its_mods_off_and_other_profiles_have_mods() {
        let text = "version = 2\nactiveProfile = \"mine\"\n\
            [[profiles]]\nid = \"mine\"\nname = \"Mine\"\nmodsEnabled = false\n\
            [[profiles]]\nid = \"Mine\"\nname = \"\"\nmodsEnabled = true\n";
        let cfg = LauncherConfig::from_toml(text).unwrap();
        let ids: Vec<_> = cfg.profiles.iter().map(|p| (p.id.as_str(), p.mods_enabled)).collect();
        assert_eq!(ids, [("vanilla", false), ("mine", true), ("mine-2", true)]);
        assert_eq!(cfg.profiles[2].name, "mine-2");
        assert_eq!(cfg.active_profile, "mine");
        // A hand edit that turns Vanilla's mods on is undone.
        let mut cfg = LauncherConfig::default();
        cfg.profiles[0].mods_enabled = true;
        cfg.normalize();
        assert!(!cfg.profile(VANILLA_PROFILE).unwrap().mods_enabled);
        let paths = Paths { mods_dir: "/m".into(), engine_settings_dir: "/s".into(), profiles_dir: "/p".into() };
        assert_eq!(paths.settings_dir(cfg.profile(VANILLA_PROFILE).unwrap()), PathBuf::from("/p/vanilla/NoMods"));
        assert_eq!(paths.settings_dir(cfg.profile(DEFAULT_PROFILE).unwrap()), PathBuf::from("/s"));
        assert_eq!(paths.settings_dir(cfg.profile("custom").unwrap()), PathBuf::from("/p/custom/ModSettings"));
    }

    #[test]
    fn general_settings_round_trip_and_system_language_is_kept() {
        let mut cfg = LauncherConfig {
            language: Some(SYSTEM_LANGUAGE.into()),
            while_playing: WhilePlaying::Hide,
            updates: Updates {
                keep_two_engines: false,
                auto_update_mods: true,
                auto_update_mods_verified_only: false,
                pinned_mods: ["skyline_props".to_owned()].into(),
                skipped_engine_version: Some("0.2.0".into()),
                skipped_mod_versions: [("nam".to_owned(), "1.1.0".to_owned())].into(),
                ..Updates::default()
            },
            ..LauncherConfig::default()
        };
        cfg.normalize();
        let back = LauncherConfig::from_toml(&cfg.to_toml().unwrap()).unwrap();
        assert_eq!(back, cfg);
        assert_eq!(back.language.as_deref(), Some("system"));
        assert_eq!(LauncherConfig::from_toml("version = 3\n").unwrap().while_playing, WhilePlaying::Keep);
    }

    #[test]
    fn engine_updates_start_on_the_other_switches_off_and_a_saved_file_keeps_them() {
        let d = Updates::default();
        assert!(d.auto_update_engine, "the engine updates on its own unless the player turns it off");
        assert!(!d.auto_update_mods && !d.auto_update_launcher);
        let off = LauncherConfig::from_toml("version = 3\n[updates]\nautoUpdateEngine = false\n").unwrap();
        assert!(!off.updates.auto_update_engine, "a saved choice is kept");
        assert!(d.auto_update_mods_verified_only && d.keep_two_engines && d.pinned_mods.is_empty());
        // A file written before the update switches: the section loads with every switch off.
        let cfg = LauncherConfig::from_toml("version = 3\n[updates]\nkeepTwoEngines = false\n").unwrap();
        assert_eq!(cfg.updates, Updates { keep_two_engines: false, ..Updates::default() });
        // No section at all: the defaults.
        assert_eq!(LauncherConfig::from_toml("version = 3\n").unwrap().updates, Updates::default());
    }

    #[test]
    fn the_old_single_update_switch_becomes_the_engine_and_launcher_switches() {
        let cfg = LauncherConfig::from_toml("version = 3\n[updates]\nautoInstall = true\n").unwrap();
        assert!(cfg.updates.auto_update_engine && cfg.updates.auto_update_launcher);
        assert!(!cfg.updates.auto_update_mods, "mods were never part of the old switch");
        assert_eq!(cfg.updates.auto_install, None);
        assert!(!cfg.to_toml().unwrap().contains("autoInstall"));
        let off = LauncherConfig::from_toml("version = 3\n[updates]\nautoInstall = false\n").unwrap();
        assert!(!off.updates.auto_update_engine && !off.updates.auto_update_launcher);
    }

    #[test]
    fn bad_pins_and_skipped_versions_are_dropped() {
        let text = "version = 3\n[updates]\npinnedMods = [\"ok_mod\", \"../evil\", \"\"]\n\
            skippedEngineVersion = \"not-a-version\"\nskippedLauncherVersion = \"0.3.0\"\n\
            [updates.skippedModVersions]\nok_mod = \"1.2.0\"\nbad_mod = \"latest\"\n";
        let cfg = LauncherConfig::from_toml(text).unwrap();
        assert_eq!(cfg.updates.pinned_mods.iter().collect::<Vec<_>>(), ["ok_mod"]);
        assert_eq!(cfg.updates.skipped_engine_version, None);
        assert_eq!(cfg.updates.skipped_launcher_version.as_deref(), Some("0.3.0"));
        assert_eq!(cfg.updates.skipped_mod_versions.len(), 1);
        assert_eq!(LauncherConfig::from_toml(&cfg.to_toml().unwrap()).unwrap(), cfg);
    }

    #[test]
    fn a_settings_save_keeps_the_consent_held() {
        use crate::error_reports::{ConsentKind, grant};
        let mut held = LauncherConfig::default();
        held.crash_reports = Some(grant(ConsentKind::Crash, crate::error_reports::NOTICE_VERSION, None).unwrap());
        // The window sends no consent, or a forged one: the held records win either way.
        let mut sent = LauncherConfig::default();
        sent.launcher_reports = Some(grant(ConsentKind::Launcher, crate::error_reports::NOTICE_VERSION, None).unwrap());
        sent.keep_consent_of(&held);
        assert_eq!(sent.crash_reports, held.crash_reports);
        assert_eq!(sent.launcher_reports, None);
    }

    #[test]
    fn a_settings_save_keeps_the_update_preferences_held() {
        let mut held = LauncherConfig::default();
        held.updates.pinned_mods.insert("roads".into());
        held.updates.skipped_engine_version = Some("0.2.0".into());
        held.updates.auto_update_mods = true;
        // A window that loaded the config before a pin, a skip or a rollback sends its older copy.
        let mut sent = LauncherConfig::default();
        sent.language = Some("de".into());
        sent.keep_update_preferences_of(&held);
        assert_eq!(sent.updates, held.updates);
        assert_eq!(sent.language.as_deref(), Some("de"));
    }

    #[test]
    fn steam_library_folders_of_every_drive_are_read() {
        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t\t\"label\"\t\t\"\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t\t\"apps\"\n\t\t{\n\t\t\t\"3\"\t\"1\"\n\t\t}\n\t}\n}\n";
        let libs = parse_steam_libraries(vdf);
        assert_eq!(libs, [PathBuf::from(r"C:\Program Files (x86)\Steam"), PathBuf::from(r"D:\SteamLibrary")]);
        assert!(parse_steam_libraries("not vdf").is_empty());
    }

    #[test]
    fn a_new_config_starts_every_profile_on_the_classic_ui_and_vanilla_cannot_leave_it() {
        let mut cfg = LauncherConfig::default();
        let themes: Vec<_> = cfg.profiles.iter().map(|p| (p.id.as_str(), p.ui_theme.as_str())).collect();
        assert_eq!(themes, [("vanilla", "classic"), ("enhanced", "classic"), ("custom", "classic")]);
        assert_eq!(DEFAULT_UI_THEME, "default", "the engine's own default HUD theme");
        assert!(cfg.profiles.iter().all(|p| p.ui_theme_dir.is_none()));
        // A saved config keeps the theme it chose.
        let saved = LauncherConfig::from_toml(
            "version = 3\n[[profiles]]\nid = \"enhanced\"\nname = \"Enhanced\"\nuiTheme = \"default\"\n",
        )
        .unwrap();
        assert_eq!(saved.profile(DEFAULT_PROFILE).unwrap().ui_theme, "default");
        cfg.profiles[0].ui_theme = "default".into();
        cfg.profiles[1].ui_theme = "default".into();
        cfg.profiles[2].ui_theme = String::new();
        cfg.normalize();
        assert_eq!(cfg.profile(VANILLA_PROFILE).unwrap().ui_theme, "classic");
        assert_eq!(cfg.profile(DEFAULT_PROFILE).unwrap().ui_theme, "default");
        assert_eq!(cfg.profile("custom").unwrap().ui_theme, "classic");
        // A profile saved by an older launcher with the theme's older name picks the default theme.
        cfg.profiles[2].ui_theme = "console".into();
        cfg.normalize();
        assert_eq!(cfg.profile("custom").unwrap().ui_theme, "default");
        // The player's own choice for Enhanced survives a save and a load.
        cfg.profiles[1].ui_theme = "classic".into();
        let back = LauncherConfig::from_toml(&cfg.to_toml().unwrap()).unwrap();
        assert_eq!(back.profile(DEFAULT_PROFILE).unwrap().ui_theme, "classic");
        // An older file without the field reads as classic, except Enhanced, which gets the default HUD theme.
        let old = LauncherConfig::from_toml(
            "version = 3\n[[profiles]]\nid = \"mine\"\nname = \"Mine\"\n[[profiles]]\nid = \"enhanced\"\nname = \"Enhanced\"\n",
        )
        .unwrap();
        assert_eq!(old.profile("mine").unwrap().ui_theme, "classic");
        assert_eq!(old.profile(DEFAULT_PROFILE).unwrap().ui_theme, "default");
        let mut blank = LauncherConfig::default();
        blank.profiles[1].ui_theme = String::new();
        blank.normalize();
        assert_eq!(blank.profile(DEFAULT_PROFILE).unwrap().ui_theme, "default");
    }

    /// The FPS badge starts off; an older file without the switch loads with it off, and every mode round-trips
    /// under the name the engine's `AVENUE_FPS_HUD` takes.
    #[test]
    fn the_fps_hud_starts_off_and_round_trips() {
        assert_eq!(Display::default().fps_hud, FpsHudMode::Off);
        assert_eq!(
            LauncherConfig::from_toml("version = 3\n[display]\nmute = true\n").unwrap().display.fps_hud,
            FpsHudMode::Off
        );
        for (mode, name) in [
            (FpsHudMode::Off, "off"),
            (FpsHudMode::Fps, "fps"),
            (FpsHudMode::FpsTime, "fps_time"),
            (FpsHudMode::Advanced, "advanced"),
        ] {
            assert_eq!(mode.env_value(), name);
            let mut cfg = LauncherConfig::default();
            cfg.display.fps_hud = mode;
            let text = cfg.to_toml().unwrap();
            assert!(text.contains(&format!("fpsHud = \"{name}\"")), "{text}");
            assert_eq!(LauncherConfig::from_toml(&text).unwrap().display.fps_hud, mode);
        }
    }

    #[test]
    fn only_enhanced_starts_with_the_curated_mods_and_vanilla_has_none() {
        let cfg = LauncherConfig::default();
        let enhanced = cfg.profile(DEFAULT_PROFILE).unwrap();
        assert_eq!(enhanced.mod_preset(), ["autosave", "community_fixes", "visual_clarity"]);
        let vanilla = cfg.profile(VANILLA_PROFILE).unwrap();
        assert!(vanilla.mod_preset().is_empty() && !vanilla.mods_enabled);
        assert_eq!(vanilla.ui_theme, "classic");
        assert!(cfg.profile("custom").unwrap().mod_preset().is_empty(), "a profile of the player's starts empty");
        // A hand edit that names Vanilla "enhanced" is still Vanilla: mods off, so no preset.
        let renamed = Profile { id: DEFAULT_PROFILE.into(), mods_enabled: false, ..Profile::default() };
        assert!(renamed.mod_preset().is_empty());
    }

    /// Behaviour: the launcher keeps its settings, profiles, mods, engines and sandbox Documents in one folder named
    /// after its bundle identifier (`tauri.conf.json` `identifier`, `dev.avenue4.launcher`).
    /// Why: the download page tells players to delete that folder to uninstall; a folder of another name would keep
    /// their mods, engines and cities after they followed it.
    #[test]
    fn the_data_folder_is_the_bundle_identifier() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["identifier"], APP_FOLDER);
        assert_eq!(APP_FOLDER, "dev.avenue4.launcher");
        let config = dirs::config_dir().unwrap().join("dev.avenue4.launcher");
        let data = dirs::data_dir().unwrap().join("dev.avenue4.launcher");
        assert_eq!(LauncherConfig::path().unwrap(), config.join(CONFIG_FILE));
        assert_eq!(crate::updates::engine_root().unwrap(), data.join(crate::updates::ENGINE_FOLDER));
        let paths = Paths::resolve(&LauncherConfig::default()).unwrap();
        assert_eq!(paths.profiles_dir, config.join("LauncherProfiles"));
        if env_path(MODS_ENV).is_none() {
            assert_eq!(paths.mods_dir, data.join("Mods"));
        }
        if env_path(SETTINGS_ENV).is_none() {
            assert_eq!(paths.engine_settings_dir, config.join("ModSettings"));
        }
        if env_path(DOCUMENTS_ENV).is_none() {
            assert_eq!(regions_dir(false).unwrap(), data.join("Documents").join("SimCity 4").join("Regions"));
        }
    }

    #[test]
    fn plugins_sit_next_to_the_regions() {
        let regions = regions_dir(true).unwrap();
        assert_eq!(plugins_dir(true).unwrap(), regions.parent().unwrap().join("Plugins"));
    }

    /// Behaviour: a settings file that does not parse (a hand edit with a syntax error, a write cut short) is moved
    /// to `avenue-launcher.toml.bak` byte for byte and the launcher starts on the defaults; the next save writes a
    /// fresh file and leaves that copy alone, and a second broken file goes to `.bak.1` instead of over the first.
    /// Why: the player's profiles, paths and switches must never be lost because one line of the file broke.
    #[test]
    fn a_broken_toml_file_is_moved_aside() {
        let dir = tmp();
        let path = dir.join(CONFIG_FILE);
        let first = "gameDataDir = \"C:\\\\Program Files (x86)\\\\SimCity 4 Deluxe\"\ndisplay = [";
        std::fs::write(&path, first).unwrap();
        assert_eq!(LauncherConfig::load_from(&path), LauncherConfig::default());
        let bak = dir.join("avenue-launcher.toml.bak");
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), first, "kept aside byte for byte");
        LauncherConfig::default().save_to(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), first, "the next save never touches the copy");
        assert_eq!(LauncherConfig::load_from(&path), LauncherConfig::default(), "the fresh file loads");

        std::fs::write(&path, "[[profiles]\n").unwrap();
        assert_eq!(LauncherConfig::load_from(&path), LauncherConfig::default());
        assert_eq!(std::fs::read_to_string(dir.join("avenue-launcher.toml.bak.1")).unwrap(), "[[profiles]\n");
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), first, "an older copy is never overwritten");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Behaviour: a settings file that is not text at all (a write cut inside a multi-byte character such as the
    /// `é` of `José`, disk garbage) is moved aside byte for byte like one that does not parse, and the next save
    /// writes a fresh file next to that copy.
    /// Why: a file that was not UTF-8 counted as missing, so the launcher started on the defaults and its next save
    /// replaced the player's profiles and paths for good.
    #[test]
    fn a_config_that_is_not_text_is_kept_aside_and_never_overwritten() {
        let mut cfg = LauncherConfig::default();
        cfg.game_data_dir = Some("/Users/José/My Cities".into());
        let text = cfg.to_toml().unwrap();
        let cut = text.as_bytes()[..text.find('é').unwrap() + 1].to_vec();
        assert!(std::str::from_utf8(&cut).is_err(), "the cut splits the character");
        for (name, bytes) in [("cut inside a character", cut), ("garbage", b"\xff\xfe\x00\x9f binary".to_vec())] {
            let dir = tmp();
            let path = dir.join(CONFIG_FILE);
            std::fs::write(&path, &bytes).unwrap();
            assert_eq!(LauncherConfig::load_from(&path), LauncherConfig::default(), "{name}");
            let bak = dir.join("avenue-launcher.toml.bak");
            assert_eq!(std::fs::read(&bak).ok().as_deref(), Some(bytes.as_slice()), "{name}: kept aside");
            LauncherConfig::default().save_to(&path).unwrap();
            assert_eq!(std::fs::read(&bak).unwrap(), bytes, "{name}: the next save never touches the copy");
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// Behaviour: when a broken settings file cannot be renamed (another program holds it past every retry), a copy
    /// of the bytes read is written to the `.bak` name instead.
    /// Why: without either, the next save would replace the only copy of the player's settings.
    #[test]
    fn a_broken_file_that_cannot_be_renamed_is_copied_aside() {
        let dir = tmp();
        let path = dir.join(CONFIG_FILE);
        std::fs::write(&path, "display = [").unwrap();
        let refuse = |_: &Path, _: &Path| Err(std::io::Error::other("held"));
        set_aside(&path, Some(b"display = ["), "toml.bak", refuse);
        assert_eq!(std::fs::read_to_string(dir.join("avenue-launcher.toml.bak")).unwrap(), "display = [");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "display = [", "the original stays where it was");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Behaviour: the Windows 32-bit parity switch of a profile starts off, is left out of older files (which load
    /// with it off), and round-trips as `win32Parity` once turned on, for Vanilla too.
    /// Why: profiles written before the switch existed must load unchanged, and the switch is a per-profile choice.
    #[test]
    fn the_win32_parity_switch_starts_off_and_round_trips() {
        let cfg = LauncherConfig::default();
        assert!(cfg.profiles.iter().all(|p| !p.win32_parity));
        let old =
            "version = 3\nactiveProfile = \"vanilla\"\n\n[[profiles]]\nid = \"vanilla\"\nname = \"Vanilla 1:1\"\n";
        assert!(!LauncherConfig::from_toml(old).unwrap().profiles[0].win32_parity, "an older file loads with it off");
        let mut on = LauncherConfig::default();
        on.profiles[0].win32_parity = true;
        let text = on.to_toml().unwrap();
        assert_eq!(text.matches("win32Parity = true").count(), 1, "{text}");
        let back = LauncherConfig::from_toml(&text).unwrap();
        assert_eq!(
            back.profiles.iter().map(|p| (p.id.as_str(), p.win32_parity)).collect::<Vec<_>>(),
            [("vanilla", true), ("enhanced", false), ("custom", false)]
        );
        assert_eq!(back, on);
    }

    /// Behaviour: a profile's mods profile starts as compatibility for every profile, an older file without it
    /// loads as compatibility, and `wasm-only` round-trips as `modsProfile = "wasm-only"` for that profile only.
    /// Why: the WASM-only profile is a per-profile choice, and every existing launcher file must keep building and
    /// loading native mods exactly as before.
    #[test]
    fn the_mods_profile_starts_as_compatibility_and_round_trips() {
        let cfg = LauncherConfig::default();
        assert!(cfg.profiles.iter().all(|p| p.mods_profile == ModsProfile::Compatibility));
        let old = "version = 3\nactiveProfile = \"custom\"\n\n[[profiles]]\nid = \"custom\"\nname = \"Custom\"\n";
        let loaded = LauncherConfig::from_toml(old).unwrap();
        assert_eq!(loaded.profile("custom").unwrap().mods_profile, ModsProfile::Compatibility);
        let mut on = LauncherConfig::default();
        on.profiles[2].mods_profile = ModsProfile::WasmOnly;
        let text = on.to_toml().unwrap();
        assert_eq!(text.matches("modsProfile = \"wasm-only\"").count(), 1, "{text}");
        let back = LauncherConfig::from_toml(&text).unwrap();
        assert_eq!(
            back.profiles.iter().map(|p| (p.id.as_str(), p.mods_profile)).collect::<Vec<_>>(),
            [
                ("vanilla", ModsProfile::Compatibility),
                ("enhanced", ModsProfile::Compatibility),
                ("custom", ModsProfile::WasmOnly)
            ]
        );
        assert_eq!(back, on);
    }

    /// Behaviour: a profile id becomes a folder name one character at a time: ASCII letters (lower-cased), digits,
    /// `-` and `_` stay, and every other character (an emoji, the Kelvin sign, a dotted capital I) is one `-`.
    /// Why: the id names the profile's settings folder, and the browser preview (`src/profiles.ts`
    /// `normalizeProfiles`) must show the same folder; it lower-cased with Unicode rules first and counted UTF-16
    /// halves, so an emoji became `--` and the Kelvin sign `k` there.
    #[test]
    fn profile_ids_become_folder_names_one_character_at_a_time() {
        let mut cfg = LauncherConfig::default();
        for (p, id) in cfg.profiles.iter_mut().zip(["vanilla", "\u{1F600}", "\u{212A}"]) {
            p.id = id.into();
        }
        cfg.profiles.push(Profile { id: "\u{130}x Night_1".into(), ..cfg.profiles[2].clone() });
        cfg.normalize();
        assert_eq!(
            cfg.profiles.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["vanilla", "-", "--2", "-x-night_1"]
        );
    }
}
