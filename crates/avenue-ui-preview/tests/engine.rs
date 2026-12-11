//! The engine against the real Blitz backend and the real Console theme: clicks go through the document's own
//! hit-test, the calls they make change the preview's state the way the game would, and the frame follows.

use std::path::{Path, PathBuf};

use avenue_ui_preview::Engine;
use avenue_ui_preview::api::{
    ApiAction, ClickTarget, Command, EngineApi, EngineConfig, InputEvent, KeyPress, Locale, Outcome, Reply, StateView,
    ThemeSource,
};
use avenue_ui_preview::state::strings;
use avenue_ui_preview::watcher::Watcher;

/// A small frame keeps every test quick; the Console lays out down to this size.
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;

fn config(scene: &str) -> EngineConfig {
    EngineConfig { width: WIDTH, height: HEIGHT, scene: scene.into(), ..EngineConfig::default() }
}

fn engine(scene: &str) -> Engine {
    Engine::new(config(scene)).expect("the built-in theme starts")
}

fn outcome(reply: Reply) -> Outcome {
    match reply {
        Reply::Outcome(outcome) => outcome,
        other => panic!("expected an outcome, got {other:?}"),
    }
}

fn click(engine: &mut Engine, selector: &str) -> Outcome {
    outcome(engine.handle(Command::Click(ClickTarget::Selector { selector: selector.into() })))
}

fn action(engine: &mut Engine, action: ApiAction) -> Outcome {
    outcome(engine.handle(Command::Action(action)))
}

fn key(engine: &mut Engine, name: &str) -> Outcome {
    outcome(engine.handle(Command::Key(KeyPress { key: name.into(), ..KeyPress::default() })))
}

fn view(engine: &mut Engine) -> StateView {
    match engine.handle(Command::State) {
        Reply::State(view) => *view,
        other => panic!("expected the state, got {other:?}"),
    }
}

fn count(engine: &mut Engine, selector: &str) -> usize {
    engine.query(selector).len()
}

/// The frame's pixels inside a logical rectangle (scale 1).
fn pixels(rgba: &[u8], width: u32, rect: avenue_ui::Rect) -> Vec<u8> {
    let (x0, y0) = (rect.x.max(0.0) as usize, rect.y.max(0.0) as usize);
    let (x1, y1) = ((rect.x + rect.width) as usize, (rect.y + rect.height) as usize);
    let mut out = Vec::new();
    for y in y0..y1 {
        let row = y * width as usize * 4;
        out.extend_from_slice(&rgba[row + x0 * 4..row + x1 * 4]);
    }
    out
}

/// The opening keys of the options window, from the city.
fn open_options(engine: &mut Engine) {
    click(engine, ".k[data-key=options]");
    click(engine, ".options-pop button:nth-child(3)");
    assert_eq!(count(engine, ".win.options"), 1, "the options window is open");
}

/// Each speed button sets the speed the game runs at, lights itself and changes the picture where it is.
#[test]
fn clicking_the_speed_buttons_sets_speed_and_repaints_them() {
    let mut engine = engine("mayor");
    let mut before = engine.frame();
    for speed in [3_u8, 2, 1, 0, 3] {
        let selector = format!("[data-speed=\"{speed}\"]");
        let rect = engine.query(&selector)[0].rect;
        let done = click(&mut engine, &selector);
        assert_eq!(done.disposition, "ui");
        assert_eq!(done.calls.len(), 1, "{speed}");
        assert_eq!(done.calls[0].name, "sim.setSpeed");
        assert!(done.calls[0].wired);
        assert_eq!(engine.state().snapshot.speed, speed);
        assert_eq!(count(&mut engine, &format!("[data-speed=\"{speed}\"].on")), 1, "lit");
        assert_eq!(count(&mut engine, "[data-speed].on"), 1, "only one lit");
        let after = engine.frame();
        assert!(after.version > before.version, "a new frame for speed {speed}");
        assert_ne!(pixels(&before.rgba, WIDTH, rect), pixels(&after.rgba, WIDTH, rect), "the button looks lit");
        before = after;
    }
}

/// A city not founded yet: Establish asks the game's question, and its second answer founds the city in Mayor mode.
#[test]
fn establishing_a_new_city_goes_through_the_dialog_into_mayor_mode() {
    let mut engine = engine("god-new");
    assert!(!engine.state().snapshot.city.established);
    assert_eq!(count(&mut engine, "[data-mode=god].on"), 1);
    let asked = click(&mut engine, "[data-key=establish]");
    assert_eq!(asked.calls[0].name, "city.setMode");
    let modal = engine.state().snapshot.modal.clone().expect("the Establish City dialog");
    assert_eq!(modal.title, "Establish City");
    assert_eq!(engine.state().snapshot.city.mode, "god", "not before the answer");
    assert_eq!(count(&mut engine, "[data-answer]"), 2, "Cancel and Establish on screen");
    click(&mut engine, "[data-answer=\"1\"]");
    let city = &engine.state().snapshot.city;
    assert!(city.established && city.mode == "mayor");
    assert!(engine.state().snapshot.modal.is_none());
    assert_eq!(count(&mut engine, "[data-mode=mayor].on"), 1, "the mode switch follows");
    assert_eq!(count(&mut engine, "[data-key=establish]"), 0, "the Establish key is gone");
    assert_eq!(count(&mut engine, ".keys.mayor"), 1, "the mayor keys came");
}

/// The options window's four tabs, and the Mods tab's settings: the layout and the frame-rate badge of the default
/// HUD change the HUD at once; Recommended puts them back; Disable all turns a mod's switches off.
#[test]
fn options_tabs_and_mod_settings_drive_the_hud() {
    let mut engine = engine("mayor");
    open_options(&mut engine);
    for tab in ["audio", "game", "display", "mods"] {
        click(&mut engine, &format!(".win.options [data-tab={tab}]"));
        assert_eq!(count(&mut engine, &format!(".win.options [data-tab={tab}].on")), 1, "{tab}");
    }
    assert_eq!(count(&mut engine, ".mod-row"), engine.state().snapshot.mod_settings.len());
    click(&mut engine, ".mod-row[data-mod=sample_hud]");
    assert_eq!(count(&mut engine, ".mod-detail[data-mod=sample_hud]"), 1);

    let vertical = click(&mut engine, "[data-setting='sample_hud.hud_layout'] [data-value=\"1\"]");
    assert_eq!(vertical.calls[0].name, "mod.setSetting");
    assert_eq!(engine.state().snapshot.hud_layout, "vertical");
    assert_eq!(count(&mut engine, ".cx-hud.lay-v"), 1, "the HUD changed its layout");

    click(&mut engine, "[data-setting='sample_hud.show_fps']");
    assert!(engine.state().snapshot.show_fps);
    assert_eq!(count(&mut engine, ".fps-pill"), 1, "the badge shows");

    let reset = click(&mut engine, ".mod-detail [data-key=recommended]");
    assert_eq!(reset.calls[0].name, "mod.resetSettings");
    assert_eq!(engine.state().snapshot.hud_layout, "horizontal");
    assert!(!engine.state().snapshot.show_fps);
    assert_eq!((count(&mut engine, ".cx-hud.lay-v"), count(&mut engine, ".fps-pill")), (0, 0));

    click(&mut engine, ".mod-row[data-mod=sample_a]");
    let enabled = |engine: &Engine| {
        let autosave = engine.state().snapshot.mod_settings.iter().find(|m| m.id == "sample_a").unwrap();
        autosave.controls.iter().find(|c| c.key == "enabled").unwrap().value.clone()
    };
    assert_eq!(enabled(&engine), serde_json::Value::Bool(true));
    let off = click(&mut engine, ".mod-detail [data-key=disable-all]");
    assert_eq!(off.calls[0].name, "mod.disableSettings");
    assert_eq!(enabled(&engine), serde_json::Value::Bool(false));
    assert_eq!(count(&mut engine, "[data-setting='sample_a.enabled'].on"), 0, "the check box is clear");
    assert_eq!(count(&mut engine, ".win.options"), 1, "the window stayed open throughout");
}

/// A quantity typed into a number box is held there until Enter, then stored; a digit typed into it is not a game
/// key, while the same digit with no box focused sets the speed.
#[test]
fn typed_quantity_commits_on_enter_and_digits_are_game_keys_otherwise() {
    let mut engine = engine("options-mods");
    let interval = |engine: &Engine| {
        let autosave = engine.state().snapshot.mod_settings.iter().find(|m| m.id == "sample_a").unwrap();
        autosave.controls.iter().find(|c| c.key == "interval").unwrap().value.clone()
    };
    assert_eq!(interval(&engine), serde_json::json!(10));
    click(&mut engine, ".mod-detail .field[data-setting='sample_a.interval'] .numbox");
    let speed = engine.state().snapshot.speed;
    let typed = outcome(engine.handle(Command::Type("45".into())));
    assert_eq!(typed.disposition, "ui");
    assert!(typed.calls.is_empty(), "nothing is sent before Enter");
    assert_eq!(engine.state().snapshot.speed, speed, "digits went to the box, not to the speed");
    let committed = key(&mut engine, "Enter");
    assert_eq!(committed.calls[0].name, "mod.setSetting");
    assert_eq!(interval(&engine), serde_json::json!(45));

    let up = click(&mut engine, ".mod-detail .field[data-setting='sample_a.interval'] [data-step=up]");
    assert_eq!(up.calls.len(), 1);
    assert_eq!(interval(&engine), serde_json::json!(46));

    let pause = key(&mut engine, "0");
    assert_eq!(pause.disposition, "game");
    assert_eq!(pause.calls[0].name, "sim.setSpeed");
    assert_eq!(engine.state().snapshot.speed, 0);
    key(&mut engine, "2");
    assert_eq!(engine.state().snapshot.speed, 2);
}

/// The region: a city picked shows its card; the mega city conversion asks, works for a while and finishes; a backup
/// restore asks twice before it runs.
#[test]
fn region_pick_mega_city_and_two_step_restore() {
    let mut engine = engine("region");
    let picked = click(&mut engine, "[data-city=big-city]");
    assert_eq!(picked.calls[0].name, "region.act");
    let pick = engine.state().snapshot.region.picked.clone().expect("a card");
    assert_eq!(pick.city, "big-city");

    action(&mut engine, ApiAction::LargeCity { available: true });
    assert_eq!(count(&mut engine, "[data-key=mega-city]"), 1, "the convert button");
    click(&mut engine, "[data-key=mega-city]");
    assert!(engine.state().snapshot.region.large_confirm_open);
    click(&mut engine, "[data-key=mega-city-confirm]");
    assert!(engine.state().snapshot.region.giant_working);
    action(&mut engine, ApiAction::Tick { seconds: 2.0 });
    let region = &engine.state().snapshot.region;
    assert!(region.is_large_city && !region.large_confirm_open && !region.giant_working);

    click(&mut engine, "[data-key=restore-backup]");
    assert!(engine.state().snapshot.region.restore_open);
    let first = click(&mut engine, "[data-backup=b1]");
    assert!(first.calls.is_empty(), "the first click only asks again");
    assert_eq!(count(&mut engine, "[data-key=restore-confirm]"), 1);
    let second = click(&mut engine, "[data-key=restore-confirm]");
    assert_eq!(second.calls.len(), 1);
    assert_eq!(second.calls[0].name, "region.act");
    assert!(engine.state().snapshot.region.restore_working);
    action(&mut engine, ApiAction::Tick { seconds: 2.0 });
    let snapshot = &engine.state().snapshot;
    assert!(!snapshot.region.restore_open && !snapshot.region.restore_working);
    assert!(snapshot.toasts.iter().any(|t| t.text.contains("Restored")), "{:?}", snapshot.toasts);
}

/// Copies the Console theme into a fresh folder, to edit it.
fn console_copy() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../avenue-ui/assets/themes/console");
    copy_tree(&from, dir.path());
    dir
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

fn watched(dir: &Path, scene: &str) -> Engine {
    let root: PathBuf = dir.to_path_buf();
    Engine::new(EngineConfig {
        theme: ThemeSource::Dir(root.clone()),
        watcher: Some(Box::new(Watcher::new(vec![root]))),
        ..config(scene)
    })
    .expect("the folder theme starts")
}

/// Polls the watcher until the edit has settled (two polls see the same files) and the theme is read again.
fn reload_now(engine: &mut Engine) -> avenue_ui_preview::api::ReloadReport {
    (0..4).find_map(|_| engine.poll_watch()).expect("the edit is picked up within two polls")
}

/// Edits to the theme's files are picked up and the HUD's own state survives them: the open window and tab stay; a
/// broken stylesheet is reported without stopping anything, and fixing it clears the report.
#[test]
fn hot_reload_keeps_the_open_window_and_reports_broken_sass() {
    let dir = console_copy();
    let mut engine = watched(dir.path(), "mayor");
    assert!(view(&mut engine).errors.is_empty(), "{:?}", view(&mut engine).errors);
    assert_eq!(engine.poll_watch(), None, "nothing changed yet");
    open_options(&mut engine);
    click(&mut engine, ".win.options [data-tab=mods]");
    let before = engine.frame();

    // A stylesheet edit: the window and its tab stay, the picture changes.
    let tokens = dir.path().join("tokens.css");
    let mut css = std::fs::read_to_string(&tokens).unwrap();
    css.push_str("\n.win.options { outline: 6px solid #ff00ff; }\n");
    std::fs::write(&tokens, css).unwrap();
    let report = reload_now(&mut engine);
    assert_eq!(report.reloads, 1);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(count(&mut engine, ".win.options"), 1, "the window is still open");
    assert_eq!(count(&mut engine, ".win.options [data-tab=mods].on"), 1, "on the same tab");
    let after = engine.frame();
    assert!(after.version > before.version);
    assert_ne!(before.rgba, after.rgba, "the new style shows");

    // A template edit shows up as well.
    let strip = dir.path().join("templates/status-strip.html");
    let html = std::fs::read_to_string(&strip).unwrap();
    std::fs::write(&strip, format!("<i class=\"edited-mark\"></i>\n{html}")).unwrap();
    assert_eq!(reload_now(&mut engine).reloads, 2);
    assert_eq!(count(&mut engine, ".edited-mark"), 1);

    // A broken Sass file is listed (file and message), the HUD and the window stay.
    let manifest = dir.path().join("theme.toml");
    let toml =
        std::fs::read_to_string(&manifest).unwrap().replace("\"region.css\"]", "\"region.css\", \"broken.scss\"]");
    std::fs::write(&manifest, toml).unwrap();
    std::fs::write(dir.path().join("broken.scss"), ".a { color: ; }}}").unwrap();
    let broken = reload_now(&mut engine);
    assert_eq!(broken.reloads, 3);
    assert!(broken.errors.iter().any(|e| e.file == "broken.scss"), "{:?}", broken.errors);
    let state = view(&mut engine);
    assert!(state.errors.iter().any(|e| e.file == "broken.scss"));
    assert_eq!(count(&mut engine, ".win.options [data-tab=mods].on"), 1, "still on the same tab");
    let shown = engine.frame();
    assert_eq!(shown.rgba.len(), (WIDTH * HEIGHT * 4) as usize, "a frame is still drawn");

    std::fs::write(dir.path().join("broken.scss"), ".a { color: red; }").unwrap();
    let fixed = reload_now(&mut engine);
    assert!(fixed.errors.is_empty(), "{:?}", fixed.errors);
    assert!(view(&mut engine).errors.is_empty());
}

/// Every language relabels the data-driven strings: the date and the mods' names in the Mods tab.
#[test]
fn every_language_relabels_the_date_and_the_mods_tab() {
    let mut engine = engine("options-mods");
    let mut frames = Vec::new();
    for locale in Locale::ALL {
        action(&mut engine, ApiAction::Lang { value: locale });
        let state = view(&mut engine);
        assert_eq!(state.locale, locale);
        let date = &state.snapshot.date;
        assert_eq!(date.label, strings(locale).date_label(date.year, date.month, date.day), "{}", locale.tag());
        let name = strings(locale).mod_name("sample_a").expect("every language names the sample mod");
        let row = engine.query(".mod-row[data-mod=sample_a]");
        assert!(row[0].text.contains(&name), "{}: {:?} in {:?}", locale.tag(), name, row[0].text);
        frames.push(engine.frame().rgba);
    }
    assert_ne!(frames[0], frames[1], "English and Portuguese look different");
}

/// The pointer resting on a key shows its tooltip after a short pause.
#[test]
fn hover_shows_a_tooltip_after_a_rest() {
    let mut engine = engine("mayor");
    let (x, y) = engine.query(".key[data-key=zones]")[0].rect.center();
    outcome(engine.handle(Command::Input(vec![InputEvent::Move { x, y }])));
    assert_eq!(count(&mut engine, ".tip"), 0);
    action(&mut engine, ApiAction::Tick { seconds: 0.6 });
    assert_eq!(count(&mut engine, ".tip"), 1, "the tooltip is up");
}

/// A wheel over an empty part of the screen is the city's; a click there with the query tool fills the query card.
#[test]
fn the_city_gets_what_the_hud_does_not_take() {
    let mut engine = engine("mayor");
    let wheel =
        outcome(engine.handle(Command::Input(vec![InputEvent::Wheel { x: 640.0, y: 200.0, dx: 0.0, dy: 40.0 }])));
    assert_eq!(wheel.disposition, "game");
    click(&mut engine, ".key[data-key=query]");
    assert_eq!(engine.state().snapshot.active_tool.as_ref().map(|t| t.kind.as_str()), Some("query"));
    let pressed = outcome(engine.handle(Command::Click(ClickTarget::Point {
        x: 640.0,
        y: 200.0,
        button: avenue_ui_preview::api::Button::Primary,
    })));
    assert_eq!(pressed.disposition, "game");
    assert!(engine.state().snapshot.query_target.is_some(), "the query card opened");
    key(&mut engine, "Escape");
    assert!(engine.state().snapshot.query_target.is_none(), "Escape closes it");
}

/// A new size keeps the open window; sizes over the limits are refused.
#[test]
fn resize_keeps_the_open_window_and_refuses_huge_sizes() {
    let mut engine = engine("options-mods");
    action(&mut engine, ApiAction::Resize { width: 1024, height: 700, scale: 2 });
    let frame = engine.frame();
    assert_eq!((frame.width, frame.height), (2048, 1400));
    assert_eq!(frame.rgba.len(), 2048 * 1400 * 4);
    assert_eq!(count(&mut engine, ".win.options [data-tab=mods].on"), 1);
    for (width, height, scale) in [(0, 600, 1), (5000, 600, 2), (800, 600, 5)] {
        let refused = engine.handle(Command::Action(ApiAction::Resize { width, height, scale }));
        assert!(matches!(refused, Reply::Error(ref e) if e.status == 400), "{width}x{height}@{scale}: {refused:?}");
    }
    assert_eq!(view(&mut engine).size.pixel_width, 2048, "a refused size changes nothing");
}

/// Calls by name go through the same checks as a template's; unknown scenes are refused with the list.
#[test]
fn api_calls_and_scenes_are_checked() {
    let mut engine = engine("mayor");
    let refused = engine.handle(Command::Action(ApiAction::Call { name: "sim.setSpeed".into(), args: vec![9.into()] }));
    assert!(matches!(refused, Reply::Error(ref e) if e.status == 400), "{refused:?}");
    let done = action(&mut engine, ApiAction::Call { name: "sim.setSpeed".into(), args: vec![2.into()] });
    assert_eq!(done.calls[0].name, "sim.setSpeed");
    assert_eq!(engine.state().snapshot.speed, 2);
    let unknown = engine.handle(Command::Action(ApiAction::Scene { name: "nowhere".into() }));
    assert!(matches!(unknown, Reply::Error(ref e) if e.status == 400 && e.error.contains("mayor")), "{unknown:?}");
    action(&mut engine, ApiAction::Scene { name: "region".into() });
    let state = view(&mut engine);
    assert_eq!((state.scene.as_str(), state.snapshot.scene.as_str()), ("region", "region"));
    assert!(state.log.iter().any(|c| c.name == "sim.setSpeed"), "the log keeps the calls");
}

/// The sidebar's direct changes: funds, population, demand, date, night, the badge and the layout.
#[test]
fn sidebar_actions_change_the_state_and_the_picture() {
    let mut engine = engine("mayor");
    let day = engine.frame();
    action(&mut engine, ApiAction::Night { on: true });
    let night = engine.frame();
    assert!(night.version > day.version);
    let luma =
        |rgba: &[u8]| rgba.chunks_exact(4).map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])).sum::<u64>();
    assert!(luma(&night.rgba) < luma(&day.rgba), "night is darker");
    action(&mut engine, ApiAction::Funds { balance: 1234 });
    action(&mut engine, ApiAction::Population { value: 4321 });
    action(&mut engine, ApiAction::Rci { r: 0.5, c: -0.5, i: 0.25 });
    action(&mut engine, ApiAction::Date { year: 2001, month: 2 });
    action(&mut engine, ApiAction::ShowFps { on: true });
    action(&mut engine, ApiAction::Layout { value: "vertical".into() });
    let snapshot = &engine.state().snapshot;
    assert_eq!((snapshot.funds.balance, snapshot.city.population), (1234, 4321));
    assert_eq!((snapshot.rci.residential, snapshot.rci.commercial, snapshot.rci.industrial), (0.5, -0.5, 0.25));
    assert_eq!((snapshot.date.year, snapshot.date.month), (2001, 2));
    assert!(snapshot.show_fps && snapshot.hud_layout == "vertical");
    assert_eq!((count(&mut engine, ".fps-pill"), count(&mut engine, ".cx-hud.lay-v")), (1, 1));
    let bad = engine.handle(Command::Action(ApiAction::Layout { value: "diagonal".into() }));
    assert!(matches!(bad, Reply::Error(ref e) if e.status == 400));
}

/// The hitboxes are the clickable elements in physical pixels, with their actions.
#[test]
fn hitboxes_list_the_clickable_elements_in_physical_pixels() {
    let mut engine = Engine::new(EngineConfig { scale: 2, ..config("mayor") }).unwrap();
    let Reply::Hitboxes(boxes) = engine.handle(Command::Hitboxes) else { panic!("hitboxes") };
    let speed = boxes.iter().find(|b| b.actions.iter().any(|a| a.contains("SimSetSpeed"))).expect("a speed button");
    let logical = engine.query("[data-speed=\"0\"]")[0].rect;
    assert_eq!(speed.rect[2], logical.width * 2.0, "physical width");
    let Reply::Scenes(scenes) = engine.handle(Command::Scenes) else { panic!("scenes") };
    for name in ["god", "god-new", "mayor", "mysim", "build-zones", "options-mods", "region", "mega-confirm"] {
        assert!(scenes.iter().any(|s| s.name == name), "{name}");
    }
}

/// At scale 2 a point is given in the frame's physical pixels: the middle of a button's hitbox clicks that button.
#[test]
fn point_clicks_at_scale_two_hit_the_button_under_them() {
    let mut engine = Engine::new(EngineConfig { scale: 2, ..config("mayor") }).unwrap();
    let Reply::Hitboxes(boxes) = engine.handle(Command::Hitboxes) else { panic!("hitboxes") };
    let fast = boxes.iter().find(|b| b.actions.iter().any(|a| a.contains("\"SimSetSpeed\":3"))).expect("speed 3");
    let (x, y) = (fast.rect[0] + fast.rect[2] / 2.0, fast.rect[1] + fast.rect[3] / 2.0);
    let done = outcome(engine.handle(Command::Click(ClickTarget::Point {
        x,
        y,
        button: avenue_ui_preview::api::Button::Primary,
    })));
    assert_eq!(done.disposition, "ui");
    assert_eq!(engine.state().snapshot.speed, 3);
    let frame = engine.frame();
    assert_eq!((frame.width, frame.height), (WIDTH * 2, HEIGHT * 2));
}
