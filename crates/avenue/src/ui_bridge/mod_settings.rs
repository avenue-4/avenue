//! The options window's Mods tab (`modSettings`, `mod.setSetting`, `mod.resetSettings`, `mod.disableSettings`).
//! Avenue-only.
//!
//! Every loaded mod with its version, authors, kind, mark, where it comes from (`official`: linked into Avenue;
//! `curated`: a package the player trusts; `local`: one not trusted yet) and the settings its manifest declares,
//! each with its current value (a pin by another mod over it). A change goes through the mod host's own settings
//! edit: checked against the mod's schema, saved with the mod's settings and handed to the running mod at once. The
//! tab's Recommended button puts every setting of a mod back to its declared default; Disable all turns its yes/no
//! settings off.
//!
//! The packages the mods profile left out of the run (under `wasm-only`: native code, and what needs it) follow the
//! loaded mods, marked `refused`, with why they are off in place of their description and no settings.
//!
//! The list is read again every [`SLOW_FRAMES`] frames, and at once after a change; the refused packages only when the
//! mod host's problems change.

use std::cell::RefCell;

use av_mods::{Control, ModError, ModKind, ModRow, ModStatus, Mods, Order, Widget, WorldView};
use avenue_mod_api::{SettingType, SettingValue};
use avenue_ui::state::{ModSettingControl, ModSettingsEntry, SettingChoice, Value};
use avenue_ui::{UiCall, UiStateSnapshot};

/// Frames between two reads of the loaded mods' settings.
const SLOW_FRAMES: u32 = 30;

#[derive(Default)]
struct Cache {
    frames: u32,
    fresh: bool,
    entries: Vec<ModSettingsEntry>,
    /// The refused packages' rows, and the fingerprint of the problems they were read for ([`problems_key`]).
    refused: Option<(u64, Vec<ModSettingsEntry>)>,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// Fills `modSettings`.
pub(super) fn read(snap: &mut UiStateSnapshot) {
    CACHE.with_borrow_mut(|cache| {
        cache.frames = cache.frames.wrapping_add(1);
        if !cache.fresh || cache.frames % SLOW_FRAMES == 0 {
            let refused = &mut cache.refused;
            cache.entries = av_mods::site::with_mods(|mods| {
                let locale = game_locale();
                let key = problems_key(mods);
                if refused.as_ref().is_none_or(|(read_for, _)| *read_for != key) {
                    *refused = Some((key, refused_entries(mods, locale)));
                }
                let mut entries = loaded_entries(mods, locale);
                entries.extend(refused.iter().flat_map(|(_, rows)| rows.iter().cloned()));
                entries
            })
            .unwrap_or_default();
            cache.fresh = true;
        }
        snap.mod_settings.clone_from(&cache.entries);
    });
}

/// Runs this tab's calls in the game; false when the call is not one of them. Always wired: a refused change is
/// logged.
pub(super) fn run(call: &UiCall) -> bool {
    match call {
        UiCall::ModSetSetting { mod_id, key, value } => set(mod_id, key, value),
        UiCall::ModResetSettings(mod_id) => {
            let done = av_mods::site::with_session(|mods, world, out| mods.reset_settings(world, mod_id, out));
            if let Some(Err(error)) = done {
                crate::log_line!("avenue: html ui: the settings of {mod_id} were not reset: {error}");
            }
            CACHE.with_borrow_mut(|cache| cache.fresh = false);
            true
        }
        UiCall::ModDisableSettings(mod_id) => {
            let done = av_mods::site::with_session(|mods, world, out| disable_all_in(mods, world, mod_id, out));
            if let Some(Err(error)) = done {
                crate::log_line!("avenue: html ui: the settings of {mod_id} were not all turned off: {error}");
            }
            CACHE.with_borrow_mut(|cache| cache.fresh = false);
            true
        }
        _ => false,
    }
}

/// Sets one setting of a loaded mod, as its settings page would. Always wired: a refused value is logged.
fn set(mod_id: &str, key: &str, value: &Value) -> bool {
    let control = av_mods::site::with_mods(|mods| {
        mods.settings_page(mod_id).ok().and_then(|page| page.controls.into_iter().find(|c| c.key == key))
    })
    .flatten();
    let Some(setting) = control.as_ref().and_then(|control| setting_value(control, value)) else {
        crate::log_line!("avenue: html ui: mod.setSetting({mod_id}, {key}) refused: {value} does not fit the setting");
        return true;
    };
    let done = av_mods::site::with_session(|mods, world, out| mods.edit_setting(world, mod_id, key, setting, out));
    if let Some(Err(error)) = done {
        crate::log_line!("avenue: html ui: the setting {key} of {mod_id} was not saved: {error}");
    }
    CACHE.with_borrow_mut(|cache| cache.fresh = false);
    true
}

/// A fingerprint of the mod host's problems: the refused packages are read again only when it changes.
fn problems_key(mods: &Mods) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for problem in mods.problems() {
        problem.to_string().hash(&mut hasher);
    }
    hasher.finish()
}

/// The game's language as a locale tag (`en`, `pt`, `de`, ...); English before the language manager is up.
fn game_locale() -> &'static str {
    av_iface::prelude::ctx()
        .try_language_manager()
        .and_then(|manager| framework::language::Language::from_id(manager.borrow().get_current_language()))
        .map_or("en", framework::language::Language::iso639_code)
}

/// The tab's whole list in `locale`: the loaded mods, then the packages the mods profile refused.
#[cfg(test)]
fn entries_in(mods: &Mods, locale: &str) -> Vec<ModSettingsEntry> {
    let mut entries = loaded_entries(mods, locale);
    entries.extend(refused_entries(mods, locale));
    entries
}

/// The packages the mods profile left out of this run, in the order they were found, each with why in place of its
/// description: refused, inactive, no settings.
fn refused_entries(mods: &Mods, locale: &str) -> Vec<ModSettingsEntry> {
    mods.refused_packages()
        .into_iter()
        .map(|(manifest, why)| {
            let name = manifest.name_text.get(locale).to_owned();
            ModSettingsEntry {
                id: manifest.id.as_str().to_owned(),
                monogram: monogram(&name),
                name,
                summary: why,
                version: manifest.version.to_string(),
                author: manifest.authors.join(", "),
                kind: manifest.kind.to_string(),
                badge: "refused".to_owned(),
                running: false,
                controls: Vec::new(),
            }
        })
        .collect()
}

/// The loaded mods with their settings, in the Mods screen's order, with the mod's name, each setting's label and
/// each choice's option texts in `locale` when its mod gives a translation for them (English when not).
/// The controls are the mod's settings page, built from the settings its manifest (or its code) declares.
fn loaded_entries(mods: &Mods, locale: &str) -> Vec<ModSettingsEntry> {
    mods.rows()
        .into_iter()
        .filter(|row| matches!(row.status, ModStatus::Loaded(_)))
        .map(|row| {
            let id = row.id.as_str();
            let pins = mods.pins_of(id);
            let declared = mods.setting_defs(id).unwrap_or_default();
            let labelled = |control: &Control| {
                let mut state = control_state(control, pins.contains_key(&control.key));
                if let Some(def) = declared.iter().find(|def| def.key == control.key) {
                    def.label.get(locale).clone_into(&mut state.label);
                    if let SettingType::Choice { options, .. } = &def.kind {
                        // The page's options are the option values in order, as the declared ones are.
                        for (choice, option) in state.choices.iter_mut().zip(options) {
                            option.label.get(locale).clone_into(&mut choice.label);
                        }
                    }
                }
                state
            };
            let controls =
                mods.settings_page(id).map_or_else(|_| Vec::new(), |page| page.controls.iter().map(labelled).collect());
            ModSettingsEntry {
                id: id.to_owned(),
                name: row.name_text.get(locale).to_owned(),
                summary: row.summary.get(locale).to_owned(),
                version: row.version.clone(),
                author: row.authors.join(", "),
                kind: row.kind.to_string(),
                monogram: monogram(row.name_text.get(locale)),
                badge: badge(&row).to_owned(),
                running: mods.is_running(id),
                controls,
            }
        })
        .collect()
}

/// Where a mod comes from: linked into Avenue, trusted by the player, or neither yet.
fn badge(row: &ModRow) -> &'static str {
    if row.kind == ModKind::Native {
        "official"
    } else if row.trusted {
        "curated"
    } else {
        "local"
    }
}

/// A mod's mark: the initials of the first two words of its name, upper-cased (`TT` for Traffic Tint), or the
/// first letter of a one-word name; `?` for a name without letters or digits.
fn monogram(name: &str) -> String {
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

/// The keys of the yes/no settings of a page that are on and not pinned by another mod: what Disable all turns off.
fn switched_off(controls: &[Control], pinned: impl Fn(&str) -> bool) -> Vec<String> {
    controls
        .iter()
        .filter(|control| matches!(control.widget, Widget::Checkbox))
        .filter(|control| control.value == SettingValue::Bool(true) && !pinned(&control.key))
        .map(|control| control.key.clone())
        .collect()
}

/// Turns every yes/no setting of the mod `id` off, each one saved and handed to the mod as a single edit would be.
/// Returns how many were on.
fn disable_all_in(mods: &mut Mods, world: &dyn WorldView, id: &str, out: &mut Vec<Order>) -> Result<usize, ModError> {
    let page = mods.settings_page(id)?;
    let pins = mods.pins_of(id);
    let keys = switched_off(&page.controls, |key| pins.contains_key(key));
    for key in &keys {
        mods.edit_setting(world, id, key, SettingValue::Bool(false), out)?;
    }
    Ok(keys.len())
}

fn json(value: &SettingValue) -> Value {
    match value {
        SettingValue::Bool(on) => Value::Bool(*on),
        SettingValue::Int(n) => Value::from(*n),
        SettingValue::Float(x) => Value::from(*x),
        SettingValue::Text(text) => Value::from(text.as_str()),
    }
}

/// One setting as the tab draws it.
fn control_state(control: &Control, pinned: bool) -> ModSettingControl {
    let mut state = ModSettingControl {
        key: control.key.clone(),
        label: control.label.clone(),
        value: json(&control.value),
        pinned,
        ..ModSettingControl::default()
    };
    match &control.widget {
        Widget::Checkbox => "bool".clone_into(&mut state.kind),
        Widget::Slider { min, max, step } => {
            let kind = if matches!(control.default, SettingValue::Float(_)) { "float" } else { "int" };
            kind.clone_into(&mut state.kind);
            (state.min, state.max, state.step) = (*min, *max, *step);
        }
        Widget::Dropdown { options } => {
            "enum".clone_into(&mut state.kind);
            state.choices = options
                .iter()
                .enumerate()
                .map(|(index, label)| SettingChoice { value: Value::from(index), label: label.clone() })
                .collect();
        }
        Widget::TextField => "string".clone_into(&mut state.kind),
    }
    state
}

/// The value a theme sent for `control`, as the setting takes it: a boolean for a check box; for a slider, a number
/// (or the text of one the player typed) held to the slider's range and made whole, or put on its steps; a choice's
/// index (or its label) for a selector; text for a field. `None` when it does not fit.
fn setting_value(control: &Control, value: &Value) -> Option<SettingValue> {
    match &control.widget {
        Widget::Checkbox => value.as_bool().map(SettingValue::Bool),
        Widget::Slider { min, max, step } => {
            let number = match value {
                Value::String(text) => text.trim().parse::<f64>().ok(),
                _ => value.as_f64(),
            }
            .filter(|n| n.is_finite())?
            .clamp(min.min(*max), max.max(*min));
            if matches!(control.default, SettingValue::Float(_)) {
                let steps = if *step > 0.0 { ((number - min) / step).round() } else { 0.0 };
                let snapped =
                    if *step > 0.0 { (min + steps * step).clamp(min.min(*max), max.max(*min)) } else { number };
                // Clears the float noise of the stepping (0.1 + 0.2), not the setting's own precision.
                Some(SettingValue::Float((snapped * 1e9).round() / 1e9))
            } else {
                Some(SettingValue::Int(number.round() as i64))
            }
        }
        Widget::Dropdown { options } => match value {
            Value::String(label) => options.iter().position(|o| o == label),
            _ => value.as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < options.len()),
        }
        .and_then(|index| i64::try_from(index).ok())
        .map(SettingValue::Int),
        Widget::TextField => value.as_str().map(|text| SettingValue::Text(text.to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control(widget: Widget, value: SettingValue) -> Control {
        Control { key: "k".into(), label: "Label".into(), widget, default: value.clone(), value }
    }

    /// Behaviour: each widget of a settings page becomes the tab's kind, with its bounds or choices and its current
    /// value; a value sent back for it is the setting value it showed. Why: the tab must set exactly what the mod's
    /// own settings page would.
    #[test]
    fn every_kind_of_setting_goes_there_and_back() {
        let cases = [
            (control(Widget::Checkbox, SettingValue::Bool(true)), "bool"),
            (control(Widget::Slider { min: 1.0, max: 120.0, step: 1.0 }, SettingValue::Int(6)), "int"),
            (control(Widget::Slider { min: 0.0, max: 2.0, step: 0.02 }, SettingValue::Float(0.5)), "float"),
            (control(Widget::Dropdown { options: vec!["a".into(), "b".into()] }, SettingValue::Int(1)), "enum"),
            (control(Widget::TextField, SettingValue::Text("auto".into())), "string"),
        ];
        for (control, kind) in cases {
            let state = control_state(&control, false);
            assert_eq!(state.kind, kind);
            assert_eq!(state.label, "Label");
            assert_eq!(setting_value(&control, &state.value), Some(control.value.clone()), "{kind}");
        }
        let slider =
            control_state(&control(Widget::Slider { min: 1.0, max: 120.0, step: 1.0 }, SettingValue::Int(6)), true);
        assert_eq!((slider.min, slider.max, slider.step, slider.value.clone()), (1.0, 120.0, 1.0, Value::from(6)));
        assert!(slider.pinned);
        let choice = control_state(
            &control(Widget::Dropdown { options: vec!["a".into(), "b".into()] }, SettingValue::Int(0)),
            false,
        );
        assert_eq!(choice.choices.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(choice.choices[1].value, Value::from(1));
    }

    /// Behaviour: a stepped number lands on the slider's steps (an integer from a float the template computed, a
    /// float without the noise of adding steps), a choice may be named by its label, and a value of the wrong kind
    /// is refused. Why: the template only adds and subtracts steps; the schema checks the range.
    #[test]
    fn values_from_the_template_fit_the_setting() {
        let int = control(Widget::Slider { min: 1.0, max: 120.0, step: 1.0 }, SettingValue::Int(6));
        assert_eq!(setting_value(&int, &Value::from(120.0)), Some(SettingValue::Int(120)));
        assert_eq!(setting_value(&int, &Value::from("seven")), None);
        let float = control(Widget::Slider { min: 0.0, max: 1.0, step: 0.1 }, SettingValue::Float(0.2));
        assert_eq!(setting_value(&float, &Value::from(0.1 + 0.2)), Some(SettingValue::Float(0.3)));
        let choice = control(Widget::Dropdown { options: vec!["off".into(), "daily".into()] }, SettingValue::Int(0));
        assert_eq!(setting_value(&choice, &Value::from("daily")), Some(SettingValue::Int(1)));
        assert_eq!(setting_value(&choice, &Value::from(2)), None, "no such choice");
        assert_eq!(setting_value(&choice, &Value::from("weekly")), None);
        let check = control(Widget::Checkbox, SettingValue::Bool(false));
        assert_eq!(setting_value(&check, &Value::from(1)), None);
        let text = control(Widget::TextField, SettingValue::Text(String::new()));
        assert_eq!(setting_value(&text, &Value::from(true)), None);
    }

    /// Behaviour: a quantity typed into a number field arrives as text; it is read as a number (blanks around it
    /// ignored), held to the setting's range and made whole for a whole-number setting or put on the slider's steps
    /// for a fractional one; text that is not a finite number is refused. A number from the steppers is held the
    /// same way. Why: Avenue-only; the field lets the player type any quantity, and the setting must still get a
    /// value its schema accepts.
    #[test]
    fn a_typed_quantity_is_read_and_held_to_the_range() {
        let int = control(Widget::Slider { min: 1.0, max: 120.0, step: 1.0 }, SettingValue::Int(6));
        let typed = |text: &str| setting_value(&int, &Value::from(text));
        assert_eq!(typed("45"), Some(SettingValue::Int(45)));
        assert_eq!(typed(" 7.6 "), Some(SettingValue::Int(8)), "rounded to a whole number");
        assert_eq!(typed("500"), Some(SettingValue::Int(120)), "held to the maximum");
        assert_eq!(typed("-3"), Some(SettingValue::Int(1)), "held to the minimum");
        assert_eq!(setting_value(&int, &Value::from(500.0)), Some(SettingValue::Int(120)));
        for refused in ["", "  ", "abc", "4 5", "NaN", "inf"] {
            assert_eq!(typed(refused), None, "{refused:?}");
        }
        let float = control(Widget::Slider { min: 0.0, max: 2.0, step: 0.1 }, SettingValue::Float(0.5));
        assert_eq!(setting_value(&float, &Value::from("0.37")), Some(SettingValue::Float(0.4)), "on the steps");
        assert_eq!(setting_value(&float, &Value::from("9")), Some(SettingValue::Float(2.0)), "held to the maximum");
        assert_eq!(setting_value(&float, &Value::from("-1")), Some(SettingValue::Float(0.0)), "held to the minimum");
    }

    /// Behaviour: a mod's mark is the initials of the first two words of its name, upper-cased, or the first letter
    /// of a one-word name; a name without letters or digits gets a neutral mark. Why: Avenue-only; mods ship no
    /// picture, so the Mods list tells them apart by a mark drawn from the name the player reads.
    #[test]
    fn a_mods_mark_is_the_initials_of_its_name() {
        assert_eq!(monogram("Auto-Save"), "A");
        assert_eq!(monogram("Traffic Tint"), "TT");
        assert_eq!(monogram("visual clarity tools"), "VC");
        assert_eq!(monogram("  élan  vital "), "ÉV");
        assert_eq!(monogram("3D Trees"), "3T");
        assert_eq!(monogram("—"), "?");
        assert_eq!(monogram(""), "?");
    }

    /// Behaviour: Disable all picks every yes/no setting of the page that is on and that no other mod pins; the
    /// settings that are off, pinned or not yes/no are left alone. Why: Avenue-only; the button turns the mod's
    /// features off without touching its numbers, and a pinned setting is another mod's to hold.
    #[test]
    fn disable_all_picks_the_yes_no_settings_that_are_on() {
        let on = |key: &str| Control { key: key.into(), ..control(Widget::Checkbox, SettingValue::Bool(true)) };
        let off = |key: &str| Control { key: key.into(), ..control(Widget::Checkbox, SettingValue::Bool(false)) };
        let number = Control {
            key: "n".into(),
            ..control(Widget::Slider { min: 0.0, max: 9.0, step: 1.0 }, SettingValue::Int(3))
        };
        let controls = [on("a"), off("b"), number, on("pinned"), on("c")];
        assert_eq!(switched_off(&controls, |key| key == "pinned"), ["a", "c"]);
        assert!(switched_off(&[off("b")], |_| false).is_empty());
    }

    struct World;

    impl av_mods::WorldView for World {
        fn date(&self) -> avenue_mod_api::Date {
            avenue_mod_api::Date::default()
        }
        fn funds(&self) -> avenue_mod_api::Money {
            avenue_mod_api::Money(0)
        }
        fn residential_population(&self) -> u32 {
            0
        }
        fn city_cells(&self) -> (u32, u32) {
            (64, 64)
        }
        fn zone_at(&self, _cell: avenue_mod_api::CellXZ) -> Option<avenue_mod_api::ZoneType> {
            None
        }
        fn saved_id(&self, object: avenue_mod_api::ObjRef) -> Option<u64> {
            Some(object.raw())
        }
    }

    struct Quiet;
    impl avenue_mod_api::Hooks for Quiet {
        fn register(&self, _: &mut dyn avenue_mod_api::Registrar) {}
    }

    /// A native mod whose `mod.toml` labels its settings in English and Brazilian Portuguese.
    fn localized_mod() -> av_mods::Linked {
        let manifest = format!(
            "id = \"tinted\"\nname = \"Tinted\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n\
             capabilities = []\n[native]\nbuild = \"{}\"\n\
             [settings.overlay]\nkind = \"bool\"\ndefault = false\n\
             label = {{ en = \"Route overlay\", \"pt-BR\" = \"Sobreposição de rotas\" }}\n\
             [settings.plain]\nkind = \"int\"\ndefault = 3\nmin = 1\nmax = 9\nlabel = \"Plain\"\n",
            env!("CARGO_PKG_VERSION")
        );
        av_mods::Linked {
            locales: &[],
            manifest: Box::leak(manifest.into_boxed_str()),
            entry: || avenue_mod_api::NativeMod {
                api: avenue_mod_api::API,
                create: || -> Box<dyn avenue_mod_api::Hooks> { Box::new(Quiet) },
            },
        }
    }

    /// Behaviour: the Mods tab reads a mod's settings from its manifest and shows each label in the game's language
    /// when the manifest translates it (`pt-BR`, or `pt` alone), in English otherwise; a setting with a plain label
    /// shows it in every language. Why: Avenue-only; `mod.toml` is the one source of a mod's settings, translations
    /// included, so the tab must not fall back to the English text the settings page keeps.
    #[test]
    fn the_tab_shows_the_manifests_label_in_the_games_language() {
        let root = tempfile::tempdir().unwrap();
        let open = || {
            Mods::load(av_mods::LoadOptions {
                paths: Some(av_mods::ModPaths {
                    mods_dir: root.path().join("Mods"),
                    settings_dir: root.path().join("Settings"),
                }),
                linked: vec![localized_mod()],
                build: env!("CARGO_PKG_VERSION").into(),
                timing: av_mods::Timing::Deterministic,
                spawn: av_mods::run_inline(),
            })
        };
        let mut mods = open();
        mods.set_enabled("tinted", true).unwrap();
        mods.set_trusted("tinted", true).unwrap();
        drop(mods);
        let mods = open();
        let labels = |locale: &str| {
            let listed = entries_in(&mods, locale);
            let tinted = listed.into_iter().find(|entry| entry.id == "tinted").expect("the mod is listed");
            tinted.controls.into_iter().map(|c| (c.key, c.label, c.kind)).collect::<Vec<_>>()
        };
        let row = |key: &str, label: &str, kind: &str| (key.to_owned(), label.to_owned(), kind.to_owned());
        assert_eq!(labels("pt-BR"), [row("overlay", "Sobreposição de rotas", "bool"), row("plain", "Plain", "int")]);
        assert_eq!(labels("pt")[0].1, "Sobreposição de rotas", "the language alone");
        assert_eq!(labels("fr")[0].1, "Route overlay", "no translation: English");
        assert_eq!(labels("en"), [row("overlay", "Route overlay", "bool"), row("plain", "Plain", "int")]);
    }

    const TINTED_LOCALES: &[(&str, &str)] = &[(
        "pt-BR",
        "[mod]\nname = \"Tingido\"\nsummary = \"Pinta as rotas.\"\n\
         [settings.overlay]\nlabel = \"Sobreposição de rotas\"\n\
         [settings.style]\nlabel = \"Estilo\"\nchoices = [\"curto\", \"longo\"]\n",
    )];

    /// A native mod whose `mod.toml` is English only and whose translations are in a `locales/pt-BR.toml` file.
    fn mod_with_locale_file() -> av_mods::Linked {
        let manifest = format!(
            "id = \"tinted\"\nname = \"Tinted\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n\
             description = \"Tints the routes.\"\ncapabilities = []\n[native]\nbuild = \"{}\"\n\
             [settings.overlay]\nkind = \"bool\"\ndefault = false\nlabel = \"Route overlay\"\n\
             [settings.style]\nkind = \"choice\"\noptions = [\"short\", \"long\"]\ndefault = \"short\"\nlabel = \"Style\"\n",
            env!("CARGO_PKG_VERSION")
        );
        av_mods::Linked {
            manifest: Box::leak(manifest.into_boxed_str()),
            locales: TINTED_LOCALES,
            entry: || avenue_mod_api::NativeMod {
                api: avenue_mod_api::API,
                create: || -> Box<dyn avenue_mod_api::Hooks> { Box::new(Quiet) },
            },
        }
    }

    /// Behaviour: the Mods tab shows a mod's name, its settings' labels and its choice options in the game's language
    /// when the mod has a `locales/<tag>.toml` file for it (the mod's summary comes with its row), and in English
    /// for a language it has no file for; the value a choice sends back is still its option's index. Why: Avenue-only;
    /// the official mods ship their translations as locale files, so the tab must read what the overlay put on the
    /// manifest.
    #[test]
    fn the_tab_shows_the_locale_files_texts_in_the_games_language() {
        let root = tempfile::tempdir().unwrap();
        let open = || {
            Mods::load(av_mods::LoadOptions {
                paths: Some(av_mods::ModPaths {
                    mods_dir: root.path().join("Mods"),
                    settings_dir: root.path().join("Settings"),
                }),
                linked: vec![mod_with_locale_file()],
                build: env!("CARGO_PKG_VERSION").into(),
                timing: av_mods::Timing::Deterministic,
                spawn: av_mods::run_inline(),
            })
        };
        let mut mods = open();
        mods.set_enabled("tinted", true).unwrap();
        mods.set_trusted("tinted", true).unwrap();
        drop(mods);
        let mods = open();
        let shown = |locale: &str| {
            let entry = entries_in(&mods, locale).into_iter().find(|entry| entry.id == "tinted").expect("listed");
            let controls = entry
                .controls
                .iter()
                .map(|c| {
                    (c.label.clone(), c.choices.iter().map(|o| (o.value.clone(), o.label.clone())).collect::<Vec<_>>())
                })
                .collect::<Vec<_>>();
            (entry.name, entry.summary, controls)
        };
        let option = |index: usize, label: &str| (Value::from(index), label.to_owned());
        assert_eq!(
            shown("pt-BR"),
            (
                "Tingido".to_owned(),
                "Pinta as rotas.".to_owned(),
                vec![
                    ("Sobreposição de rotas".to_owned(), vec![]),
                    ("Estilo".to_owned(), vec![option(0, "curto"), option(1, "longo")]),
                ]
            )
        );
        assert_eq!(
            shown("fr"),
            (
                "Tinted".to_owned(),
                "Tints the routes.".to_owned(),
                vec![
                    ("Route overlay".to_owned(), vec![]),
                    ("Style".to_owned(), vec![option(0, "short"), option(1, "long")]),
                ]
            )
        );
    }

    /// A native mod with two yes/no settings (one on, one off by default) and a number.
    fn mod_with_toggles() -> av_mods::Linked {
        let manifest = format!(
            "id = \"tinted\"\nname = \"Tinted\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n\
             authors = [\"Ana\", \"Bo\"]\ncapabilities = []\n[native]\nbuild = \"{}\"\n\
             [settings.overlay]\nkind = \"bool\"\ndefault = true\nlabel = \"Route overlay\"\n\
             [settings.labels]\nkind = \"bool\"\ndefault = false\nlabel = \"Labels\"\n\
             [settings.count]\nkind = \"int\"\ndefault = 3\nmin = 1\nmax = 9\nlabel = \"Count\"\n",
            env!("CARGO_PKG_VERSION")
        );
        av_mods::Linked {
            manifest: Box::leak(manifest.into_boxed_str()),
            locales: &[],
            entry: || avenue_mod_api::NativeMod {
                api: avenue_mod_api::API,
                create: || -> Box<dyn avenue_mod_api::Hooks> { Box::new(Quiet) },
            },
        }
    }

    /// Behaviour: Disable all turns the mod's yes/no settings off and leaves its number as it was; Recommended
    /// then puts every setting back to the default its manifest declares (the overlay on again, the number back to
    /// 3); both are saved with the mod's settings and still there after a restart. The list names the mod's authors.
    /// Why: Avenue-only; the Mods tab's two buttons must change the same saved values the mod reads, as one
    /// setting changed by hand does.
    #[test]
    fn disable_all_and_recommended_are_saved() {
        let root = tempfile::tempdir().unwrap();
        let open = || {
            Mods::load(av_mods::LoadOptions {
                paths: Some(av_mods::ModPaths {
                    mods_dir: root.path().join("Mods"),
                    settings_dir: root.path().join("Settings"),
                }),
                linked: vec![mod_with_toggles()],
                build: env!("CARGO_PKG_VERSION").into(),
                timing: av_mods::Timing::Deterministic,
                spawn: av_mods::run_inline(),
            })
        };
        let mut mods = open();
        mods.set_enabled("tinted", true).unwrap();
        mods.set_trusted("tinted", true).unwrap();
        drop(mods);
        let values = |mods: &Mods| {
            let entry = entries_in(mods, "en").into_iter().find(|entry| entry.id == "tinted").expect("listed");
            entry.controls.into_iter().map(|c| (c.key, c.value)).collect::<Vec<_>>()
        };
        let row = |overlay: bool, labels: bool, count: i64| {
            vec![
                ("overlay".to_owned(), Value::Bool(overlay)),
                ("labels".to_owned(), Value::Bool(labels)),
                ("count".to_owned(), Value::from(count)),
            ]
        };
        let mut mods = open();
        let listed = entries_in(&mods, "en").into_iter().find(|entry| entry.id == "tinted").expect("listed");
        assert_eq!(
            (listed.author.as_str(), listed.kind.as_str(), listed.monogram.as_str()),
            ("Ana, Bo", "native", "T")
        );
        let mut out = Vec::new();
        mods.edit_setting(&World, "tinted", "labels", SettingValue::Bool(true), &mut out).unwrap();
        mods.edit_setting(&World, "tinted", "count", SettingValue::Int(7), &mut out).unwrap();
        assert_eq!(values(&mods), row(true, true, 7));

        assert_eq!(disable_all_in(&mut mods, &World, "tinted", &mut out).expect("saved"), 2, "two were on");
        assert_eq!(values(&mods), row(false, false, 7), "the number is left alone");
        drop(mods);
        let mut mods = open();
        assert_eq!(values(&mods), row(false, false, 7), "saved with the mod's settings");

        mods.reset_settings(&World, "tinted", &mut out).expect("saved");
        assert_eq!(values(&mods), row(true, false, 3), "every setting back to its default");
        drop(mods);
        assert_eq!(values(&open()), row(true, false, 3), "saved with the mod's settings");
    }

    /// Writes the package `file` of `dir` holding only the manifest `text`.
    fn package(dir: &std::path::Path, file: &str, text: &str) {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::fs::File::create(dir.join(file)).unwrap());
        zip.start_file("mod.toml", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
        zip.finish().unwrap();
    }

    /// Behaviour: under the wasm-only mods profile, the Mods tab lists, after the mods that loaded, every package the
    /// profile left out (a native package of the mods folder, a native mod linked into the game and a package that
    /// needs a native one), each marked refused and inactive, with no settings, its own name, version and authors,
    /// and why it is off in place of its description; under the compatibility profile none of them is listed as
    /// refused. Why: Avenue-only; a player who installed a mod must see on the Mods screen that it is incompatible
    /// with a WASM-only install, and why, not find it silently missing.
    #[test]
    fn a_package_the_profile_refuses_is_listed_with_why() {
        let root = tempfile::tempdir().unwrap();
        let paths =
            av_mods::ModPaths { mods_dir: root.path().join("Mods"), settings_dir: root.path().join("Settings") };
        std::fs::create_dir_all(&paths.mods_dir).unwrap();
        package(
            &paths.mods_dir,
            "nat_tool.citymod",
            "id = \"nat_tool\"\nname = \"Native Tool\"\nversion = \"2.1.0\"\nauthors = [\"Ana\"]\napi = \"1.0\"\n\
             kind = \"native\"\ndescription = \"Does native things.\"\n[native]\nbuild = \"b\"\n",
        );
        package(
            &paths.mods_dir,
            "nat_user.citymod",
            "id = \"nat_user\"\nname = \"Tool Skins\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n\
             [dependencies]\nnat_tool = \"^2\"\n",
        );
        package(
            &paths.mods_dir,
            "pack.citymod",
            "id = \"pack\"\nname = \"Pack\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n",
        );
        let open = || {
            Mods::load(av_mods::LoadOptions {
                paths: Some(paths.clone()),
                linked: vec![mod_with_toggles()],
                build: env!("CARGO_PKG_VERSION").into(),
                timing: av_mods::Timing::Deterministic,
                spawn: av_mods::run_inline(),
            })
        };
        let mut mods = open();
        for id in ["tinted", "nat_tool", "nat_user", "pack"] {
            mods.set_enabled(id, true).unwrap();
        }
        mods.set_trusted("tinted", true).unwrap();
        drop(mods);

        let mods = av_mods::with_profile(av_mods::ModsProfile::WasmOnly, open);
        let listed = entries_in(&mods, "en");
        let ids: Vec<&str> = listed.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, ["pack", "tinted", "nat_tool", "nat_user"], "the loaded mod first, then the refused ones");
        let refused: Vec<&ModSettingsEntry> = listed.iter().filter(|entry| entry.badge == "refused").collect();
        assert_eq!(refused.len(), 3, "{listed:#?}");
        for entry in &refused {
            assert!(!entry.running && entry.controls.is_empty(), "{entry:#?}");
            assert!(entry.summary.contains("wasm-only"), "the reason names the profile: {}", entry.summary);
        }
        let tool = refused.iter().find(|entry| entry.id == "nat_tool").expect("the native package is listed");
        assert_eq!(
            (tool.name.as_str(), tool.version.as_str(), tool.author.as_str(), tool.kind.as_str()),
            ("Native Tool", "2.1.0", "Ana", "native")
        );
        assert_eq!(tool.monogram, "NT");
        assert!(
            tool.summary.contains("native") && tool.summary.contains(av_mods::PROFILE_ENV),
            "it says it is native code and how to load it: {}",
            tool.summary
        );
        let user = refused.iter().find(|entry| entry.id == "nat_user").expect("the dependent is listed");
        assert_eq!((user.name.as_str(), user.kind.as_str()), ("Tool Skins", "content"));
        assert!(user.summary.contains("nat_tool"), "it names the native package it needs: {}", user.summary);
        let linked = refused.iter().find(|entry| entry.id == "tinted").expect("the linked native mod is listed");
        assert_eq!(linked.author, "Ana, Bo");

        let compatible = open();
        let listed = entries_in(&compatible, "en");
        assert!(listed.iter().all(|entry| entry.badge != "refused"), "{listed:#?}");
        let ids: Vec<&str> = listed.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, ["tinted", "pack"], "the loaded mods only");
    }
}
