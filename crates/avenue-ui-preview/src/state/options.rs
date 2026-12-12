//! The options window's calls: the game's settings and the mods' settings, with the game's checks and coercion of
//! what the HUD sends (a typed number is parsed, held to its range and put on its steps).

use avenue_ui::state::{ModSettingControl, SettingState, Value};

use super::city::FPS_TEXT;
use super::{Applied, PreviewCityState};
use crate::mods::ModCatalog;

/// The mod that carries the HUD's own options (layout and frame-rate badge).
pub const HUD_MOD: &str = "sample_hud";
/// The layout's key in that mod, and its id in the options window.
pub const LAYOUT_KEY: &str = "hud_layout";
pub const LAYOUT_SETTING: &str = "hudLayout";
/// The badge's key in that mod, and its id in the options window.
pub const FPS_KEY: &str = "show_fps";
pub const FPS_SETTING: &str = "showFps";
/// The layouts in the order of the mod's choices.
pub const LAYOUTS: [&str; 2] = ["horizontal", "vertical"];

/// The index of a layout given by its name or by its number. Game ref: `layout.rs` `index_of`.
fn layout_index(value: &Value) -> Option<usize> {
    match value.as_str() {
        Some(name) => LAYOUTS.iter().position(|layout| *layout == name),
        None => value.as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < LAYOUTS.len()),
    }
}

/// Stores one of the HUD's own options in the default HUD's mod when it is listed, else in the snapshot alone (the
/// game keeps it for the session when the mod is not running).
fn set_console(state: &mut PreviewCityState, key: &str, value: Value, mods: &mut dyn ModCatalog) -> Result<(), String> {
    let listed = state.snapshot.mod_settings.iter().any(|entry| entry.id == HUD_MOD);
    if listed {
        mods.set(HUD_MOD, key, &value)?;
        state.refresh_mods(mods);
    } else {
        match key {
            LAYOUT_KEY => {
                let index = layout_index(&value).unwrap_or(0);
                LAYOUTS[index].clone_into(&mut state.snapshot.hud_layout);
            }
            _ => state.snapshot.show_fps = value.as_bool().unwrap_or(false),
        }
        show_console(state);
    }
    Ok(())
}

/// The value a game setting takes: one of its choices for a choice, on or off (a number counts) for a toggle, a
/// level from 0 to 1. Game ref: `media.rs` `settings_set` (`Store::Flag`, `Store::Music` / `Store::Effects`).
fn game_value(setting: &SettingState, value: &Value) -> Option<Value> {
    match setting.kind.as_str() {
        "toggle" => value.as_bool().or_else(|| value.as_f64().map(|v| v != 0.0)).map(Value::Bool),
        "level" => value.as_f64().filter(|v| v.is_finite()).map(|v| Value::from(v.clamp(0.0, 1.0))),
        "choice" => setting.choices.iter().find(|choice| choice.value == *value).map(|choice| choice.value.clone()),
        _ => Some(value.clone()),
    }
}

/// `settings.set(id, value)`. Game ref: `media.rs` `settings_set`, `layout.rs` `set` / `set_fps`: the HUD's own two
/// options are settings of the default HUD's mod; an id the game does not have is not run.
pub(super) fn settings_set(
    state: &mut PreviewCityState,
    id: &str,
    value: &Value,
    mods: &mut dyn ModCatalog,
) -> Applied {
    let console = match id {
        LAYOUT_SETTING => layout_index(value).map(|index| (LAYOUT_KEY, Value::from(index))),
        FPS_SETTING => value.as_bool().map(|on| (FPS_KEY, Value::Bool(on))),
        _ => {
            let Some(setting) = state.snapshot.settings.iter_mut().find(|s| s.id == id) else {
                return Applied::unwired(format!("the game has no setting {id}"));
            };
            return match game_value(setting, value) {
                Some(value) => {
                    setting.value = value;
                    Applied::done(format!("{id} = {}", setting.value))
                }
                None => Applied::done(format!("{id}: {value} does not fit: nothing changed")),
            };
        }
    };
    let Some((key, value)) = console else {
        return Applied::done(format!("{id}: {value} does not fit: nothing changed"));
    };
    match set_console(state, key, value, mods) {
        Ok(()) => Applied::done(format!("{id} set")),
        Err(error) => Applied::done(format!("{id} refused: {error}")),
    }
}

/// `mod.setSetting(mod, key, value)`. Game ref: `mod_settings.rs` `set`: a value that does not fit is refused and
/// changes nothing.
pub(super) fn mod_set_setting(
    state: &mut PreviewCityState,
    mod_id: &str,
    key: &str,
    value: &Value,
    mods: &mut dyn ModCatalog,
) -> Applied {
    match mods.set(mod_id, key, value) {
        Ok(stored) => {
            state.refresh_mods(mods);
            Applied::done(format!("{mod_id}.{key} = {stored}"))
        }
        Err(error) => Applied::done(format!("{mod_id}.{key} refused: {error}")),
    }
}

/// `mod.resetSettings(mod)`: the Recommended button. Game ref: `mod_settings.rs` `reset`.
pub(super) fn mod_reset(state: &mut PreviewCityState, mod_id: &str, mods: &mut dyn ModCatalog) -> Applied {
    match mods.reset(mod_id) {
        Ok(()) => {
            state.refresh_mods(mods);
            Applied::done(format!("{mod_id} back to its recommended settings"))
        }
        Err(error) => Applied::done(format!("{mod_id} refused: {error}")),
    }
}

/// `mod.disableSettings(mod)`: the Disable all button. Game ref: `mod_settings.rs` `disable_all_in`.
pub(super) fn mod_disable(state: &mut PreviewCityState, mod_id: &str, mods: &mut dyn ModCatalog) -> Applied {
    match mods.disable(mod_id) {
        Ok(count) => {
            state.refresh_mods(mods);
            Applied::done(format!("{mod_id}: {count} switched off"))
        }
        Err(error) => Applied::done(format!("{mod_id} refused: {error}")),
    }
}

/// Takes the HUD's layout and badge from the default HUD's mod, as listed in the Mods tab, into the snapshot and the
/// options window's display tab. Game ref: `layout.rs` `read`.
pub(super) fn sync_console(state: &mut PreviewCityState) {
    let console = state.snapshot.mod_settings.iter().find(|entry| entry.id == HUD_MOD);
    if let Some(console) = console {
        let value = |key: &str| console.controls.iter().find(|c| c.key == key).map(|c| c.value.clone());
        let layout = value(LAYOUT_KEY).and_then(|v| layout_index(&v)).unwrap_or(0);
        let fps = value(FPS_KEY).and_then(|v| v.as_bool()).unwrap_or(false);
        LAYOUTS[layout].clone_into(&mut state.snapshot.hud_layout);
        state.snapshot.show_fps = fps;
    }
    show_console(state);
}

/// Shows the layout and the badge's switch in the display tab, and the badge's line.
fn show_console(state: &mut PreviewCityState) {
    let snapshot = &mut state.snapshot;
    let (layout, fps) = (snapshot.hud_layout.clone(), snapshot.show_fps);
    for setting in &mut snapshot.settings {
        match setting.id.as_str() {
            LAYOUT_SETTING => setting.value = Value::String(layout.clone()),
            FPS_SETTING => setting.value = Value::Bool(fps),
            _ => {}
        }
    }
    snapshot.fps_text = if fps { FPS_TEXT.to_owned() } else { String::new() };
}

/// The value a mod setting takes from what the HUD sent, the way the game coerces it: a boolean for `bool`; for a
/// number, a number or the text of one, held to the range, made whole (`int`) or put on the steps (`float`); a
/// choice's index or label for `enum`; text for `string`. `None` when it does not fit. Game ref: `mod_settings.rs`
/// `setting_value`.
#[must_use]
pub fn coerce(control: &ModSettingControl, value: &Value) -> Option<Value> {
    match control.kind.as_str() {
        "bool" => value.as_bool().map(Value::Bool),
        "int" | "float" => {
            let (min, max, step) = (control.min, control.max, control.step);
            let number = match value {
                Value::String(text) => text.trim().parse::<f64>().ok(),
                _ => value.as_f64(),
            }
            .filter(|n| n.is_finite())?
            .clamp(min.min(max), max.max(min));
            if control.kind == "float" {
                let snapped = if step > 0.0 {
                    (min + ((number - min) / step).round() * step).clamp(min.min(max), max.max(min))
                } else {
                    number
                };
                Some(Value::from((snapped * 1e9).round() / 1e9))
            } else {
                #[allow(clippy::cast_possible_truncation)]
                let whole = number.round() as i64;
                Some(Value::from(whole))
            }
        }
        "enum" => match value {
            Value::String(label) => control.choices.iter().position(|c| c.label == *label),
            _ => value.as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < control.choices.len()),
        }
        .map(Value::from),
        "string" => value.as_str().map(|text| Value::String(text.to_owned())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::city::FPS_TEXT;
    use super::*;
    use crate::mods::SampleMods;
    use avenue_ui::UiCall;
    use avenue_ui::state::SettingChoice;
    use serde_json::json;

    fn sample() -> (PreviewCityState, SampleMods) {
        let mods = SampleMods::new();
        let mut state = PreviewCityState::sample();
        state.refresh_mods(&mods);
        (state, mods)
    }

    fn control_of<'a>(state: &'a PreviewCityState, mod_id: &str, key: &str) -> &'a ModSettingControl {
        let entry = state.snapshot.mod_settings.iter().find(|e| e.id == mod_id).expect("the mod");
        entry.controls.iter().find(|c| c.key == key).expect("the setting")
    }

    fn set(state: &mut PreviewCityState, mods: &mut SampleMods, mod_id: &str, key: &str, value: Value) -> Applied {
        state.apply(&UiCall::ModSetSetting { mod_id: mod_id.into(), key: key.into(), value }, mods)
    }

    /// The layout picked in the display tab is the default HUD mod's setting, and the other way round.
    #[test]
    fn hud_layout_from_options_and_from_mods_tab_is_one_value() {
        let (mut state, mut mods) = sample();
        assert_eq!(state.snapshot.hud_layout, "horizontal");
        state.apply(&UiCall::SettingsSet { id: LAYOUT_SETTING.into(), value: json!("vertical") }, &mut mods);
        assert_eq!(state.snapshot.hud_layout, "vertical");
        assert_eq!(control_of(&state, HUD_MOD, LAYOUT_KEY).value, json!(1));
        let display = state.snapshot.settings.iter().find(|s| s.id == LAYOUT_SETTING).unwrap();
        assert_eq!(display.value, json!("vertical"));
        set(&mut state, &mut mods, HUD_MOD, LAYOUT_KEY, json!(0));
        assert_eq!(state.snapshot.hud_layout, "horizontal");
        let display = state.snapshot.settings.iter().find(|s| s.id == LAYOUT_SETTING).unwrap();
        assert_eq!(display.value, json!("horizontal"));
        // A number picks by position; a name that is no layout changes nothing.
        state.apply(&UiCall::SettingsSet { id: LAYOUT_SETTING.into(), value: json!(1) }, &mut mods);
        assert_eq!(state.snapshot.hud_layout, "vertical");
        let applied =
            state.apply(&UiCall::SettingsSet { id: LAYOUT_SETTING.into(), value: json!("diagonal") }, &mut mods);
        assert!(applied.wired);
        assert_eq!(state.snapshot.hud_layout, "vertical");
    }

    /// The badge's switch shows the badge with its line; off, the line is empty.
    #[test]
    fn show_fps_sets_the_badge_text() {
        let (mut state, mut mods) = sample();
        assert!(!state.snapshot.show_fps && state.snapshot.fps_text.is_empty());
        state.apply(&UiCall::SettingsSet { id: FPS_SETTING.into(), value: json!(true) }, &mut mods);
        assert!(state.snapshot.show_fps);
        assert_eq!(state.snapshot.fps_text, FPS_TEXT);
        assert_eq!(control_of(&state, HUD_MOD, FPS_KEY).value, json!(true));
        set(&mut state, &mut mods, HUD_MOD, FPS_KEY, json!(false));
        assert!(!state.snapshot.show_fps && state.snapshot.fps_text.is_empty());
        assert_eq!(state.snapshot.settings.iter().find(|s| s.id == FPS_SETTING).unwrap().value, json!(false));
    }

    /// Typed text is read as a number, held to the range and made whole; text that is no number is refused; a float
    /// is put on its steps.
    #[test]
    fn typed_numbers_are_parsed_clamped_rounded() {
        let (mut state, mut mods) = sample();
        set(&mut state, &mut mods, "sample_a", "interval", json!("45"));
        assert_eq!(control_of(&state, "sample_a", "interval").value, json!(45));
        set(&mut state, &mut mods, "sample_a", "interval", json!(" 500 "));
        assert_eq!(control_of(&state, "sample_a", "interval").value, json!(120));
        set(&mut state, &mut mods, "sample_a", "interval", json!(7.6));
        assert_eq!(control_of(&state, "sample_a", "interval").value, json!(8));
        let refused = set(&mut state, &mut mods, "sample_a", "interval", json!("abc"));
        assert!(refused.effect.contains("refused"));
        assert_eq!(control_of(&state, "sample_a", "interval").value, json!(8));
        set(&mut state, &mut mods, "traffic_tint", "opacity", json!(0.33));
        assert_eq!(control_of(&state, "traffic_tint", "opacity").value, json!(0.35));
        set(&mut state, &mut mods, "sample_a", "backup", json!("Monthly"));
        assert_eq!(control_of(&state, "sample_a", "backup").value, json!(2));
        let unknown = set(&mut state, &mut mods, "sample_a", "nope", json!(1));
        assert!(unknown.effect.contains("refused"));
    }

    /// The coercion itself, kind by kind, as the game's `setting_value`.
    #[test]
    fn coerce_follows_the_game() {
        let control = |kind: &str, min, max, step| ModSettingControl {
            key: "k".into(),
            kind: kind.into(),
            min,
            max,
            step,
            choices: vec![
                SettingChoice { value: json!(0), label: "a".into() },
                SettingChoice { value: json!(1), label: "b".into() },
            ],
            ..ModSettingControl::default()
        };
        let boolean = control("bool", 0.0, 0.0, 0.0);
        assert_eq!(coerce(&boolean, &json!(true)), Some(json!(true)));
        assert_eq!(coerce(&boolean, &json!(1)), None);
        let int = control("int", 1.0, 120.0, 1.0);
        assert_eq!(coerce(&int, &json!(-4)), Some(json!(1)));
        assert_eq!(coerce(&int, &json!("inf")), None);
        let float = control("float", 0.0, 1.0, 0.1);
        assert_eq!(coerce(&float, &json!(0.1 + 0.2)), Some(json!(0.3)));
        let reversed = control("float", 1.0, 0.0, 0.0);
        assert_eq!(coerce(&reversed, &json!(2.0)), Some(json!(1.0)));
        let choice = control("enum", 0.0, 0.0, 0.0);
        assert_eq!(coerce(&choice, &json!("b")), Some(json!(1)));
        assert_eq!(coerce(&choice, &json!(2)), None);
        assert_eq!(coerce(&choice, &json!("c")), None);
        let text = control("string", 0.0, 0.0, 0.0);
        assert_eq!(coerce(&text, &json!("auto")), Some(json!("auto")));
        assert_eq!(coerce(&text, &json!(3)), None);
    }

    /// Recommended puts every setting of the mod back to its default; Disable all switches off what is on and not
    /// pinned, and says how many.
    #[test]
    fn recommended_and_disable_all() {
        let (mut state, mut mods) = sample();
        set(&mut state, &mut mods, "sample_a", "interval", json!(90));
        set(&mut state, &mut mods, "sample_a", "enabled", json!(false));
        state.apply(&UiCall::ModResetSettings("sample_a".into()), &mut mods);
        assert_eq!(control_of(&state, "sample_a", "interval").value, json!(10));
        assert_eq!(control_of(&state, "sample_a", "enabled").value, json!(true));
        set(&mut state, &mut mods, "traffic_tint", "overlay", json!(true));
        let off = state.apply(&UiCall::ModDisableSettings("traffic_tint".into()), &mut mods);
        assert!(off.effect.contains('1'), "{}", off.effect);
        assert_eq!(control_of(&state, "traffic_tint", "labels").value, json!(false));
        assert_eq!(control_of(&state, "traffic_tint", "overlay").value, json!(true), "pinned stays");
        let unknown = state.apply(&UiCall::ModResetSettings("nope".into()), &mut mods);
        assert!(unknown.effect.contains("refused"));
    }

    /// The game's own settings take their kind of value; an id the game does not have is not run.
    #[test]
    fn game_settings_take_their_values() {
        let (mut state, mut mods) = sample();
        let music =
            |state: &PreviewCityState| state.snapshot.settings.iter().find(|s| s.id == "music").unwrap().value.clone();
        state.apply(&UiCall::SettingsSet { id: "music".into(), value: json!(0.25) }, &mut mods);
        assert_eq!(music(&state), json!(0.25));
        state.apply(&UiCall::SettingsSet { id: "music".into(), value: json!("loud") }, &mut mods);
        assert_eq!(music(&state), json!(0.25), "not a level");
        state.apply(&UiCall::SettingsSet { id: "cityNames".into(), value: json!(0) }, &mut mods);
        assert_eq!(state.snapshot.settings.iter().find(|s| s.id == "cityNames").unwrap().value, json!(false));
        state.apply(&UiCall::SettingsSet { id: "detail".into(), value: json!("low") }, &mut mods);
        assert_eq!(state.snapshot.settings.iter().find(|s| s.id == "detail").unwrap().value, json!("low"));
        let unknown = state.apply(&UiCall::SettingsSet { id: "nope".into(), value: json!(1) }, &mut mods);
        assert!(!unknown.wired);
    }
}
