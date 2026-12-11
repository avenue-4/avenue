//! The mods the options window's Mods tab lists, and how a mod folder's theme is found.
//!
//! [`ModCatalog`] is what the preview's state asks when the player changes a mod setting. The light preview uses
//! [`SampleMods`], a fixed set of mods with every kind of setting; the game binary's `avenue ui preview` plugs in a
//! catalog read from real mod folders.

use std::path::{Path, PathBuf};

use avenue_ui::state::{ModSettingControl, ModSettingsEntry, SettingChoice, Value};

use crate::api::Locale;
use crate::state::options::coerce;
use crate::state::strings;

/// The loaded mods and their settings, as the Mods tab shows and changes them. Values live in memory only: the
/// preview never writes a player's settings.
pub trait ModCatalog {
    /// The Mods tab's entries, names and labels in `locale` (falling back to English).
    fn entries(&self, locale: Locale) -> Vec<ModSettingsEntry>;

    /// Sets one setting from what the HUD sent (a check box's boolean, a stepper's number, typed text, a choice's
    /// index or label). The value is checked and coerced the way the game does it; returns the value stored, or why
    /// it was refused (a refused value changes nothing).
    fn set(&mut self, mod_id: &str, key: &str, value: &Value) -> Result<Value, String>;

    /// Every setting of the mod back to the default its manifest declares (the Recommended button).
    fn reset(&mut self, mod_id: &str) -> Result<(), String>;

    /// Every on/off setting of the mod that is on and not pinned turned off (the Disable all button). Returns how
    /// many were switched off.
    fn disable(&mut self, mod_id: &str) -> Result<usize, String>;

    /// Reads the mods again after their files changed; returns the problems found. The stored values are kept where
    /// the setting still exists.
    fn reload(&mut self) -> Vec<String> {
        Vec::new()
    }

    /// The running mods whose manifest declares that saves made with them no longer open in the original game
    /// (`breaks_original_saves`): the compatibility question names them. None by default.
    fn breaking_original_saves(&self) -> Vec<String> {
        Vec::new()
    }
}

/// One sample setting: the control the tab shows and the default Recommended puts back.
#[derive(Clone, Debug, PartialEq)]
struct Setting {
    control: ModSettingControl,
    default: Value,
}

/// One sample mod.
#[derive(Clone, Debug, PartialEq)]
struct SampleMod {
    entry: ModSettingsEntry,
    settings: Vec<Setting>,
    /// The manifest declares that saves made with the mod no longer open in the original game.
    breaks_original_saves: bool,
}

/// A fixed set of mods with every kind of setting: one with a bool, an int, a float, a choice and a text, one the
/// player trusts with a pinned setting, one with nothing to set, two more of Avenue's own, and Avenue's default HUD
/// (layout, frame-rate badge, region backups).
#[derive(Clone, Debug, PartialEq)]
pub struct SampleMods {
    mods: Vec<SampleMod>,
}

impl Default for SampleMods {
    fn default() -> SampleMods {
        SampleMods::new()
    }
}

/// A mod's mark: the initials of the first two words of its name, upper-cased (`TT` for Traffic Tint), or the first
/// letter of a one-word name; `?` for a name without letters or digits. Game ref: `mod_settings.rs` `monogram`.
#[must_use]
pub fn monogram(name: &str) -> String {
    let initials: String = name
        .split(|c: char| !c.is_alphanumeric())
        .filter_map(|word| word.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    // A hyphenated single word (Auto-Save) is one word to the player: one letter.
    let words = name.split_whitespace().filter(|word| word.chars().any(char::is_alphanumeric)).count();
    match (words, initials.chars().next()) {
        (_, None) => "?".to_owned(),
        (1, Some(first)) => first.to_uppercase().collect(),
        _ => initials,
    }
}

/// A setting of `kind` at `value`.
fn setting(key: &str, kind: &str, value: Value) -> Setting {
    Setting {
        control: ModSettingControl {
            key: key.to_owned(),
            label: key.to_owned(),
            kind: kind.to_owned(),
            value: value.clone(),
            ..ModSettingControl::default()
        },
        default: value,
    }
}

/// A number setting with its range and step.
fn number(key: &str, kind: &str, value: Value, (min, max, step): (f64, f64, f64)) -> Setting {
    let mut made = setting(key, kind, value);
    (made.control.min, made.control.max, made.control.step) = (min, max, step);
    made
}

/// A choice setting: its value is the index of `options`.
fn choice(key: &str, options: &[&str], index: usize) -> Setting {
    let mut made = setting(key, "enum", Value::from(index));
    made.control.choices = options
        .iter()
        .enumerate()
        .map(|(i, label)| SettingChoice { value: Value::from(i), label: (*label).to_owned() })
        .collect();
    made
}

/// A sample mod's entry: version, author, kind and badge.
fn sample(id: &str, (version, author, kind, badge): (&str, &str, &str, &str), running: bool) -> ModSettingsEntry {
    ModSettingsEntry {
        id: id.to_owned(),
        version: version.to_owned(),
        author: author.to_owned(),
        kind: kind.to_owned(),
        badge: badge.to_owned(),
        running,
        ..ModSettingsEntry::default()
    }
}

impl SampleMods {
    /// The sample mods with their settings at their defaults.
    #[must_use]
    pub fn new() -> SampleMods {
        let official = |version| (version, "Avenue", "native", "official");
        let mut overlay = setting("overlay", "bool", Value::Bool(false));
        overlay.control.pinned = true;
        let mods = vec![
            SampleMod {
                entry: sample("sample_a", official("0.0.1"), true),
                settings: vec![
                    setting("enabled", "bool", Value::Bool(true)),
                    number("interval", "int", Value::from(10), (1.0, 120.0, 1.0)),
                    number("volume", "float", Value::from(0.5), (0.0, 1.0, 0.1)),
                    choice("backup", &["Off", "Daily", "Monthly"], 1),
                    setting("prefix", "string", Value::from("auto")),
                ],
                breaks_original_saves: false,
            },
            SampleMod {
                entry: sample("traffic_tint", ("1.2.0", "Ana Costa, Bo Lind", "wasm", "curated"), true),
                settings: vec![
                    overlay,
                    setting("labels", "bool", Value::Bool(true)),
                    number("opacity", "float", Value::from(0.75), (0.0, 1.0, 0.05)),
                ],
                breaks_original_saves: false,
            },
            SampleMod {
                entry: sample("sample_b", ("0.0.1", "", "content", "local"), false),
                settings: Vec::new(),
                breaks_original_saves: false,
            },
            SampleMod {
                entry: sample("sample_c", official("0.0.1"), true),
                settings: vec![setting("backup", "bool", Value::Bool(true))],
                breaks_original_saves: true,
            },
            SampleMod {
                entry: sample("sample_d", official("0.0.1"), true),
                settings: vec![setting("ferries", "bool", Value::Bool(true))],
                breaks_original_saves: true,
            },
            SampleMod {
                entry: sample("sample_hud", ("0.1.0", "Avenue", "content", "official"), true),
                settings: vec![
                    choice("hud_layout", &["horizontal", "vertical"], 0),
                    setting("show_fps", "bool", Value::Bool(false)),
                    choice("region_backup_on_compat_mod", &["ask", "always", "never"], 0),
                ],
                breaks_original_saves: false,
            },
        ];
        SampleMods { mods }
    }

    /// Marks the sample mod `id` as one whose manifest declares `breaks_original_saves` (or not).
    ///
    /// # Errors
    /// When there is no sample mod `id`.
    pub fn set_breaks_original_saves(&mut self, id: &str, breaks: bool) -> Result<(), String> {
        self.find(id)?.breaks_original_saves = breaks;
        Ok(())
    }

    /// The sample mod `id`.
    fn find(&mut self, id: &str) -> Result<&mut SampleMod, String> {
        self.mods.iter_mut().find(|m| m.entry.id == id).ok_or_else(|| format!("no mod {id}"))
    }
}

impl ModCatalog for SampleMods {
    fn entries(&self, locale: Locale) -> Vec<ModSettingsEntry> {
        let table = strings(locale);
        self.mods
            .iter()
            .map(|sample| {
                let id = sample.entry.id.as_str();
                let name = table.mod_name(id).unwrap_or_else(|| id.to_owned());
                let controls = sample
                    .settings
                    .iter()
                    .map(|s| ModSettingControl {
                        label: table.setting_label(id, &s.control.key).unwrap_or_else(|| s.control.key.clone()),
                        ..s.control.clone()
                    })
                    .collect();
                ModSettingsEntry {
                    monogram: monogram(&name),
                    summary: table.mod_summary(id).unwrap_or_default(),
                    name,
                    controls,
                    ..sample.entry.clone()
                }
            })
            .collect()
    }

    fn set(&mut self, mod_id: &str, key: &str, value: &Value) -> Result<Value, String> {
        let sample = self.find(mod_id)?;
        let setting = sample
            .settings
            .iter_mut()
            .find(|s| s.control.key == key)
            .ok_or_else(|| format!("{mod_id} has no setting {key}"))?;
        let stored = coerce(&setting.control, value).ok_or_else(|| format!("{value} does not fit {key}"))?;
        setting.control.value = stored.clone();
        Ok(stored)
    }

    fn reset(&mut self, mod_id: &str) -> Result<(), String> {
        for setting in &mut self.find(mod_id)?.settings {
            setting.control.value = setting.default.clone();
        }
        Ok(())
    }

    fn disable(&mut self, mod_id: &str) -> Result<usize, String> {
        let mut count = 0;
        for setting in &mut self.find(mod_id)?.settings {
            let control = &mut setting.control;
            if control.kind == "bool" && control.value == Value::Bool(true) && !control.pinned {
                control.value = Value::Bool(false);
                count += 1;
            }
        }
        Ok(count)
    }

    fn breaking_original_saves(&self) -> Vec<String> {
        self.mods
            .iter()
            .filter(|sample| sample.breaks_original_saves && sample.entry.running)
            .map(|sample| sample.entry.id.clone())
            .collect()
    }
}

/// Where a mod folder's theme comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModTheme {
    /// A folder inside the mod.
    Dir(PathBuf),
    /// A theme built into the game, named by `[ui] theme` with no files of its own.
    Builtin(String),
}

/// The files that make a folder a theme.
const THEME_FILES: [&str; 5] = ["theme.toml", "tokens.css", "tokens.scss", "theme.css", "theme.scss"];

/// The `[ui] theme` of a `mod.toml`.
#[derive(serde::Deserialize)]
struct Manifest {
    ui: Option<ManifestUi>,
}

#[derive(serde::Deserialize)]
struct ManifestUi {
    theme: Option<String>,
}

/// Finds the theme of the mod in `dir` the way the game does: the first of `ui/<name>`, `theme/<name>`, `theme` and
/// `ui` holding a theme file or `templates/` (`<name>` from `[ui] theme`, only a plain folder name); else the
/// built-in theme `[ui] theme` names. Game ref: `av-mods` `Mods::active_ui_theme_dir`.
///
/// # Errors
/// When the folder has no readable `mod.toml`, or names no theme it ships or the game has.
pub fn resolve_mod_theme(dir: &Path) -> Result<ModTheme, String> {
    let manifest_path = dir.join("mod.toml");
    let text = std::fs::read_to_string(&manifest_path).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let manifest: Manifest = toml::from_str(&text).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let theme = manifest.ui.and_then(|ui| ui.theme).map(|t| t.trim().to_owned()).unwrap_or_default();
    let plain = !theme.is_empty() && !theme.contains(['/', '\\', ':']) && theme != "." && theme != "..";
    let named = ["ui", "theme"].into_iter().filter(|_| plain).map(|top| format!("{top}/{theme}"));
    let found = named
        .chain(["theme".to_owned(), "ui".to_owned()])
        .map(|relative| dir.join(relative))
        .find(|folder| folder.join("templates").is_dir() || THEME_FILES.iter().any(|file| folder.join(file).is_file()));
    match found {
        Some(folder) => Ok(ModTheme::Dir(folder)),
        None if theme.is_empty() => Err(format!("{}: the mod names no theme ([ui] theme)", dir.display())),
        None if avenue_ui::ThemeSet::is_builtin(&theme) => Ok(ModTheme::Builtin(theme)),
        None => Err(format!("{}: no theme {theme:?} in the mod or built into the game", dir.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mark of a mod, as the game makes it.
    #[test]
    fn monogram_like_the_game() {
        assert_eq!(monogram("Traffic Tint"), "TT");
        assert_eq!(monogram("Auto-Save"), "A");
        assert_eq!(monogram("Autosave"), "A");
        assert_eq!(monogram("Avenue Default HUD"), "AD");
        assert_eq!(monogram("--"), "?");
    }

    /// Every kind of setting is there, names and labels come from the language (English where it has none), and the
    /// default HUD's mod carries the layout and the badge.
    #[test]
    fn sample_mods_have_every_kind_and_localized_labels() {
        let mods = SampleMods::new();
        let entries = mods.entries(Locale::En);
        let kinds: Vec<&str> = entries.iter().flat_map(|e| &e.controls).map(|c| c.kind.as_str()).collect();
        for kind in ["bool", "int", "float", "enum", "string"] {
            assert!(kinds.contains(&kind), "{kind}");
        }
        assert_eq!(entries[0].id, "sample_a", "first, so the typing scene finds it");
        assert_eq!(entries[1].monogram, "TT");
        assert_eq!(entries[1].controls[1].label, "Street labels");
        assert!(entries.iter().any(|e| e.controls.iter().any(|c| c.pinned)));
        assert!(entries.iter().any(|e| e.controls.is_empty() && !e.running));
        let console = entries.iter().find(|e| e.id == "sample_hud").unwrap();
        assert_eq!(console.controls[0].key, "hud_layout");
        assert_eq!(console.controls[2].label, "Region backup");
        let german = mods.entries(Locale::De);
        assert_eq!(german[0].controls[0].label, "Zeitgesteuert speichern");
        assert_eq!(german[1].controls[1].label, "Street labels", "falls back to English");
    }

    /// A refused value changes nothing; an unknown mod or key is refused.
    #[test]
    fn refused_values_change_nothing() {
        let mut mods = SampleMods::new();
        assert!(mods.set("sample_a", "enabled", &Value::from(3)).is_err());
        assert!(mods.set("nope", "enabled", &Value::Bool(true)).is_err());
        assert!(mods.set("sample_a", "nope", &Value::Bool(true)).is_err());
        assert_eq!(mods.entries(Locale::En)[0].controls[0].value, Value::Bool(true));
        assert_eq!(mods.set("sample_a", "prefix", &Value::from("city")), Ok(Value::from("city")));
    }

    /// A mod folder's theme: its own folder in the game's order, else a built-in theme it names, else an error.
    #[test]
    fn mod_theme_is_found_like_the_game() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("mod.toml"), "id = \"m\"\n[ui]\ntheme = \"night\"\n").unwrap();
        assert!(resolve_mod_theme(root).is_err(), "no files and no built-in theme night");
        std::fs::create_dir_all(root.join("ui")).unwrap();
        std::fs::write(root.join("ui/theme.css"), "").unwrap();
        assert_eq!(resolve_mod_theme(root), Ok(ModTheme::Dir(root.join("ui"))));
        std::fs::create_dir_all(root.join("theme/templates")).unwrap();
        assert_eq!(resolve_mod_theme(root), Ok(ModTheme::Dir(root.join("theme"))), "theme before ui");
        std::fs::create_dir_all(root.join("ui/night")).unwrap();
        std::fs::write(root.join("ui/night/tokens.css"), "").unwrap();
        assert_eq!(resolve_mod_theme(root), Ok(ModTheme::Dir(root.join("ui/night"))), "the named folder first");
        let builtin = tempfile::tempdir().unwrap();
        std::fs::write(builtin.path().join("mod.toml"), "id = \"b\"\n[ui]\ntheme = \"default\"\n").unwrap();
        assert_eq!(resolve_mod_theme(builtin.path()), Ok(ModTheme::Builtin("default".into())));
        let bare = tempfile::tempdir().unwrap();
        assert!(resolve_mod_theme(bare.path()).is_err(), "no mod.toml");
    }
}
