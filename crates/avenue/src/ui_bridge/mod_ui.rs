//! The controls of the mods' panels for the HTML HUD (`modControls`): the buttons, toggles and sliders that
//! `modPanels` leaves out, each with the action a click sends back, and whether a panel is a menu that drops from
//! the mod's key. Also lights a mod's key while the mod's panel of the same id is open.
//!
//! A click comes back as `mod.action(<mod>, <panel>/<widget>, <new value>)`, which the extras area hands to the mod.

use std::cell::RefCell;
use std::collections::BTreeMap;

use avenue_mod_api::ui::{PanelSpec, UiWidget};
use avenue_ui::UiStateSnapshot;
use avenue_ui::state::{ModControls, ModWidget};

/// The controls as last built, and the revision of the mods' UI they were built from.
#[derive(Default)]
struct Built {
    revision: Option<u64>,
    controls: BTreeMap<String, ModControls>,
}

thread_local! {
    static BUILT: RefCell<Built> = RefCell::new(Built::default());
}

/// Fills `modControls` and lights the keys of open panels. Runs every frame after the extras area filled
/// `modToolbar` and `modPanels`; the controls are built again only when the mods' UI changed.
pub(super) fn read(snap: &mut UiStateSnapshot) {
    let running = av_mods::site::with_mods(|mods| {
        let ui = mods.ui_state();
        let revision = ui.revision();
        if BUILT.with_borrow(|built| built.revision) != Some(revision) {
            let controls = ui
                .panels()
                .iter()
                .map(|panel| {
                    let owner = panel.owner.as_str();
                    let keyed =
                        ui.toolbar_buttons().iter().any(|b| b.owner.as_str() == owner && b.spec.id == panel.spec.id);
                    (format!("{owner}/{}", panel.spec.id), panel_controls(&panel.spec, keyed))
                })
                .collect();
            BUILT.set(Built { revision: Some(revision), controls });
        }
    });
    if running.is_none() {
        BUILT.set(Built::default());
        return;
    }
    BUILT.with_borrow(|built| snap.mod_controls.clone_from(&built.controls));
    light_open_keys(snap);
}

/// A panel's controls in order: every tab's widgets, each tab under a heading when there is more than one. The
/// panel is a menu when it holds buttons alone and the mod has a key with its id (`keyed`).
fn panel_controls(spec: &PanelSpec, keyed: bool) -> ModControls {
    let mut widgets = Vec::new();
    let headings = spec.tabs.len() > 1;
    for tab in &spec.tabs {
        if headings {
            widgets.push(ModWidget { kind: "heading".to_owned(), text: tab.title.clone(), ..ModWidget::default() });
        }
        widgets.extend(tab.widgets.iter().map(|w| widget(&spec.id, w)));
    }
    let buttons_alone = spec.tabs.iter().flat_map(|tab| &tab.widgets).all(|w| matches!(w, UiWidget::Button { .. }));
    let menu = keyed && buttons_alone && spec.tabs.iter().any(|tab| !tab.widgets.is_empty());
    ModControls { menu, widgets }
}

/// One widget of the panel `panel` as the HUD draws it.
fn widget(panel: &str, control: &UiWidget) -> ModWidget {
    let action = |id: &str| format!("{panel}/{id}");
    match control {
        UiWidget::Label { text, .. } => {
            ModWidget { kind: "label".to_owned(), text: text.clone(), ..ModWidget::default() }
        }
        UiWidget::Button { id, label } => {
            ModWidget { kind: "button".to_owned(), action: action(id), text: label.clone(), ..ModWidget::default() }
        }
        UiWidget::Toggle { id, label, value } => ModWidget {
            kind: "toggle".to_owned(),
            action: action(id),
            text: label.clone(),
            on: *value,
            ..ModWidget::default()
        },
        UiWidget::Slider { id, label, min, max, step, value } => ModWidget {
            kind: "slider".to_owned(),
            action: action(id),
            text: label.clone(),
            value: *value,
            min: *min,
            max: *max,
            step: *step,
            ..ModWidget::default()
        },
        UiWidget::Separator => ModWidget { kind: "separator".to_owned(), ..ModWidget::default() },
        UiWidget::Row(children) => ModWidget {
            kind: "row".to_owned(),
            children: children.iter().map(|child| widget(panel, child)).collect(),
            ..ModWidget::default()
        },
        UiWidget::Table { columns, rows, .. } => ModWidget {
            kind: "label".to_owned(),
            text: crate::mod_world::table_lines(columns, rows).join("\n"),
            ..ModWidget::default()
        },
        UiWidget::TextInput { .. }
        | UiWidget::Choice { .. }
        | UiWidget::Progress { .. }
        | UiWidget::Icon { .. }
        | UiWidget::Swatch { .. } => {
            let (label, value) = crate::mod_world::readout(control).unwrap_or_default();
            let text = if value.is_empty() { label } else { format!("{label}: {value}") };
            ModWidget { kind: "label".to_owned(), text, ..ModWidget::default() }
        }
    }
}

/// A mod's key is lit while the mod's panel with the key's id is open.
fn light_open_keys(snap: &mut UiStateSnapshot) {
    for key in &mut snap.mod_toolbar {
        let open = snap.mod_panels.iter().any(|p| p.open && p.mod_id == key.mod_id && p.id == key.action);
        key.active |= open;
    }
}

#[cfg(test)]
mod tests {
    use avenue_mod_api::ui::TabSpec;
    use avenue_ui::state::{ModButton, ModPanel};

    use super::*;

    fn panel(id: &str, tabs: Vec<(&str, Vec<UiWidget>)>) -> PanelSpec {
        PanelSpec {
            id: id.to_owned(),
            title: "Desk".to_owned(),
            tabs: tabs
                .into_iter()
                .map(|(title, widgets)| TabSpec { id: title.to_lowercase(), title: title.to_owned(), widgets })
                .collect(),
            width: 320,
            height: 200,
            open: true,
        }
    }

    fn button(id: &str) -> UiWidget {
        UiWidget::Button { id: id.to_owned(), label: id.to_uppercase() }
    }

    /// Every kind of widget keeps its text and state, and each control sends `<panel>/<widget>`, inside rows too.
    #[test]
    fn widgets_carry_their_state_and_action() {
        let spec = panel(
            "desk",
            vec![(
                "Main",
                vec![
                    UiWidget::Row(vec![
                        UiWidget::Label { id: "l".to_owned(), text: "Funds".to_owned() },
                        button("grant"),
                    ]),
                    UiWidget::Separator,
                    UiWidget::Toggle { id: "auto".to_owned(), label: "Auto".to_owned(), value: true },
                    UiWidget::Slider {
                        id: "tax".to_owned(),
                        label: "Tax".to_owned(),
                        min: 0.0,
                        max: 20.0,
                        step: 0.5,
                        value: 9.0,
                    },
                ],
            )],
        );
        let controls = panel_controls(&spec, true);
        assert!(!controls.menu, "a panel with labels and sliders is no menu");
        let kinds: Vec<&str> = controls.widgets.iter().map(|w| w.kind.as_str()).collect();
        assert_eq!(kinds, ["row", "separator", "toggle", "slider"], "one tab: no heading");
        let row = &controls.widgets[0].children;
        assert_eq!((row[0].kind.as_str(), row[0].text.as_str(), row[0].action.as_str()), ("label", "Funds", ""));
        assert_eq!((row[1].action.as_str(), row[1].text.as_str()), ("desk/grant", "GRANT"));
        assert!(controls.widgets[2].on);
        assert_eq!(controls.widgets[2].action, "desk/auto");
        let slider = &controls.widgets[3];
        assert_eq!((slider.value, slider.min, slider.max, slider.step), (9.0, 0.0, 20.0, 0.5));
        assert_eq!(slider.action, "desk/tax");
    }

    /// Several tabs read one after another, each under its title.
    #[test]
    fn tabs_become_headings() {
        let spec = panel("desk", vec![("Money", vec![button("a")]), ("Taxes", vec![button("b")])]);
        let controls = panel_controls(&spec, false);
        let texts: Vec<(&str, &str)> = controls.widgets.iter().map(|w| (w.kind.as_str(), w.text.as_str())).collect();
        assert_eq!(texts, [("heading", "Money"), ("button", "A"), ("heading", "Taxes"), ("button", "B")]);
    }

    /// A menu is a panel of buttons alone that the mod opens from a key of the same id.
    #[test]
    fn a_keyed_panel_of_buttons_is_a_menu() {
        let buttons = panel("tools", vec![("Main", vec![button("a"), button("b")])]);
        assert!(panel_controls(&buttons, true).menu);
        assert!(!panel_controls(&buttons, false).menu, "without a key there is nothing to drop from");
        let mixed = panel("tools", vec![("Main", vec![button("a"), UiWidget::Separator])]);
        assert!(!panel_controls(&mixed, true).menu);
        assert!(!panel_controls(&panel("tools", vec![("Main", Vec::new())]), true).menu, "an empty panel");
    }

    /// A key is lit while its own mod's panel of the same id is open, not another mod's.
    #[test]
    fn keys_light_while_their_panel_is_open() {
        let mut snap = UiStateSnapshot::default();
        let key = |mod_id: &str, action: &str| ModButton {
            mod_id: mod_id.to_owned(),
            action: action.to_owned(),
            ..ModButton::default()
        };
        snap.mod_toolbar = vec![key("ex", "desk"), key("ex", "tools"), key("other", "desk")];
        let open =
            |id: &str, open: bool| ModPanel { mod_id: "ex".to_owned(), id: id.to_owned(), open, ..ModPanel::default() };
        snap.mod_panels = vec![open("desk", true), open("tools", false)];
        light_open_keys(&mut snap);
        let lit: Vec<bool> = snap.mod_toolbar.iter().map(|k| k.active).collect();
        assert_eq!(lit, [true, false, false]);
    }
}
