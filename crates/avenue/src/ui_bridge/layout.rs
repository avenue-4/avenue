//! The HUD's own options: where it puts its build menus (a dock along the bottom edge, or a sidebar on the left)
//! and whether it shows the frame-rate badge. Avenue-only.
//!
//! Both are the engine's own UI settings: the options window's pick is the engine's and lasts for the session.
//! `AVENUE_FPS_HUD=1` forces the badge on. Deterministic and
//! automated runs never show it, so their pictures do not depend on the wall clock.

use std::cell::Cell;

use avenue_ui::UiStateSnapshot;
use avenue_ui::state::{SettingChoice, SettingState, Value};

/// The option's name in the HUD's settings and calls.
pub(super) const SETTING_ID: &str = "hudLayout";
/// Names the layout a run starts in.
const LAYOUT_ENV: &str = "AVENUE_HUD_LAYOUT";
/// The layouts, in the order of the mod's options: name and label.
const CHOICES: [(&str, &str); 2] = [("horizontal", "Horizontal dock"), ("vertical", "Vertical sidebar")];

/// The badge's name in the HUD's settings and calls, and the switch that forces it on.
pub(super) const FPS_SETTING_ID: &str = "showFps";
const FPS_ENV: &str = "AVENUE_FPS_HUD";

thread_local! {
    /// The badge's switch as the engine's options window picked it.
    static FPS_SESSION: Cell<Option<bool>> = const { Cell::new(None) };
    /// The layout the engine's options window picked.
    static SESSION: Cell<Option<usize>> = const { Cell::new(None) };
}

/// The index of a layout given by its name or by its number.
fn index_of(value: &Value) -> Option<usize> {
    match value.as_str() {
        Some(name) => CHOICES.iter().position(|(choice, _)| *choice == name),
        None => value.as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < CHOICES.len()),
    }
}

/// The layout to show: the engine's pick; without one, the environment's, then the first.
fn pick(engine: Option<usize>, env: Option<&str>) -> &'static str {
    let index = engine.or_else(|| env.and_then(|name| CHOICES.iter().position(|(choice, _)| *choice == name)));
    index.and_then(|i| CHOICES.get(i)).unwrap_or(&CHOICES[0]).0
}

/// Whether the badge is wanted: forced by the environment (`1` or `true`), else the engine's pick, else off.
fn pick_fps(env: Option<&str>, engine: Option<bool>) -> bool {
    matches!(env, Some("1" | "true")) || engine.unwrap_or(false)
}

/// Whether the badge is wanted now.
fn fps_wanted() -> bool {
    pick_fps(std::env::var(FPS_ENV).ok().as_deref(), FPS_SESSION.get())
}

/// The layout the HUD shows now.
fn current() -> &'static str {
    pick(SESSION.get(), std::env::var(LAYOUT_ENV).ok().as_deref())
}

/// Fills `hudLayout` and `showFps`, and adds both options to the options window's display tab.
pub(super) fn read(snap: &mut UiStateSnapshot) {
    let layout = current();
    layout.clone_into(&mut snap.hud_layout);
    snap.settings.push(SettingState {
        id: SETTING_ID.to_owned(),
        tab: "display".to_owned(),
        label: "HUD layout".to_owned(),
        kind: "choice".to_owned(),
        value: Value::String(layout.to_owned()),
        choices: CHOICES
            .iter()
            .map(|(value, label)| SettingChoice {
                value: Value::String((*value).to_owned()),
                label: (*label).to_owned(),
            })
            .collect(),
    });
    let wanted = fps_wanted();
    snap.show_fps = wanted && !framework::clock::deterministic() && !crate::platform::automated_run();
    snap.settings.push(SettingState {
        id: FPS_SETTING_ID.to_owned(),
        tab: "display".to_owned(),
        label: "Show FPS".to_owned(),
        kind: "toggle".to_owned(),
        value: Value::Bool(wanted),
        choices: Vec::new(),
    });
}

/// Takes the layout picked in the options window as the engine's; a value that names no layout changes nothing.
pub(super) fn set(value: &Value) -> bool {
    let Some(index) = index_of(value) else { return true };
    SESSION.set(Some(index));
    true
}

/// Takes the badge's switch from the options window as the engine's; a value that is not a boolean changes nothing.
pub(super) fn set_fps(value: &Value) -> bool {
    let Some(on) = value.as_bool() else { return true };
    FPS_SESSION.set(Some(on));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Avenue-only. The engine's pick wins over the environment, and anything unknown is the horizontal dock.
    #[test]
    fn the_layout_comes_from_the_engine_then_the_environment() {
        assert_eq!(pick(Some(0), Some("vertical")), "horizontal");
        assert_eq!(pick(Some(1), Some("horizontal")), "vertical");
        assert_eq!(pick(None, Some("vertical")), "vertical");
        assert_eq!(pick(None, Some("diagonal")), "horizontal");
        assert_eq!(pick(None, None), "horizontal");
        assert_eq!(pick(Some(7), None), "horizontal");
    }

    /// Avenue-only. A layout is named or numbered; anything else is none.
    #[test]
    fn layouts_are_named_or_numbered() {
        assert_eq!(index_of(&Value::from("horizontal")), Some(0));
        assert_eq!(index_of(&Value::from("vertical")), Some(1));
        assert_eq!(index_of(&Value::from(1)), Some(1));
        assert_eq!(index_of(&Value::from(2)), None);
        assert_eq!(index_of(&Value::from("diagonal")), None);
        assert_eq!(index_of(&Value::from(true)), None);
    }

    /// Avenue-only. `AVENUE_FPS_HUD` forces the badge on; otherwise the engine's pick decides, and the default is off.
    #[test]
    fn the_fps_switch_comes_from_the_environment_then_the_engine() {
        assert!(pick_fps(Some("1"), Some(false)));
        assert!(pick_fps(Some("true"), None));
        assert!(pick_fps(Some("0"), Some(true)));
        assert!(!pick_fps(Some("0"), Some(false)));
        assert!(pick_fps(None, Some(true)));
        assert!(!pick_fps(None, None));
    }

    /// Avenue-only. The options window's toggle lasts for the session; a deterministic run keeps the
    /// toggle's value but never shows the badge.
    #[test]
    fn the_session_toggle_is_kept_and_a_deterministic_run_hides_the_badge() {
        let _guard = framework::clock::deterministic_on_this_thread(true);
        assert!(set_fps(&Value::Bool(true)));
        assert!(set_fps(&Value::from("yes")), "ignored");
        let mut snap = UiStateSnapshot::default();
        read(&mut snap);
        let setting = snap.settings.iter().find(|s| s.id == FPS_SETTING_ID).expect("the option");
        assert_eq!((setting.tab.as_str(), setting.kind.as_str()), ("display", "toggle"));
        assert_eq!(setting.value, Value::Bool(true));
        assert!(!snap.show_fps);
        assert_eq!(snap.fps_text, "");
    }
}
