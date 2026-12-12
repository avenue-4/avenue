//! The built-in region HUD draws what the mods placed on the region view: their buttons on the top strip and the
//! question one of them asks, each wired to the region call that reaches the mod that owns it. With nothing from
//! the mods the region HUD is the vanilla one.

use avenue_ui::call::RegionAction;
use avenue_ui::state::{RegionModButton, RegionModConfirm};
use avenue_ui::{Node, Renderer, ThemeSet, UiAction, UiCall, UiStateSnapshot};

/// Every element of the tree, depth first.
fn elements<'a>(node: &'a Node, out: &mut Vec<&'a avenue_ui::Element>) {
    let Some(element) = node.as_element() else { return };
    out.push(element);
    for child in &element.children {
        elements(child, out);
    }
}

/// The region HUD of the built-in theme over `state`, with no render error.
fn render(state: &UiStateSnapshot) -> Node {
    let themes = ThemeSet::builtin("default");
    let (tree, errors) = Renderer::default().render(&themes, &state.to_value());
    assert_eq!(errors, Vec::new());
    tree
}

/// The region call an element's click makes, if it makes one.
fn region_call(element: &avenue_ui::Element) -> Option<(RegionAction, String)> {
    match element.attr("data-av-on-click").and_then(UiAction::decode) {
        Some(UiAction::Call(UiCall::RegionAct { action, id })) => Some((action, id)),
        _ => None,
    }
}

fn region() -> UiStateSnapshot {
    let mut state = UiStateSnapshot::default();
    state.scene = "region".into();
    state
}

/// Behaviour: each mod button is drawn with its label, greyed out (disabled) when the mod says so, and its click is
/// `region.act('modButton', '<owner>/<id>')`; the question is a dialog with its text whose Yes and No answer
/// `modConfirmYes` / `modConfirmNo` for `<owner>/<id>`. Without mod buttons or a question none of it is drawn. Why:
/// the HUD is the only way the player reaches a mod's region button (Giant City's Mega City button), and a vanilla
/// region must look as before.
#[test]
fn the_region_hud_draws_the_mods_buttons_and_question() {
    let vanilla = render(&region());
    let mut all = Vec::new();
    elements(&vanilla, &mut all);
    assert!(all.iter().all(|e| e.attr("data-mod-button").is_none()), "no mod button without mods");
    assert!(all.iter().all(|e| e.attr("data-dialog") != Some("mod-confirm")), "no question without mods");
    assert!(all.iter().filter_map(|e| region_call(e)).all(|(action, _)| !matches!(
        action,
        RegionAction::ModButton | RegionAction::ModConfirmYes | RegionAction::ModConfirmNo
    )));

    let mut state = region();
    state.region.region_mod_buttons = vec![
        RegionModButton {
            id: "mega_city".into(),
            owner: "giant_city".into(),
            label: "Mega City".into(),
            enabled: true,
        },
        RegionModButton { id: "later".into(), owner: "other".into(), label: "Later".into(), enabled: false },
    ];
    state.region.mod_confirm =
        Some(RegionModConfirm { id: "mega_city_confirm".into(), owner: "giant_city".into(), text: "Sure?".into() });
    let tree = render(&state);
    let mut all = Vec::new();
    elements(&tree, &mut all);
    let buttons: Vec<_> = all.iter().filter(|e| e.attr("data-mod-button").is_some()).collect();
    let drawn: Vec<(Option<&str>, bool, Option<(RegionAction, String)>)> =
        buttons.iter().map(|b| (b.attr("data-mod-button"), b.attr("disabled").is_some(), region_call(b))).collect();
    assert_eq!(
        drawn,
        [
            (Some("giant_city/mega_city"), false, Some((RegionAction::ModButton, "giant_city/mega_city".into()))),
            (Some("other/later"), true, Some((RegionAction::ModButton, "other/later".into()))),
        ]
    );
    let html = tree.to_html();
    assert!(html.contains("Mega City") && html.contains("Later"), "the labels are drawn: {html}");
    let dialog = all.iter().find(|e| e.attr("data-dialog") == Some("mod-confirm")).expect("the question is drawn");
    let mut inside = Vec::new();
    for child in &dialog.children {
        elements(child, &mut inside);
    }
    let answers: Vec<(RegionAction, String)> = inside.iter().filter_map(|e| region_call(e)).collect();
    assert_eq!(
        answers,
        [
            (RegionAction::ModConfirmNo, "giant_city/mega_city_confirm".into()),
            (RegionAction::ModConfirmYes, "giant_city/mega_city_confirm".into()),
        ]
    );
    assert!(Node::Element((*dialog).clone()).to_html().contains("Sure?"), "the question's text is drawn");
}
