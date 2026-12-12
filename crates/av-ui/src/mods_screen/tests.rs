//! The Mods screen's model on a real `Mods` runtime (folders in a temp dir), and its generated script
//! run through the UI script service on the script layer's window tree.

use std::path::Path;

use av_mods::{
    ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, Widget, WorldView, run_inline,
};
use avenue_mod_api::{API, Date, Hooks, Money, NativeMod, ObjRef, Registrar, SettingValue};
use script::ui::service::UIScriptService;
use script::ui::win::WinTree;

use super::layout::{self, action_for};
use super::model::*;

/// The manifest of the example mod, as `examples/mods/monthly_report/mod.toml` declares it for a native mod.
const MONTHLY: &str = "id = \"monthly_report\"\nname = \"Monthly Report\"\nversion = \"0.1.0\"\nauthors = [\"sc4port\"]\ndescription = \"Writes one line to the log for each simulated month.\"\napi = \"1.0\"\nkind = \"native\"\n[native]\nbuild = \"test\"\n";
const PLAIN: &str = "id = \"better_roads\"\nname = \"Better Roads\"\nversion = \"1.2.0\"\nauthors = [\"A\"]\ndescription = \"New road textures.\"\napi = \"1.0\"\nkind = \"native\"\n[native]\nbuild = \"test\"\n";

/// A mod with no settings and no hook.
struct Plain;

impl Hooks for Plain {
    fn register(&self, _r: &mut dyn Registrar) {}
}

fn plain() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Plain) } }
}

/// A world with nothing in it: the screen's edits only need one to hand to `settings_changed`.
struct NoWorld;

impl WorldView for NoWorld {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(0)
    }
    fn residential_population(&self) -> u32 {
        0
    }
    fn city_cells(&self) -> (u32, u32) {
        (0, 0)
    }
    fn zone_at(&self, _cell: avenue_mod_api::CellXZ) -> Option<avenue_mod_api::ZoneType> {
        None
    }
    fn saved_id(&self, _object: ObjRef) -> Option<u64> {
        None
    }
}

fn paths(dir: &Path) -> ModPaths {
    ModPaths { mods_dir: dir.join("Mods"), settings_dir: dir.join("Settings") }
}

fn linked() -> Vec<Linked> {
    vec![
        Linked { manifest: MONTHLY, entry: monthly_report::mod_entry, locales: &[] },
        Linked { manifest: PLAIN, entry: plain, locales: &[] },
    ]
}

fn load(paths: Option<ModPaths>, linked: Vec<Linked>) -> Mods {
    Mods::load(LoadOptions {
        paths,
        linked,
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

/// A start with the mods in `on` enabled and trusted (what a previous run's screen saved).
fn boot_with(dir: &Path, on: &[&str]) -> Mods {
    let paths = paths(dir);
    std::fs::create_dir_all(&paths.mods_dir).unwrap();
    std::fs::create_dir_all(&paths.settings_dir).unwrap();
    let mut choices = Choices::default();
    for id in on {
        choices.set_enabled(ModId::new(*id).unwrap(), true);
        choices.set_trusted(format!("{id}@0.1.0"), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).unwrap();
    load(Some(paths), linked())
}

fn boot(dir: &Path) -> Mods {
    boot_with(dir, &[])
}

/// One action on the model, with no world and the commands thrown away.
fn act(m: &mut ScreenModel, mods: &mut Mods, a: Action) -> Outcome {
    m.apply(mods, &NoWorld, &mut Vec::new(), a)
}

/// Behaviour: every mod found is listed, off by default, with the folder under the title.
/// Why: choices.toml has no entry for a mod the player never turned on, and the original-port rule
/// is that every mod is off by default (docs/ARCHITECTURE.md, "Mods").
#[test]
fn the_list_shows_every_mod_off_by_default_with_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let mods = boot(dir.path());
    let v = ScreenModel::new().view(&mods);
    assert_eq!(v.title, "Mods");
    assert!(v.subtitle.contains("Mods"), "{}", v.subtitle);
    let ids: Vec<_> = v.rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["monthly_report", "better_roads"], "linked mods in list order");
    assert!(v.rows.iter().all(|r| !r.enabled && r.tag == "Off" && r.problem.is_none()));
    assert_eq!(v.rows[0].headline(), "Monthly Report  v0.1.0  [Off]");
    assert_eq!(v.rows[0].detail(), "Writes one line to the log for each simulated month.");
    assert_eq!(v.rows[1].byline, "Native mod by A");
    assert_eq!(v.warning, None);
    assert!(!v.restart_notice);
}

/// The Enabled and Trusted checkboxes only stage a choice: Cancel discards it, and Accept saves it, with the new set taking effect at the next start.
/// The dialog follows the convention of the game's options dialogs: Accept applies and closes, Cancel only closes. `Mods::set_enabled` and `Mods::set_trusted` write choices.toml, and the running set only changes at load.
#[test]
fn checkboxes_are_staged_cancel_drops_them_and_accept_saves_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut mods = boot(dir.path());
    let mut m = ScreenModel::new();
    assert_eq!(act(&mut m, &mut mods, Action::ToggleTrust(0)), Outcome::Redraw);
    assert_eq!(act(&mut m, &mut mods, Action::ToggleMod(0)), Outcome::Redraw);
    let v = m.view(&mods);
    assert!(v.rows[0].enabled && v.rows[0].trusted && v.rows[0].tag == "Off");
    assert!(v.restart_notice);
    assert!(!mods.needs_restart(), "nothing saved yet");
    // Cancel: nothing was saved.
    assert_eq!(act(&mut m, &mut mods, Action::Close), Outcome::Close);
    assert!(!mods.needs_restart());
    assert_eq!(load(Some(paths(dir.path())), linked()).load_order(), [] as [ModId; 0]);
    // A second toggle undoes the first one (the staged value equals the saved one).
    let mut m = ScreenModel::new();
    act(&mut m, &mut mods, Action::ToggleMod(0));
    act(&mut m, &mut mods, Action::ToggleMod(0));
    assert!(!m.view(&mods).restart_notice);
    // Accept: saved, applied at the next start.
    act(&mut m, &mut mods, Action::ToggleTrust(0));
    act(&mut m, &mut mods, Action::ToggleMod(0));
    assert_eq!(act(&mut m, &mut mods, Action::Accept), Outcome::Close);
    assert!(mods.needs_restart());
    let next = load(Some(paths(dir.path())), linked());
    assert_eq!(next.load_order().iter().map(ModId::as_str).collect::<Vec<_>>(), ["monthly_report"]);
    let v = ScreenModel::new().view(&next);
    assert!(v.rows[0].enabled && v.rows[0].trusted && v.rows[0].tag == "Active");
    assert_eq!(v.rows[0].headline(), "Monthly Report  v0.1.0  [Active]");
}

/// Behaviour: a settings page shows the schema's defaults, each control edits its value, the edit
/// is saved to the mod's settings file, and "Defaults" restores the schema's values.
/// Why: `Mods::edit_setting` / `reset_settings` (av_mods screen.rs) check, save and then hand the
/// value to the mod through `settings_changed`.
#[test]
fn settings_page_defaults_edits_and_saving() {
    let dir = tempfile::tempdir().unwrap();
    let mut mods = boot_with(dir.path(), &["monthly_report"]);
    let mut m = ScreenModel::new();
    act(&mut m, &mut mods, Action::OpenSettings(0));
    let v = m.view(&mods);
    assert!(v.is_settings);
    let labels: Vec<_> = v.settings.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(labels, ["Log each month", "Every N months", "Line style", "Line prefix"]);
    let values: Vec<_> = v.settings.iter().map(|s| s.value.as_str()).collect();
    assert_eq!(values, ["on", "1", "short", "Month"], "the schema's defaults");
    assert_eq!(v.settings[1].widget, Widget::Slider { min: 1.0, max: 12.0, step: 1.0 });
    act(&mut m, &mut mods, Action::Toggle(0));
    act(&mut m, &mut mods, Action::Step(1, 1));
    act(&mut m, &mut mods, Action::Step(1, 1));
    act(&mut m, &mut mods, Action::Step(2, 1));
    act(&mut m, &mut mods, Action::SetText(3, "Mes".into()));
    let values: Vec<_> = m.view(&mods).settings.iter().map(|s| s.value.clone()).collect();
    assert_eq!(values, ["off", "3", "long", "Mes"]);
    // Saved to the mod's settings file: a new boot reads them.
    let again = boot_with(dir.path(), &["monthly_report"]);
    let page = again.settings_page("monthly_report").unwrap();
    assert_eq!(page.controls[1].value, SettingValue::Int(3));
    assert_eq!(page.controls[3].value, SettingValue::Text("Mes".into()));
    // Bounds: the slider stops at its max, and down from 1 stays at 1.
    for _ in 0..20 {
        act(&mut m, &mut mods, Action::Step(1, 1));
    }
    assert_eq!(m.view(&mods).settings[1].value, "12");
    act(&mut m, &mut mods, Action::Defaults);
    let v = m.view(&mods);
    assert_eq!(v.settings.iter().map(|s| s.value.as_str()).collect::<Vec<_>>(), ["on", "1", "short", "Month"]);
    assert!(v.messages.iter().any(|s| s == "Defaults restored."));
    act(&mut m, &mut mods, Action::Step(1, -1));
    assert_eq!(m.view(&mods).settings[1].value, "1");
    // A wrong control kind is a message, never a panic.
    act(&mut m, &mut mods, Action::Cycle(0));
    assert_eq!(m.view(&mods).messages.len(), 1);
    act(&mut m, &mut mods, Action::Back);
    assert!(!m.view(&mods).is_settings);
    assert_eq!(act(&mut m, &mut mods, Action::Close), Outcome::Close);
}

/// Behaviour: the list pages by `ROWS_PER_PAGE`, never past the last page, and a manifest that
/// does not parse is reported on the screen.
/// Why: the list is `Mods::rows`; boot problems are `Mods::problems`.
#[test]
fn paging_and_broken_mods_are_shown() {
    let dir = tempfile::tempdir().unwrap();
    let mut list = linked();
    for i in 0..8 {
        let manifest = format!(
            "id = \"m{i}\"\nname = \"M{i}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n[native]\nbuild = \"test\"\n"
        );
        list.push(Linked { manifest: Box::leak(manifest.into_boxed_str()), entry: plain, locales: &[] });
    }
    list.push(Linked { manifest: "id = \"Bad Id\"", entry: plain, locales: &[] });
    let mut mods = load(Some(paths(dir.path())), list);
    let mut m = ScreenModel::new();
    let v = m.view(&mods);
    assert_eq!(v.rows.len(), ROWS_PER_PAGE);
    assert!(v.has_next && !v.has_prev);
    assert_eq!(v.warning.as_deref(), Some("1 mod could not be loaded."), "the broken manifest is summed up");
    assert!(v.messages.is_empty(), "no raw problem text in the list");
    act(&mut m, &mut mods, Action::NextPage);
    let v = m.view(&mods);
    assert_eq!(v.rows.len(), 10 - ROWS_PER_PAGE);
    assert!(v.has_prev && v.has_next && v.problems.is_empty(), "the broken manifest's line is after the mods");
    act(&mut m, &mut mods, Action::NextPage);
    let v = m.view(&mods);
    assert!(v.rows.is_empty() && v.problems.len() == 1 && !v.has_next, "{v:?}");
    act(&mut m, &mut mods, Action::NextPage);
    assert_eq!(m.view(&mods).problems.len(), 1, "no page past the last");
    act(&mut m, &mut mods, Action::PrevPage);
    act(&mut m, &mut mods, Action::PrevPage);
    assert!(!m.view(&mods).has_prev);
}

/// Behaviour: the list shows, after the mods, one line for each thing that did not load and has no row: a folder
/// that is not a package, a manifest that does not parse, and, under the wasm-only profile, each native mod the
/// profile left out (with its own name and version). Each line gives the reason, not only the count, and has no
/// checkbox. Under the compatibility profile the native mod is a normal row and is not listed again.
/// Why: Avenue-only; a player must see on the Mods screen which package did not load and why, not find it missing.
#[test]
fn each_problem_is_listed_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("Mods").join("a folder")).unwrap();
    let list = || {
        vec![
            Linked { manifest: PLAIN, entry: plain, locales: &[] },
            Linked { manifest: "id = \"Bad Id\"", entry: plain, locales: &[] },
        ]
    };
    let m = ScreenModel::new();

    let mods = load(Some(paths(dir.path())), list());
    let v = m.view(&mods);
    let ids: Vec<&str> = v.rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["better_roads"]);
    let names: Vec<&str> = v.problems.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names.len(), 2, "{:?}", v.problems);
    assert!(names.contains(&"a folder") && names.contains(&"a linked mod"), "{names:?}");
    let folder = v.problems.iter().find(|p| p.name == "a folder").unwrap();
    assert!(folder.reason.contains("a mod is a .citymod file") && !folder.reason.contains("Mods"), "{folder:?}");
    let manifest = v.problems.iter().find(|p| p.name == "a linked mod").unwrap();
    assert!(manifest.reason.contains("Bad Id") && manifest.version.is_empty(), "{manifest:?}");
    assert_eq!(v.warning.as_deref(), Some("1 non-package item ignored in the mods folder; 1 mod could not be loaded."));

    let refused = av_mods::with_profile(av_mods::ModsProfile::WasmOnly, || load(Some(paths(dir.path())), list()));
    let v = m.view(&refused);
    assert!(v.rows.is_empty(), "{:?}", v.rows);
    assert_eq!(v.problems.len(), 3, "{:?}", v.problems);
    let roads = v.problems.iter().find(|p| p.name == "Better Roads").expect("the left-out native mod is listed");
    assert_eq!(roads.version, "v1.2.0");
    assert!(roads.reason.contains("wasm-only"), "the reason names the profile: {}", roads.reason);
    assert!(!roads.reason.starts_with("better_roads:"), "the id prefix is the headline's job: {}", roads.reason);
    assert_eq!(roads.headline(), "Better Roads  v1.2.0  [Not loaded]");

    // Drawn: each line's headline and the start of its reason, and no checkbox for any of them.
    let ws = windows_of(&layout::script_sized(&v, 478, 354));
    let captions: Vec<String> = ws.iter().filter_map(|w| w.caption.clone()).collect();
    for p in &v.problems {
        assert!(captions.contains(&p.headline()), "{} is drawn: {captions:?}", p.headline());
        let start: String = p.reason.chars().take(12).collect();
        assert!(captions.iter().any(|c| c.starts_with(&start)), "{start} is drawn: {captions:?}");
    }
    let toggles = ws.iter().filter(|w| matches!(action_for(w.id, |_| None), Some(Action::ToggleMod(_)))).count();
    assert_eq!(toggles, 0, "a line that did not load has no checkbox");
    assert!(ws.iter().all(|w| area(w)[3] <= 354), "everything inside the retail content area");
    // The generated panel (no retail frame) is tall enough for the lines: no two texts overlap.
    let ws = windows_of(&layout::script(&v));
    let texts: Vec<_> = ws.iter().filter(|w| w.caption.is_some() && w.clsid != GZWIN_BTN).map(area).collect();
    for (i, a) in texts.iter().enumerate() {
        for b in &texts[i + 1..] {
            let apart = a[3] <= b[1] || b[3] <= a[1] || a[2] <= b[0] || b[2] <= a[0];
            assert!(apart, "{a:?} overlaps {b:?}");
        }
    }
}

/// Behaviour: with no user folder the screen says so, the Enabled and Trusted boxes do not change (each
/// click becomes a message), and Accept saves nothing.
/// Why: `Mods::set_enabled` / `set_trusted` need the settings folder (`ModError::NoUserFolder`), so a staged
/// choice could never be saved.
#[test]
fn without_a_user_folder_the_screen_says_so_and_nothing_saves() {
    let mut mods = load(None, linked());
    let mut m = ScreenModel::new();
    assert!(m.view(&mods).subtitle.contains("No user folder"));
    let before = m.view(&mods).rows[0].clone();
    act(&mut m, &mut mods, Action::ToggleMod(0));
    let v = m.view(&mods);
    assert_eq!(v.rows[0].enabled, before.enabled, "nothing staged");
    assert_ne!(v.messages, [] as [std::string::String; 0]);
    act(&mut m, &mut mods, Action::ToggleTrust(0));
    let v = m.view(&mods);
    assert_eq!(v.rows[0].trusted, before.trusted, "nothing staged");
    assert_ne!(v.messages, [] as [std::string::String; 0]);
    act(&mut m, &mut mods, Action::Accept);
    assert_eq!(mods.rows()[0].enabled, before.enabled, "Accept saved nothing");
    assert_eq!(mods.rows()[0].trusted, before.trusted);
}

/// Behaviour: a step moves a slider by its step and stops at its bounds; other widgets take none.
/// Why: `Widget::Slider` carries min, max and step (av_mods settings page).
#[test]
fn steps_follow_the_widget() {
    let c = |widget, value| av_mods::Control {
        key: "k".into(),
        label: "k".into(),
        widget,
        value,
        default: SettingValue::Int(0),
    };
    let fine = c(Widget::Slider { min: 0.0, max: 1.0, step: 0.1 }, SettingValue::Float(0.3));
    assert_eq!(stepped(&fine, 1), Some(SettingValue::Float(0.4)));
    let whole = c(Widget::Slider { min: 0.0, max: 5.0, step: 1.0 }, SettingValue::Int(0));
    assert_eq!(stepped(&whole, -1), Some(SettingValue::Int(0)));
    assert_eq!(stepped(&whole, 1), Some(SettingValue::Int(1)));
    assert_eq!(stepped(&c(Widget::Checkbox, SettingValue::Bool(true)), 1), None);
    // A choice moves to the next or previous option and wraps around.
    let choice = c(Widget::Dropdown { options: vec!["a".into(), "b".into(), "c".into()] }, SettingValue::Int(0));
    assert_eq!(stepped(&choice, -1), Some(SettingValue::Int(2)));
    assert_eq!(stepped(&choice, 1), Some(SettingValue::Int(1)));
}

/// The `WinBtn` word of the script vocabulary (0x22ecfc47).
const GZWIN_BTN: u32 = 0x22ec_fc47;

fn build(text: &str) -> (WinTree, script::ui::ScriptableControlSet) {
    let mut host = WinTree::with_legacy_classes();
    let mut svc = UIScriptService::new();
    svc.init();
    let set = svc.execute_script_string(&mut host, text).expect("the generated script parses");
    (host, set)
}

#[test]
fn the_generated_script_builds_one_panel_with_a_control_per_action() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = boot_with(dir.path(), &["monthly_report"]);
    let mut m = ScreenModel::new();
    for page in 0..2 {
        let v = m.view(&host);
        let text = layout::script(&v);
        let (tree, set) = build(&text);
        assert_eq!(tree.roots.len(), 1, "one panel");
        let root = tree.win(set.windows().next().flatten().unwrap()).clone();
        assert_eq!(root.id, layout::PANEL);
        assert_eq!(root.area, Some([0, 0, layout::WIDTH, layout::height(&v)]));
        // Every button decodes to an action, and every action's control is there.
        let buttons: Vec<_> =
            tree.walk().into_iter().map(|(_, w)| tree.win(w).clone()).filter(|w| w.clsid == GZWIN_BTN).collect();
        assert_ne!(buttons, [] as [script::ui::WinDesc; 0]);
        for b in &buttons {
            assert!(action_for(b.id, |_| Some(String::new())).is_some(), "{:#x} {:?}", b.id, b.caption);
            assert!(b.caption.is_some());
        }
        let has = |a: Action| buttons.iter().any(|b| action_for(b.id, |_| Some(String::new())) == Some(a.clone()));
        if page == 0 {
            assert!(has(Action::Accept) && has(Action::Close) && has(Action::ToggleTrust(1)));
            assert!(has(Action::ToggleMod(0)) && has(Action::ToggleMod(1)) && has(Action::OpenSettings(0)));
            assert!(!has(Action::OpenSettings(1)), "a mod without settings has no Options button");
            act(&mut m, &mut host, Action::OpenSettings(0));
        } else {
            assert!(
                has(Action::Toggle(0))
                    && has(Action::Step(1, -1))
                    && has(Action::Step(1, 1))
                    && has(Action::Step(2, -1))
                    && has(Action::Step(2, 1))
            );
            assert!(has(Action::SetText(3, String::new())) && has(Action::Back) && has(Action::Defaults));
            let field = tree
                .walk()
                .into_iter()
                .map(|(_, w)| tree.win(w).clone())
                .find(|w| w.id == layout::text_field_id(3))
                .expect("text field");
            assert_eq!(field.caption.as_deref(), Some("Month"));
        }
    }
}

/// The `WinFlatRect` word of the script vocabulary (0xc2afa76e).
const GZWIN_FLAT_RECT: u32 = 0xc2af_a76e;

/// Every window a script built, in script order (the panel first).
fn windows_of(text: &str) -> Vec<script::ui::WinDesc> {
    let (tree, _set) = build(text);
    tree.walk().into_iter().map(|(_, w)| tree.win(w).clone()).collect()
}

fn area(w: &script::ui::WinDesc) -> [i32; 4] {
    w.area.expect("every control has an area")
}

fn by_action<'a>(ws: &'a [script::ui::WinDesc], a: &Action) -> &'a script::ui::WinDesc {
    ws.iter()
        .find(|w| w.clsid == GZWIN_BTN && action_for(w.id, |_| Some(String::new())).as_ref() == Some(a))
        .unwrap_or_else(|| panic!("no control for {a:?}"))
}

/// Behaviour: a mod's On and Trust checkboxes and its Options button sit on the row's own line, right of
/// the name and description, vertically centred in the row; the Options button is a compact retail button.
/// Why: Play Options (script 0x0a7df315) puts each option's checkbox on its label's line (0x4a7f19f6 at
/// (279,108) beside "Expanded Tooltips" at (0,105)); nothing is stacked under the checkboxes.
#[test]
fn row_controls_share_the_row_line() {
    let dir = tempfile::tempdir().unwrap();
    let mods = boot_with(dir.path(), &["monthly_report"]);
    let v = ScreenModel::new().view(&mods);
    let ws = windows_of(&layout::script_sized(&v, 478, 354));
    let name = ws.iter().find(|w| w.caption.as_deref() == Some("Monthly Report  v0.1.0  [Active]")).expect("headline");
    let desc = ws
        .iter()
        .find(|w| w.caption.as_deref() == Some("Writes one line to the log for each simulated month."))
        .expect("the description is whole");
    let on = area(by_action(&ws, &Action::ToggleMod(0)));
    let trust = area(by_action(&ws, &Action::ToggleTrust(0)));
    let options = area(by_action(&ws, &Action::OpenSettings(0)));
    let (row_top, row_bottom) = (area(name)[1] - 5, area(desc)[3]);
    for c in [on, trust, options] {
        assert!(c[1] >= row_top && c[3] <= row_bottom + 5, "{c:?} is inside the row {row_top}..{row_bottom}");
        assert!(c[0] >= area(name)[2] && c[0] >= area(desc)[2], "{c:?} is right of the texts");
    }
    assert_eq!((on[2] - on[0], on[3] - on[1]), (16, 16), "the Play Options checkbox");
    assert_eq!(on[1], trust[1], "both checkboxes on one line");
    assert!(on[0] < trust[0] && trust[2] < options[0], "On, Trust, Options from left to right");
    assert_eq!(options[3] - options[1], 26, "a compact button");
    let centre = |a: [i32; 4]| (a[1] + a[3]) / 2;
    assert!((centre(on) - centre(options)).abs() <= 1, "the button is centred on the checkboxes' line");
    assert_eq!(by_action(&ws, &Action::OpenSettings(0)).caption.as_deref(), Some("Options"));
    // The column headers sit over their checkbox columns.
    for (label, c) in [("On", on), ("Trust", trust)] {
        let h = area(ws.iter().find(|w| w.caption.as_deref() == Some(label)).expect(label));
        assert!(h[0] <= c[0] && c[2] <= h[2] && h[3] <= c[1], "{label} header over {c:?}");
    }
}

/// Behaviour: a 1-pixel rule in Play Options' divider colour runs under the column headers and over the
/// footer, and a fainter one separates two mods; the footer sits under the last row.
/// Why: Play Options' divider 0xea7e0475 (script 0x0a7df315) is a 1-pixel `WinFlatRect` at (7,137)-(366,138)
/// with `fillcolor=(63,73,103)`.
#[test]
fn rules_separate_header_rows_and_footer() {
    let dir = tempfile::tempdir().unwrap();
    let mods = boot(dir.path());
    let v = ScreenModel::new().view(&mods);
    let ws = windows_of(&layout::script_sized(&v, 478, 354));
    let rules: Vec<_> = ws.iter().filter(|w| w.clsid == GZWIN_FLAT_RECT && area(w)[3] - area(w)[1] == 1).collect();
    let strong: Vec<_> = rules.iter().filter(|w| w.fill_color == Some((63, 73, 103))).collect();
    assert_eq!(strong.len(), 2, "under the headers and over the footer");
    assert_eq!(rules.len() - strong.len(), v.rows.len() - 1, "one faint rule between two rows");
    let header = ws.iter().find(|w| w.caption.as_deref() == Some("Mod")).unwrap();
    assert!(area(strong[0])[1] >= area(header)[3], "the first rule is under the headers");
    let last = ws.iter().filter(|w| w.clsid == GZWIN_BTN).map(|w| area(w)[3]).max().unwrap();
    assert!(area(strong[1])[1] >= last, "the footer rule is under every row control");
    assert!(ws.iter().all(|w| area(w)[3] <= 354), "everything inside the retail content area");
}

/// Behaviour: inside the retail frame the list draws no Accept / Cancel of its own; the footer has the folder
/// line, Previous / Next only with more than one page, the restart notice and one summary line for the boot
/// problems, all inside the content area even on a full page with every notice.
/// Why: the frame's own Accept and Cancel (Graphic Options' 0xea57da59 / 0x6a57da48) close the dialog.
#[test]
fn the_footer_is_compact_and_fits_a_full_page() {
    let dir = tempfile::tempdir().unwrap();
    let mut list = linked();
    for i in 0..8 {
        let manifest = format!(
            "id = \"m{i}\"\nname = \"M{i}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n[native]\nbuild = \"test\"\n"
        );
        list.push(Linked { manifest: Box::leak(manifest.into_boxed_str()), entry: plain, locales: &[] });
    }
    list.push(Linked { manifest: "id = \"Bad Id\"", entry: plain, locales: &[] });
    std::fs::create_dir_all(dir.path().join("Mods").join("a folder")).unwrap();
    let mut mods = load(Some(paths(dir.path())), list);
    let mut m = ScreenModel::new();
    act(&mut m, &mut mods, Action::ToggleMod(0));
    act(&mut m, &mut mods, Action::ToggleMod(99));
    let v = m.view(&mods);
    assert!(v.restart_notice && v.has_next && v.messages.len() == 1);
    let warning = v.warning.clone().expect("a summary");
    assert!(warning.contains("1 mod could not be loaded"), "{warning}");
    let ws = windows_of(&layout::script_sized(&v, 478, 354));
    let captions: Vec<_> = ws.iter().filter_map(|w| w.caption.clone()).collect();
    assert!(!captions.iter().any(|c| c == "Accept" || c == "Cancel"), "the frame's own buttons are used");
    assert!(captions.iter().any(|c| c == "Next") && !captions.iter().any(|c| c == "Previous"));
    assert!(captions.iter().any(|c| c.starts_with("Restart the game")));
    assert_eq!(captions.iter().filter(|c| **c == warning).count(), 1, "one line for every problem");
    assert!(ws.iter().all(|w| area(w)[3] <= 354), "everything inside the retail content area");
    // No two texts overlap.
    let texts: Vec<_> = ws.iter().filter(|w| w.caption.is_some() && w.clsid != GZWIN_BTN).map(area).collect();
    for (i, a) in texts.iter().enumerate() {
        for b in &texts[i + 1..] {
            let apart = a[3] <= b[1] || b[3] <= a[1] || a[2] <= b[0] || b[2] <= a[0];
            assert!(apart, "{a:?} overlaps {b:?}");
        }
    }
    // One page only: no paging buttons.
    let one = windows_of(&layout::script_sized(&ScreenModel::new().view(&boot(dir.path())), 478, 354));
    assert!(!one.iter().any(|w| matches!(w.caption.as_deref(), Some("Next" | "Previous"))));
}

/// Behaviour: a settings page is a label / control form: a Play Options checkbox for a switch, `-` value `+`
/// for a number, `<` value `>` for a choice (the value shown between the buttons), a framed white text box
/// with Apply for a text, and "Reset Defaults" / "Back to Mods" on the bottom row; no "Next" button.
/// Why: the Play Options layout (labels at x 0, checkboxes at x 279 of script 0x0a7df315); the edits are saved
/// at once (`Mods::edit_setting`), so the page needs no Accept.
#[test]
fn the_settings_page_is_a_clean_form() {
    let dir = tempfile::tempdir().unwrap();
    let mut mods = boot_with(dir.path(), &["monthly_report"]);
    let mut m = ScreenModel::new();
    act(&mut m, &mut mods, Action::OpenSettings(0));
    let v = m.view(&mods);
    assert_eq!(v.title, "Monthly Report Settings");
    assert_eq!(v.subtitle, "Changes apply immediately.");
    let ws = windows_of(&layout::script_sized(&v, 478, 390));
    let caption = |a: Action| by_action(&ws, &a).caption.clone().unwrap();
    assert_eq!((caption(Action::Step(1, -1)), caption(Action::Step(1, 1))), ("-".into(), "+".into()));
    assert_eq!((caption(Action::Step(2, -1)), caption(Action::Step(2, 1))), ("<".into(), ">".into()));
    let (down, up) = (area(by_action(&ws, &Action::Step(2, -1))), area(by_action(&ws, &Action::Step(2, 1))));
    let value = ws.iter().find(|w| w.caption.as_deref() == Some("short")).expect("the choice's value");
    assert!(down[2] <= area(value)[0] && area(value)[2] <= up[0], "the value between its buttons");
    assert_eq!(up[2], area(by_action(&ws, &Action::Toggle(0)))[2], "controls flush with the right margin");
    assert!(!ws.iter().any(|w| w.caption.as_deref() == Some("Next")));
    // The text box: a framed white rectangle around the line input, and Apply beside it.
    let field = area(ws.iter().find(|w| w.id == layout::text_field_id(3)).unwrap());
    let frame = ws
        .iter()
        .find(|w| {
            let a = area(w);
            w.clsid == GZWIN_FLAT_RECT && a[0] < field[0] && a[1] < field[1] && a[2] > field[2] && a[3] > field[3]
        })
        .expect("a frame around the text box");
    assert_eq!(frame.fill_color, Some((255, 255, 255)));
    assert_eq!(caption(Action::SetText(3, String::new())), "Apply");
    let back = area(by_action(&ws, &Action::Back));
    let defaults = area(by_action(&ws, &Action::Defaults));
    assert_eq!((caption(Action::Back), caption(Action::Defaults)), ("Back to Mods".into(), "Reset Defaults".into()));
    assert_eq!((back[3], defaults[3]), (390, 390), "on the bottom row");
    assert!(defaults[2] < back[0]);
    let lowest_setting = ws
        .iter()
        .filter(|w| {
            action_for(w.id, |_| Some(String::new())).is_some_and(|a| a != Action::Back && a != Action::Defaults)
        })
        .map(|w| area(w)[3])
        .max()
        .unwrap();
    assert!(lowest_setting < back[1], "the form ends above the page buttons");
}

#[test]
fn ids_outside_the_screen_or_without_text_are_no_action() {
    assert_eq!(action_for(0x1234, |_| None), None);
    assert_eq!(action_for(layout::PANEL, |_| None), None);
    let set_text = layout::BASE | 0x9 << 12 | 2;
    assert_eq!(action_for(set_text, |_| None), None, "no line input: nothing");
    assert_eq!(
        action_for(set_text, |id| (id == layout::text_field_id(2)).then(|| "x".into())),
        Some(Action::SetText(2, "x".into()))
    );
}

#[test]
fn captions_cannot_break_the_script() {
    assert_eq!(layout::caption("a \"b\" <c>\nd"), "a 'b' <c> d");
    // `<` and `>` inside a quoted caption are plain text to the tokenizer.
    let (tree, _) = build(&layout::retail_button_script(layout::BASE | 0x7000, [0, 0, 26, 26], ">"));
    let b = tree.win(tree.walk()[0].1).clone();
    assert_eq!(b.caption.as_deref(), Some(">"));
    let long = "x".repeat(200);
    assert_eq!(layout::caption(&long).chars().count(), 96);
}

/// A mod with 15 settings, as `modern_camera` has: switches at rows 0 and 14, choices at rows 3 and 12, numbers
/// elsewhere.
const LONG: &str = "id = \"long_page\"\nname = \"Long Page\"\nversion = \"0.1.0\"\nauthors = [\"A\"]\ndescription = \"Fifteen settings.\"\napi = \"1.0\"\nkind = \"native\"\n[native]\nbuild = \"test\"\n";
const LONG_KEYS: [&str; 15] =
    ["s00", "s01", "s02", "s03", "s04", "s05", "s06", "s07", "s08", "s09", "s10", "s11", "s12", "s13", "s14"];
const LONG_LABELS: [&str; 15] = [
    "Setting 0",
    "Setting 1",
    "Setting 2",
    "Setting 3",
    "Setting 4",
    "Setting 5",
    "Setting 6",
    "Setting 7",
    "Setting 8",
    "Setting 9",
    "Setting 10",
    "Setting 11",
    "Setting 12",
    "Setting 13",
    "Setting 14",
];

struct Long;

impl Hooks for Long {
    fn register(&self, r: &mut dyn Registrar) {
        use avenue_mod_api::{SettingKind, SettingSpec};
        for (i, (key, label)) in LONG_KEYS.iter().zip(LONG_LABELS).enumerate() {
            let kind = match i {
                0 | 14 => SettingKind::Bool { default: true },
                3 | 12 => SettingKind::Choice { default: 0, options: &["a", "b", "c"] },
                _ => SettingKind::Int { default: 1, min: 0, max: 9 },
            };
            r.setting(SettingSpec { key, label, kind });
        }
    }
}

fn long_mod() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Long) } }
}

/// The long mod booted on and trusted, its settings page open (row 0 of the list).
fn long_page(dir: &Path) -> (Mods, ScreenModel) {
    let p = paths(dir);
    std::fs::create_dir_all(&p.mods_dir).unwrap();
    std::fs::create_dir_all(&p.settings_dir).unwrap();
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new("long_page").unwrap(), true);
    choices.set_trusted("long_page@0.1.0".to_owned(), true);
    ChoiceStore::in_folder(&p.settings_dir).save(&choices).unwrap();
    let mut mods = load(Some(p), vec![Linked { manifest: LONG, entry: long_mod, locales: &[] }]);
    let mut m = ScreenModel::new();
    act(&mut m, &mut mods, Action::OpenSettings(0));
    assert_eq!(m.view(&mods).settings.len(), 15);
    (mods, m)
}

/// The retail content area a settings page gets (Graphic Options' content plus its button row).
const PAGE_W: i32 = 478;
const PAGE_H: i32 = 390;

/// The view the screen draws: the model told how many rows fit, as `ModsScreenWinProc::redraw` does.
fn fitted(m: &mut ScreenModel, mods: &Mods) -> View {
    let v = m.view(mods);
    m.set_visible_rows(layout::settings_rows_fit(&v, PAGE_H, false));
    m.view(mods)
}

/// The labels of the setting rows a script draws.
fn row_labels(ws: &[script::ui::WinDesc]) -> Vec<String> {
    // The checkboxes carry their label as a hidden caption: only the texts count.
    ws.iter()
        .filter(|w| w.clsid != GZWIN_BTN)
        .filter_map(|w| w.caption.clone())
        .filter(|c| LONG_LABELS.contains(&c.as_str()))
        .collect()
}

/// Behaviour: a settings page with more rows than fit draws only the rows that fit, every one of its windows
/// inside the panel and above "Reset Defaults" / "Back to Mods", with a scroll bar (arrows, track, thumb) and a
/// "1-9 of 15" counter; the hidden rows have no control at all.
/// Why: port-only UI; 15 rows of 34 pixels do not fit the Graphic Options frame (script 0x8a7e052f, content
/// ~478 x 390 with its Accept / Cancel row at y 397..427), and drawing them all spilled over the page buttons.
#[test]
fn a_long_settings_page_draws_only_the_rows_that_fit() {
    let dir = tempfile::tempdir().unwrap();
    let (mods, mut m) = long_page(dir.path());
    let v = fitted(&mut m, &mods);
    assert!(v.visible_rows < 15 && v.visible_rows >= 5, "{} rows fit", v.visible_rows);
    assert_eq!(v.scroll, 0);
    let ws = windows_of(&layout::script_sized(&v, PAGE_W, PAGE_H));
    let back = area(by_action(&ws, &Action::Back));
    let defaults = area(by_action(&ws, &Action::Defaults));
    assert_eq!((back[3], defaults[3]), (PAGE_H, PAGE_H), "the page buttons on the bottom row");
    let top_of_buttons = back[1].min(defaults[1]);
    for w in ws.iter().skip(1) {
        let a = area(w);
        assert!(a[0] >= 0 && a[2] <= PAGE_W && a[1] >= 0 && a[3] <= PAGE_H, "{a:?} {:?} inside the panel", w.caption);
        let is_page_button = [back, defaults].contains(&a);
        assert!(is_page_button || a[3] < top_of_buttons, "{a:?} {:?} above the page buttons", w.caption);
    }
    assert_eq!(row_labels(&ws), LONG_LABELS[..v.visible_rows], "only the first rows");
    assert!(!ws.iter().any(|w| action_for(w.id, |_| Some(String::new())) == Some(Action::Toggle(14))));
    // The scroll bar: both arrows right of every row control, and the counter.
    let up = area(by_action(&ws, &Action::Scroll(-1)));
    let down = area(by_action(&ws, &Action::Scroll(1)));
    assert!(up[3] <= down[1] && up[2] == PAGE_W - 4, "{up:?} over {down:?} at the right margin");
    let toggle0 = area(by_action(&ws, &Action::Toggle(0)));
    assert!(toggle0[2] < up[0], "the rows leave the scroll bar's column");
    let counter = format!("1-{} of 15", v.visible_rows);
    assert!(ws.iter().any(|w| w.caption.as_deref() == Some(counter.as_str())), "{counter}");
    // The checkbox states only name the drawn rows.
    assert_eq!(layout::checkbox_states(&v), [(by_action(&ws, &Action::Toggle(0)).id, true)]);
    // A short page has no scroll bar.
    let dir2 = tempfile::tempdir().unwrap();
    let mut short = boot_with(dir2.path(), &["monthly_report"]);
    let mut sm = ScreenModel::new();
    act(&mut sm, &mut short, Action::OpenSettings(0));
    let sv = fitted(&mut sm, &short);
    let sws = windows_of(&layout::script_sized(&sv, PAGE_W, PAGE_H));
    assert!(!sws.iter().any(|w| matches!(action_for(w.id, |_| None), Some(Action::Scroll(_)))));
}

/// Behaviour: the wheel, the arrow keys' and the scroll bar's `Scroll`, and Page Up / Down's `ScrollPage` move
/// the page's first row, clamped to `0..=15 - visible`; at the end rows 10..14 are drawn, still above the page
/// buttons.
/// Why: port-only UI (see [`a_long_settings_page_draws_only_the_rows_that_fit`]).
#[test]
fn scrolling_reveals_the_last_rows_and_clamps() {
    let dir = tempfile::tempdir().unwrap();
    let (mut mods, mut m) = long_page(dir.path());
    let visible = fitted(&mut m, &mods).visible_rows;
    let max = 15 - visible;
    act(&mut m, &mut mods, action_for(layout::SCROLL_DOWN, |_| None).unwrap());
    assert_eq!(fitted(&mut m, &mods).scroll, 1, "the down arrow: one row");
    act(&mut m, &mut mods, Action::Scroll(-5));
    assert_eq!(fitted(&mut m, &mods).scroll, 0, "clamped at 0");
    act(&mut m, &mut mods, Action::ScrollPage(1));
    assert_eq!(fitted(&mut m, &mods).scroll, visible.min(max), "one screen down");
    for _ in 0..20 {
        act(&mut m, &mut mods, Action::Scroll(1));
    }
    let v = fitted(&mut m, &mods);
    assert_eq!(v.scroll, max, "clamped at max_scroll");
    act(&mut m, &mut mods, Action::Scroll(i32::MAX));
    assert_eq!(fitted(&mut m, &mods).scroll, max);
    let ws = windows_of(&layout::script_sized(&v, PAGE_W, PAGE_H));
    assert_eq!(row_labels(&ws), LONG_LABELS[max..], "the last rows");
    for a in [Action::Toggle(14), Action::Step(12, 1), Action::Step(10, -1)] {
        let c = area(by_action(&ws, &a));
        assert!(c[3] < area(by_action(&ws, &Action::Back))[1] && c[3] <= PAGE_H, "{a:?} at {c:?}");
    }
    assert!(ws.iter().any(|w| w.caption.as_deref() == Some(format!("{}-15 of 15", max + 1).as_str())));
    act(&mut m, &mut mods, Action::ScrollPage(-1));
    assert_eq!(fitted(&mut m, &mods).scroll, max.saturating_sub(visible));
    act(&mut m, &mut mods, Action::Scroll(i32::MIN));
    assert_eq!(fitted(&mut m, &mods).scroll, 0, "Home");
}

/// Behaviour: an edit on a scrolled-to row (switch, number, choice, defaults) keeps the scroll; opening a page
/// and going back to the list start at the top.
/// Why: the screen is redrawn after each action; a page that jumped to the top on every click could not be
/// used past its first rows.
#[test]
fn edits_keep_the_scroll_and_a_new_page_starts_at_the_top() {
    let dir = tempfile::tempdir().unwrap();
    let (mut mods, mut m) = long_page(dir.path());
    let max = 15 - fitted(&mut m, &mods).visible_rows;
    act(&mut m, &mut mods, Action::Scroll(i32::MAX));
    for a in [Action::Toggle(14), Action::Step(13, 1), Action::Step(12, 1), Action::Step(12, -1), Action::Defaults] {
        act(&mut m, &mut mods, a.clone());
        let v = fitted(&mut m, &mods);
        assert_eq!(v.scroll, max, "after {a:?}");
    }
    act(&mut m, &mut mods, Action::Toggle(14));
    assert_eq!(fitted(&mut m, &mods).settings[14].value, "off", "the edit applied");
    act(&mut m, &mut mods, Action::Back);
    assert_eq!(m.view(&mods).scroll, 0);
    act(&mut m, &mut mods, Action::OpenSettings(0));
    assert_eq!(fitted(&mut m, &mods).scroll, 0, "a page opens at its top");
    // On the list, the wheel pages: nothing past the only page.
    act(&mut m, &mut mods, Action::Back);
    act(&mut m, &mut mods, Action::Scroll(1));
    assert_eq!(m.page, Page::List { first: 0 });
}

/// Behaviour: a notice line (the "Defaults restored." answer) takes room from the rows: fewer fit, and the
/// page still ends above its buttons.
#[test]
fn notices_shrink_the_rows_that_fit() {
    let dir = tempfile::tempdir().unwrap();
    let (mut mods, mut m) = long_page(dir.path());
    let before = fitted(&mut m, &mods).visible_rows;
    act(&mut m, &mut mods, Action::Defaults);
    let v = fitted(&mut m, &mods);
    assert_eq!(v.messages.len(), 1);
    assert!(v.visible_rows < before, "{} < {before}", v.visible_rows);
    let ws = windows_of(&layout::script_sized(&v, PAGE_W, PAGE_H));
    let top = area(by_action(&ws, &Action::Back))[1];
    let msg = ws.iter().find(|w| w.caption.as_deref() == Some("Defaults restored.")).expect("the notice");
    assert!(area(msg)[3] < top, "the notice above the page buttons");
}

/// The screen on real `Window` windows (headless window manager and graphic system): built from its
/// script, a click on a button goes through the root's procedure to the model and redraws.
mod windows {
    use std::rc::Rc;

    use av_win::win::WinProcInterface;
    use av_win::{Message, WinRef};

    use super::super::{ModsScreenWinProc, ROOT};
    use super::*;
    use crate::game_preferences::MSG_CONTROL_NOTIFY;

    fn setup() {
        let (_wm, _gs) = av_win::testing::setup(800, 600);
        let font: Rc<dyn av_win::draw::FontInterface> = av_win::testing::MonoFont::new(6, 12);
        av_win::services::wcm().unwrap().set_system_font(av_win::ctrl_mgr::sys::FONT_DEFAULT, Some(font));
    }

    /// The runtime of this thread's site session (what the app installs at boot).
    fn install(mods: Mods) {
        av_mods::site::install(av_mods::site::Session { mods, world: Box::new(NoWorld) });
    }

    fn click(proc_: &dyn WinProcInterface, target: &WinRef, cid: u32) {
        let mut msg = Message::new(3, MSG_CONTROL_NOTIFY, u64::from(cid), 0);
        assert!(proc_.do_win_proc_message(&**target, &mut msg));
    }

    fn captions(w: &WinRef) -> Vec<String> {
        let mut out = vec![w.win().caption_string()];
        for c in w.win().children().iter() {
            if c.is_visible() {
                out.extend(captions(c));
            }
        }
        out
    }

    fn button(root: &WinRef, a: &Action) -> u32 {
        fn ids(w: &WinRef, out: &mut Vec<u32>) {
            for c in w.win().children().iter() {
                if c.is_visible() {
                    out.push(c.get_id());
                    ids(c, out);
                }
            }
        }
        let mut all = Vec::new();
        ids(root, &mut all);
        *all.iter()
            .find(|id| layout::action_for(**id, |_| Some(String::new())) == Some(a.clone()))
            .unwrap_or_else(|| panic!("no {a:?} in {all:x?}"))
    }

    /// Behaviour: the screen builds from its script on real windows; a click on a button goes
    /// through the root's procedure to the model and the screen is redrawn.
    /// Why: the dialog is port-only UI over `WinGen` (docs/ARCHITECTURE.md, "Mods"); the
    /// choice is saved by `Mods::set_enabled`, the typed text by `Mods::edit_setting`.
    #[test]
    fn the_screen_builds_and_its_buttons_act() {
        setup();
        let dir = tempfile::tempdir().unwrap();
        let mut mods = boot_with(dir.path(), &["monthly_report"]);
        mods.set_trusted("monthly_report", true).unwrap();
        install(mods);
        let screen = ModsScreenWinProc::new();
        assert!(screen.show(), "the UI script service built the dialog");
        let root = screen.root.borrow().clone().unwrap();
        assert_eq!(root.get_id(), ROOT);
        let text = captions(&root).join("|");
        assert!(text.contains("Monthly Report  v0.1.0  [Active]"), "{text}");
        assert!(text.contains("|On|") && text.contains("Trust") && text.contains("Options"), "{text}");
        assert!(text.contains("Accept") && text.contains("Cancel"), "{text}");
        assert!(!text.contains("native mod"), "no kind / author noise on a mod with a description: {text}");
        let checked = |a: Action| av_win::controls::utils::get_button_toggle_state(&*root, button(&root, &a));
        assert!(
            checked(Action::ToggleMod(0)) && checked(Action::ToggleTrust(0)),
            "the checkboxes show the saved choice"
        );
        // The checkbox: staged, the row redrawn as off with the restart notice, nothing saved yet.
        click(&*screen, &root, button(&root, &Action::ToggleMod(0)));
        assert!(!av_mods::site::with_mods(|m| m.needs_restart()).unwrap());
        let text = captions(&root).join("|");
        assert!(!checked(Action::ToggleMod(0)) && text.contains("Restart the game"), "{text}");
        click(&*screen, &root, button(&root, &Action::ToggleMod(0)));
        // Settings page, then a text typed in the prefix field and Set.
        click(&*screen, &root, button(&root, &Action::OpenSettings(0)));
        let field = root.get_child_window_from_id_recursive(layout::text_field_id(3)).expect("prefix field");
        {
            use av_win::controls::line_input::WinLineInputInterface;
            av_win::controls::line_input::as_line_input(&*field).unwrap().set_text(Some("Mes"));
        }
        click(&*screen, &root, button(&root, &Action::SetText(3, String::new())));
        let page = av_mods::site::with_mods(|m| m.settings_page("monthly_report").unwrap()).unwrap();
        assert_eq!(page.controls[3].value, SettingValue::Text("Mes".into()));
        click(&*screen, &root, button(&root, &Action::Back));
        click(&*screen, &root, button(&root, &Action::Close));
        assert!(screen.root.borrow().is_none());
        av_mods::site::uninstall();
    }

    /// The window opens with the mods listed. Cancel closes it and saves nothing; Accept saves the staged choices and closes it.
    /// Cancel only ends the dialog, and Accept commits before ending it. Without game data, the frame is the generated panel.
    #[test]
    fn the_window_opens_cancel_closes_it_and_accept_saves() {
        setup();
        let dir = tempfile::tempdir().unwrap();
        install(boot(dir.path()));
        let screen = ModsScreenWinProc::new();
        assert!(screen.show());
        let root = screen.root.borrow().clone().expect("the window is open");
        assert!(root.is_visible());
        click(&*screen, &root, button(&root, &Action::ToggleMod(1)));
        click(&*screen, &root, button(&root, &Action::Close));
        assert!(screen.root.borrow().is_none(), "Cancel closed the window");
        assert!(!av_mods::site::with_mods(|m| m.needs_restart()).unwrap(), "Cancel saved nothing");
        let screen = ModsScreenWinProc::new();
        assert!(screen.show());
        let root = screen.root.borrow().clone().unwrap();
        click(&*screen, &root, button(&root, &Action::ToggleTrust(1)));
        click(&*screen, &root, button(&root, &Action::ToggleMod(1)));
        click(&*screen, &root, button(&root, &Action::Accept));
        assert!(screen.root.borrow().is_none(), "Accept closed the window");
        let (enabled, trusted) = av_mods::site::with_mods(|m| {
            let r = m.rows().into_iter().find(|r| r.id.as_str() == "better_roads").unwrap();
            (r.enabled, r.trusted)
        })
        .unwrap();
        assert!(enabled && trusted, "Accept saved the choices");
        av_mods::site::uninstall();
    }

    /// Behaviour: with a full-screen root holding a nested dialog box (as `VIDEO_WINDOW_INFO` at 2056x1164), the
    /// list is a child of the dialog box, moves with it, and its buttons still reach the screen's procedure.
    /// Why: script 0x8a7e052f: root 0x2a57cb82 is a full-screen overlay, its child 0x2a57cb84 holds Accept, Cancel
    /// and the title and is what is centred and dragged; content parented to the root stayed behind.
    #[test]
    fn the_content_lives_in_the_dialog_box_and_moves_with_it() {
        setup();
        let dir = tempfile::tempdir().unwrap();
        install(boot(dir.path()));
        let script = format!(
            "<LEGACY clsid=GZWinGen iid=IGZWinGen id=0x2a57cb82 area=(0,0,2056,1164) winflag_visible=yes winflag_enabled=yes>\n<CHILDREN>\n\
             <LEGACY clsid=GZWinGen iid=IGZWinGen id=0x2a57cb84 area=(700,200,1195,635) winflag_visible=yes winflag_enabled=yes>\n<CHILDREN>\n\
             <LEGACY clsid=GZWinText iid=IGZWinText id=0xca57da80 area=(15,8,300,30) caption=\"Title\" winflag_visible=yes winflag_enabled=yes>\n\
             <LEGACY clsid=GZWinFlatRect iid=IGZWinFlatRect id=0x0a7e153d area=(9,397,487,427) winflag_visible=yes winflag_enabled=yes>\n<CHILDREN>\n{}\n{}\n</CHILDREN>\n\
             </CHILDREN>\n</CHILDREN>\n",
            layout::retail_button_script(crate::video_preferences::ID_OK, [0, 0, 158, 30], "Accept"),
            layout::retail_button_script(crate::video_preferences::ID_CANCEL, [160, 0, 318, 30], "Cancel"),
        );
        let root = super::super::windows_from_script(&script, None).into_iter().next().expect("root");
        let dialog = root.get_child_window_from_id_recursive(0x2a57cb84).expect("dialog box");
        let screen = ModsScreenWinProc::new();
        av_win::controls::r#gen::as_win_gen(&*root)
            .unwrap()
            .set_win_proc(Some(screen.clone() as Rc<dyn WinProcInterface>));
        assert!(screen.attach_retail(root.clone()), "the frame has room for the list");
        let panel = screen.content.borrow().clone().expect("content panel");
        let parent = panel.get_parent_win().expect("panel parent");
        assert_eq!(parent.win().handle(), dialog.win().handle(), "the list is a child of the dialog box, not the root");
        let rel = |d: &WinRef| {
            let (p, d) = (panel.get_area_absolute(), d.get_area_absolute());
            (p.left - d.left, p.top - d.top)
        };
        let before = rel(&dialog);
        let abs_before = panel.get_area_absolute();
        let a = dialog.get_area();
        dialog.set_area(a.left + 120, a.top + 80, a.right + 120, a.bottom + 80);
        assert_eq!(rel(&dialog), before, "same offset inside the dialog box");
        let abs_after = panel.get_area_absolute();
        assert_eq!(
            (abs_after.left - abs_before.left, abs_after.top - abs_before.top),
            (120, 80),
            "it moved with the box"
        );
        // A button inside the nested box still reaches the screen's procedure through the root.
        click(&*screen, &root, button(&root, &Action::ToggleMod(0)));
        assert!(screen.content.borrow().is_some());
        // The list has no Accept / Cancel of its own: the frame's are used.
        let captions_now = captions(&root).join("|");
        assert_eq!(captions_now.matches("Cancel").count(), 1, "{captions_now}");
        click(&*screen, &root, crate::video_preferences::ID_CANCEL);
        assert!(screen.root.borrow().is_none(), "Cancel in the nested box closed the screen");
        av_mods::site::uninstall();
    }

    /// Behaviour: on a settings page inside the retail frame, the frame's Accept and Cancel are hidden and the page
    /// draws "Back to Mods" and "Reset Defaults" on their row; Back shows them again. A key that still presses the
    /// frame's Cancel there goes back to the list instead of closing.
    /// Why: settings are saved on each edit (`Mods::edit_setting`), so Accept / Cancel would mean nothing there;
    /// the frame is Graphic Options' (script 0x8a7e052f, Accept 0xea57da59 / Cancel 0x6a57da48 at y 397..427).
    #[test]
    fn the_settings_page_takes_the_frame_buttons_row() {
        setup();
        let dir = tempfile::tempdir().unwrap();
        install(boot_with(dir.path(), &["monthly_report"]));
        let script = format!(
            "<LEGACY clsid=GZWinGen iid=IGZWinGen id=0x2a57cb82 area=(0,0,2056,1164) winflag_visible=yes winflag_enabled=yes>\n<CHILDREN>\n\
             <LEGACY clsid=GZWinGen iid=IGZWinGen id=0x2a57cb84 area=(700,200,1195,635) winflag_visible=yes winflag_enabled=yes>\n<CHILDREN>\n\
             <LEGACY clsid=GZWinText iid=IGZWinText id=0xca57da80 area=(15,8,300,30) caption=\"Title\" winflag_visible=yes winflag_enabled=yes>\n\
             <LEGACY clsid=GZWinFlatRect iid=IGZWinFlatRect id=0x0a7e153d area=(9,397,487,427) winflag_visible=yes winflag_enabled=yes>\n<CHILDREN>\n{}\n{}\n</CHILDREN>\n\
             </CHILDREN>\n</CHILDREN>\n",
            layout::retail_button_script(crate::video_preferences::ID_OK, [0, 0, 158, 30], "Accept"),
            layout::retail_button_script(crate::video_preferences::ID_CANCEL, [160, 0, 318, 30], "Cancel"),
        );
        let root = super::super::windows_from_script(&script, None).into_iter().next().expect("root");
        let screen = ModsScreenWinProc::new();
        av_win::controls::r#gen::as_win_gen(&*root)
            .unwrap()
            .set_win_proc(Some(screen.clone() as Rc<dyn WinProcInterface>));
        assert!(screen.attach_retail(root.clone()));
        let ok = root.get_child_window_from_id_recursive(crate::video_preferences::ID_OK).unwrap();
        let list_h = screen.content.borrow().as_ref().unwrap().get_h();
        click(&*screen, &root, button(&root, &Action::OpenSettings(0)));
        assert!(!ok.is_visible(), "the frame's Accept is hidden on a settings page");
        assert_eq!(
            root.get_child_window_from_id_recursive(crate::video_preferences::ID_CANCEL).map(|c| c.is_visible()),
            Some(false)
        );
        let panel = screen.content.borrow().clone().unwrap();
        assert!(panel.get_h() > list_h, "the page takes the frame's button row");
        let back = panel.get_child_window_from_id_recursive(button(&root, &Action::Back)).unwrap().get_area_absolute();
        assert_eq!(back.bottom, ok.get_area_absolute().bottom, "Back to Mods on the Accept / Cancel row");
        click(&*screen, &root, crate::video_preferences::ID_CANCEL);
        assert!(screen.root.borrow().is_some(), "Cancel on a settings page goes back, it does not close");
        assert!(ok.is_visible(), "back on the list: the frame's buttons again");
        click(&*screen, &root, button(&root, &Action::OpenSettings(0)));
        click(&*screen, &root, button(&root, &Action::Back));
        assert!(ok.is_visible());
        click(&*screen, &root, crate::video_preferences::ID_CANCEL);
        assert!(screen.root.borrow().is_none(), "Cancel on the list closes");
        av_mods::site::uninstall();
    }

    /// On real windows, the wheel over a row control, the wheel over the dialog itself, the arrow and page keys, and the scroll bar's arrow all scroll the settings page. The generated panel stays capped, and everything is drawn inside it.
    /// The window manager delivers a wheel message only to the deepest window under the cursor, which for a button is not the screen's procedure.
    #[test]
    fn the_wheel_and_keys_scroll_the_settings_page() {
        setup();
        let dir = tempfile::tempdir().unwrap();
        let (mods, _) = long_page(dir.path());
        install(mods);
        let screen = ModsScreenWinProc::new();
        assert!(screen.show());
        let root = screen.root.borrow().clone().unwrap();
        click(&*screen, &root, button(&root, &Action::OpenSettings(0)));
        let scroll = || screen.view().scroll;
        let visible = screen.view().visible_rows;
        assert!(visible < 15);
        // Everything inside the (capped) panel, above its buttons.
        let panel = screen.content.borrow().clone().unwrap();
        let p = panel.get_area_absolute();
        assert!(p.bottom <= 600, "the panel fits the main window");
        let back = panel.get_child_window_from_id_recursive(button(&root, &Action::Back)).unwrap().get_area_absolute();
        for c in panel.win().children().iter() {
            let a = c.get_area_absolute();
            assert!(a.top >= p.top && a.bottom <= p.bottom && a.left >= p.left && a.right <= p.right);
            if a.top < back.top {
                assert!(a.bottom < back.top, "{a:?} above the page buttons");
            }
        }
        // The wheel over a row's button: one row per notch, down for a negative delta.
        let wheel = |w: &WinRef, delta: i32| {
            let mut m = Message::mouse(av_win::msg::MOUSE_WHEEL, 0, 0, 0, delta);
            w.do_message(&mut m)
        };
        let step = root.get_child_window_from_id_recursive(button(&root, &Action::Step(1, 1))).unwrap();
        assert!(wheel(&step, -100));
        assert_eq!(scroll(), 1);
        let content = screen.content.borrow().clone().unwrap();
        // The generated panel (a `WinFlatRect`) passes mouse messages up to the root, whose procedure scrolls once.
        wheel(&content, -300);
        assert_eq!(scroll(), 4);
        // Over the dialog itself (the root's procedure).
        let mut m = Message::mouse(av_win::msg::MOUSE_WHEEL, 0, 0, 0, 100);
        assert!(screen.do_win_proc_message(&*root, &mut m));
        assert_eq!(scroll(), 3);
        // Keys to the root (it has the focus while modal).
        let key = |vk: u32| {
            let mut m = Message::new(av_win::msg::KEY_DOWN, u64::from(vk), 0, 0);
            screen.do_win_proc_message(&*root, &mut m)
        };
        assert!(key(av_win::message::vk::END));
        assert_eq!(scroll(), 15 - visible);
        assert!(key(av_win::message::vk::DOWN));
        assert_eq!(scroll(), 15 - visible, "clamped");
        assert!(key(av_win::message::vk::PRIOR));
        assert_eq!(scroll(), (15 - visible).saturating_sub(visible));
        assert!(key(av_win::message::vk::HOME));
        assert_eq!(scroll(), 0);
        assert!(!key(av_win::message::vk::RETURN), "other keys are not the screen's");
        // The scroll bar's down arrow, then a toggle on a revealed row keeps the scroll.
        click(&*screen, &root, layout::SCROLL_DOWN);
        assert_eq!(scroll(), 1);
        click(&*screen, &root, button(&root, &Action::Scroll(1)));
        click(&*screen, &root, layout::SCROLL_DOWN);
        assert!(key(av_win::message::vk::END));
        click(&*screen, &root, button(&root, &Action::Toggle(14)));
        assert_eq!(scroll(), 15 - visible, "the toggle kept the scroll");
        assert_eq!(screen.view().settings[14].value, "off");
        click(&*screen, &root, button(&root, &Action::Back));
        assert_eq!(scroll(), 0);
        click(&*screen, &root, button(&root, &Action::Close));
        av_mods::site::uninstall();
    }

    #[test]
    fn play_options_gets_a_mods_button_beside_credits_only_with_a_session() {
        use crate::game_preferences::{add_mods_button, id};
        setup();
        let dialog = format!(
            "<LEGACY clsid=GZWinGen iid=IGZWinGen id=0x2a57db82 area=(0,0,640,480)>\n<CHILDREN>\n<LEGACY clsid=GZWinBtn iid=IGZWinBtn id={:#010x} area=(300,400,380,424)>\n</CHILDREN>",
            id::CREDITS
        );
        let w = super::super::windows_from_script(&dialog, None).remove(0);
        av_mods::site::uninstall();
        add_mods_button(&w);
        assert!(w.get_child_window_from_id_recursive(id::MODS).is_none(), "no session: the original dialog");
        let dir = tempfile::tempdir().unwrap();
        install(boot(dir.path()));
        add_mods_button(&w);
        add_mods_button(&w);
        let b = w.get_child_window_from_id_recursive(id::MODS).expect("Mods button");
        assert_eq!(b.get_area(), framework::math::Rect::new(388, 400, 468, 424), "right of Credits");
        assert_eq!(b.win().caption_string(), "Mods");
        assert_eq!(w.win().children().iter().filter(|c| c.get_id() == id::MODS).count(), 1, "added once");
        av_mods::site::uninstall();
    }

    /// If the mod system starts with no mod discovered (no code mod compiled in, an empty mods folder), Play Options shows no Mods button and keeps its stock layout.
    /// The Mods button is UI this project adds; with no mod present, the dialog is the stock layout.
    #[test]
    fn play_options_has_no_mods_button_when_no_mod_was_discovered() {
        use crate::game_preferences::{add_mods_button, id};
        setup();
        let dialog = format!(
            "<LEGACY clsid=GZWinGen iid=IGZWinGen id=0x2a57db82 area=(0,0,640,480)>\n<CHILDREN>\n<LEGACY clsid=GZWinBtn iid=IGZWinBtn id={:#010x} area=(300,400,380,424)>\n</CHILDREN>",
            id::CREDITS
        );
        let w = super::super::windows_from_script(&dialog, None).remove(0);
        let dir = tempfile::tempdir().unwrap();
        let empty = load(Some(paths(dir.path())), Vec::new());
        assert_eq!(empty.rows(), [] as [av_mods::ModRow; 0]);
        install(empty);
        add_mods_button(&w);
        assert!(w.get_child_window_from_id_recursive(id::MODS).is_none(), "no mod: the original dialog");
        av_mods::site::uninstall();
    }

    /// integ-11 regression, measured on the Mac: the retail Play Options dialog puts Credits at
    /// (-1, 174)-(269, 204) of a 372-wide panel (the city's dialog, `AVENUE_CITY_INPUT` dump). The
    /// button left of it was at (-279..-9): outside the panel, clipped, not seen. It now sits to
    /// the right, inside the panel; with no room there, to the left.
    #[test]
    fn the_mods_button_stays_inside_the_retail_panel() {
        use crate::game_preferences::mods_button_span;
        let credits = framework::math::Rect::new(-1, 174, 269, 204);
        assert_eq!(mods_button_span(&credits, 372), (277, 364));
        let (l, r) = mods_button_span(&framework::math::Rect::new(300, 0, 380, 24), 400);
        assert_eq!((l, r), (212, 292), "no room to the right: left of Credits");
    }
}
