//! The input and declarative UI parts of the mod API (Phase 2C/3): `MouseInput` with a consumable answer,
//! `SetCursorCapture`, `RegisterCheat` / `CheatCode`, `CitySaveBegin` / `CitySaveEnd`, the orthographic camera and
//! zoom clamps, `RegisterPanel` / `RegisterHud` / `RegisterToolbarButton` / `RegisterKeybinding`, `SetPanelOpen`,
//! `UpdateWidget`, `ShowToast` and `SetSetting`, the player's input on those elements coming back as `UiAction`, and
//! the cleanup of all of it when the mod goes.
//! These rules of the mod host exist only in Avenue: the original game has no mod API, no free camera and no mod
//! UI.

use std::path::Path;

use av_mods::{ChoiceStore, Linked, LoadOptions, ModId, ModPaths, Mods, Order, Timing, UiInput, WorldView, run_inline};
use avenue_mod_api::ui::{HudAnchor, HudSpec, KeybindingSpec, PanelSpec, TabSpec, ToolbarButtonSpec, UiWidget};
use avenue_mod_api::{
    API, CameraMode, CameraPose, CellXZ, CheatCodeEvent, Command, Date, EventAction, Hook, Hooks, Money, MonthEvent,
    MouseAction, MouseButton, MouseInputEvent, NativeMod, ObjRef, Registrar, SettingValue, SimHost, UiActionEvent,
    ZoneType,
};
use avenue_mod_api::{CameraCommand, CheatCommand, UiCommand};

struct World;

impl WorldView for World {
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
        (64, 64)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn saved_id(&self, object: ObjRef) -> Option<u64> {
        Some(object.raw())
    }
}

fn panel() -> PanelSpec {
    PanelSpec {
        id: "dash".to_owned(),
        title: "Dashboard".to_owned(),
        tabs: vec![TabSpec {
            id: "main".to_owned(),
            title: "Main".to_owned(),
            widgets: vec![
                UiWidget::Label { id: "funds".to_owned(), text: String::new() },
                UiWidget::Toggle { id: "on".to_owned(), label: "On".to_owned(), value: false },
                UiWidget::Slider {
                    id: "speed".to_owned(),
                    label: "Speed".to_owned(),
                    min: 0.0,
                    max: 2.0,
                    step: 0.1,
                    value: 1.0,
                },
            ],
        }],
        width: 320,
        height: 240,
        open: false,
    }
}

/// On the month: registers one of each UI element and a cheat, updates widgets, opens the panel, shows toasts,
/// captures the cursor, turns the orthographic camera on with a wild zoom and writes a setting. Consumes a middle
/// drag; logs every cheat, UI action and save notice.
struct Deck;

impl Hooks for Deck {
    fn register(&self, r: &mut dyn Registrar) {
        for hook in
            [Hook::Month, Hook::MouseInput, Hook::CheatCode, Hook::UiAction, Hook::CitySaveBegin, Hook::CitySaveEnd]
        {
            r.subscribe(hook);
        }
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        host.command(Command::Ui(UiCommand::RegisterPanel(panel())));
        host.command(Command::Ui(UiCommand::RegisterHud(HudSpec {
            id: "trend".to_owned(),
            anchor: HudAnchor::TopRight,
            widgets: vec![UiWidget::Label { id: "t".to_owned(), text: "+1".to_owned() }],
        })));
        host.command(Command::Ui(UiCommand::RegisterToolbarButton(ToolbarButtonSpec {
            id: "cam".to_owned(),
            label: "Camera".to_owned(),
            tooltip: "Toggle".to_owned(),
            icon_tgi: None,
        })));
        host.command(Command::Ui(UiCommand::RegisterKeybinding(KeybindingSpec {
            id: "forward".to_owned(),
            key: 0x57,
            modifiers: 0,
            label: "Forward".to_owned(),
        })));
        host.command(Command::Ui(UiCommand::RegisterPanel(PanelSpec { width: 0, ..panel() })));
        host.command(Command::Cheat(CheatCommand::Register { code: "orbit".to_owned(), help: "Spin".to_owned() }));
        host.command(Command::Ui(UiCommand::SetValue {
            panel_id: "dash".to_owned(),
            widget_id: "speed".to_owned(),
            value: SettingValue::Float(5.0),
        }));
        host.command(Command::Ui(UiCommand::SetValue {
            panel_id: "trend".to_owned(),
            widget_id: "t".to_owned(),
            value: SettingValue::Text("+2".to_owned()),
        }));
        host.command(Command::Ui(UiCommand::SetValue {
            panel_id: "dash".to_owned(),
            widget_id: "on".to_owned(),
            value: SettingValue::Text("wrong kind".to_owned()),
        }));
        host.command(Command::Ui(UiCommand::SetPanelOpen { id: "dash".to_owned(), open: true }));
        host.command(Command::Ui(UiCommand::ShowToast { text: "short".to_owned(), seconds: 0.0 }));
        host.command(Command::Ui(UiCommand::ShowToast { text: "long".to_owned(), seconds: 60.0 }));
        host.command(Command::Ui(UiCommand::ShowToast { text: "nan".to_owned(), seconds: f32::NAN }));
        host.command(Command::Camera(CameraCommand::SetCursorCapture(true)));
        host.command(Command::Camera(CameraCommand::SetMode(CameraMode::Orthographic)));
        host.command(Command::Camera(CameraCommand::SetPose(CameraPose {
            zoom_stage: Some(9),
            zoom_mult: 0.01,
            ..CameraPose::DEFAULT
        })));
        host.command(Command::Ui(UiCommand::SetSetting { key: "speed".to_owned(), value: SettingValue::Int(7) }));
        host.command(Command::Ui(UiCommand::SetSetting { key: "speed".to_owned(), value: SettingValue::Int(99) }));
        host.command(Command::Ui(UiCommand::SetSetting { key: "nope".to_owned(), value: SettingValue::Int(1) }));
    }

    fn mouse_input(&self, host: &mut dyn SimHost, e: &mut MouseInputEvent) -> EventAction {
        host.log(&format!("mouse {:?} {:?} wheel={}", e.button, e.action, e.wheel_delta));
        if e.button == Some(MouseButton::Middle) { EventAction::Consume } else { EventAction::Pass }
    }

    fn cheat_code(&self, host: &mut dyn SimHost, e: &mut CheatCodeEvent) {
        host.log(&format!("cheat {} [{}]", e.code, e.args));
    }

    fn ui_action(&self, host: &mut dyn SimHost, e: &mut UiActionEvent) {
        host.log(&format!("ui {} {} {:?}", e.action, e.id, e.value));
    }

    fn city_save_begin(&self, host: &mut dyn SimHost) {
        host.log("save begin");
        host.command(Command::Camera(CameraCommand::SetMode(CameraMode::Classic)));
    }

    fn city_save_end(&self, host: &mut dyn SimHost) {
        host.log("save end");
    }
}

/// Logs the mouse events it sees and never consumes one: shows whether the first mod's `Consume` stopped the loop.
struct Watcher;

impl Hooks for Watcher {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::MouseInput);
    }

    fn mouse_input(&self, host: &mut dyn SimHost, e: &mut MouseInputEvent) -> EventAction {
        host.log(&format!("watcher saw {:?}", e.button));
        EventAction::Pass
    }
}

fn deck() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Deck) } }
}

fn watcher() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Watcher) } }
}

fn manifest(id: &str, extra: &str) -> &'static str {
    let text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n{extra}\n\
         [native]\nbuild = \"test\"\n\
         [settings.speed]\nkind = \"int\"\ndefault = 1\nmin = 0\nmax = 10\n"
    );
    Box::leak(text.into_boxed_str())
}

fn folders(dir: &Path) -> ModPaths {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    paths
}

fn enable(paths: &ModPaths, manifest: &str) {
    let parsed = av_mods::Manifest::parse(manifest).expect("a valid manifest");
    let mut choices = ChoiceStore::in_folder(&paths.settings_dir).load().unwrap_or_default();
    choices.set_enabled(parsed.id.clone(), true);
    choices.set_trusted(parsed.trust_key(), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
}

/// A mod under test: its manifest text and its entry point.
type ModEntry = (&'static str, fn() -> NativeMod);

fn load(dir: &Path, mods: &[ModEntry]) -> (Mods, ModPaths) {
    let paths = folders(dir);
    for (manifest, _) in mods {
        enable(&paths, manifest);
    }
    let linked = mods.iter().map(|(manifest, entry)| Linked { locales: &[], manifest, entry: *entry }).collect();
    let loaded = Mods::load(LoadOptions {
        paths: Some(paths.clone()),
        linked,
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    (loaded, paths)
}

/// The commands of the orders a call queued, in order.
fn commands(orders: &[Order]) -> Vec<Command> {
    orders.iter().map(|order| order.command.clone()).collect()
}

fn month(mods: &mut Mods) -> Vec<Command> {
    let mut out = Vec::new();
    mods.month(&World, &mut MonthEvent { date: Date::default() }, &mut out);
    out.into_iter().map(|order| order.command).collect()
}

fn log(mods: &Mods, id: &str) -> Vec<String> {
    mods.log_lines(id).iter().map(|line| (*line).to_owned()).collect()
}

fn mouse(button: Option<MouseButton>, action: MouseAction) -> MouseInputEvent {
    MouseInputEvent {
        button,
        action,
        x: 10.0,
        y: 20.0,
        dx: 1.0,
        dy: -1.0,
        wheel_delta: 0.0,
        modifiers: 0,
        scope: avenue_mod_api::Scope::City,
    }
}

const ALL: &str = "capabilities = [\"ui\", \"camera\", \"input\"]";

/// With `ui`, `camera` and `input`: every UI element is registered (the zero-width panel refused), widgets updated by kind
/// (the slider clamped, the wrong kind refused), the panel opened, toasts clamped into 0.5..=10 s (the NaN one
/// dropped), the cursor captured, the orthographic camera owned by the mod with its zoom clamped, and the setting
/// written through the schema and marked dirty.
#[test]
fn ui_commands_register_update_and_clamp() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (mut mods, paths) = load(dir.path(), &[(manifest("deck", ALL), deck)]);
    let before = mods.ui_state().revision();
    let out = month(&mut mods);
    assert_eq!(out[0], Command::Camera(CameraCommand::SetMode(CameraMode::Orthographic)));
    let Command::Camera(CameraCommand::SetPose(pose)) = out[1] else { panic!("{out:?}") };
    assert_eq!((pose.zoom_stage, pose.zoom_mult), (Some(5), 0.25));
    assert_eq!(mods.camera_owner().map(av_mods::ModId::as_str), Some("deck"));

    let ui = mods.ui_state();
    assert!(ui.revision() > before);
    assert_eq!(ui.panels().len(), 1);
    assert_eq!(ui.panels()[0].owner.as_str(), "deck");
    assert!(ui.panels()[0].spec.open);
    let widgets = &ui.panels()[0].spec.tabs[0].widgets;
    assert!(matches!(widgets[1], UiWidget::Toggle { value: false, .. }), "the wrong kind left it alone");
    assert!(matches!(widgets[2], UiWidget::Slider { value: 2.0, .. }), "{widgets:?}");
    assert_eq!(ui.huds()[0].spec.widgets[0], UiWidget::Label { id: "t".to_owned(), text: "+2".to_owned() });
    assert_eq!(ui.toolbar_buttons().len(), 1);
    assert_eq!(ui.keybindings().len(), 1);
    assert_eq!(ui.cheats().len(), 1);
    assert_eq!(ui.cursor_capture().map(av_mods::ModId::as_str), Some("deck"));
    assert!(mods.cursor_captured());

    let toasts = mods.take_toasts();
    let seconds: Vec<f32> = toasts.iter().map(|toast| toast.seconds).collect();
    assert_eq!(seconds, [0.5, 10.0]);
    assert!(mods.take_toasts().is_empty());

    let log = log(&mods, "deck");
    assert!(log.iter().any(|l| l.contains("1..=2048 points")), "{log:?}");
    assert!(log.iter().any(|l| l.contains("does not fit the widget")), "{log:?}");
    assert!(log.iter().any(|l| l.contains("is not a number")), "{log:?}");
    assert!(log.iter().any(|l| l.contains("camera zoom")), "{log:?}");
    assert_eq!(log.iter().filter(|l| l.contains("SetSetting")).count(), 2, "out of range and unknown: {log:?}");

    assert_eq!(mods.dirty_settings().iter().map(av_mods::ModId::as_str).collect::<Vec<_>>(), ["deck"]);
    assert_eq!(mods.persist_settings().len(), 1);
    assert!(mods.dirty_settings().is_empty());
    let saved = std::fs::read_to_string(paths.settings_dir.join("deck.toml")).expect("the settings file");
    assert!(saved.contains("speed = 7"), "{saved}");
}

/// Without `ui` every UI command and `SetSetting` is dropped with a line naming the capability; without `camera`
/// and `ui` the cursor capture is dropped too; without `ui` and `input` the cheat is.
#[test]
fn ui_commands_need_the_ui_capability() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (mut mods, _) = load(dir.path(), &[(manifest("deck", "capabilities = [\"funds\"]"), deck)]);
    month(&mut mods);
    let ui = mods.ui_state();
    assert!(ui.panels().is_empty() && ui.huds().is_empty() && ui.cheats().is_empty());
    assert_eq!(ui.cursor_capture(), None);
    assert!(mods.take_toasts().is_empty());
    assert!(mods.dirty_settings().is_empty());
    let log = log(&mods, "deck");
    // 4 registrations + the bad panel + 3 updates + open + 3 toasts + 3 settings.
    assert_eq!(log.iter().filter(|l| l.contains("the UI command was dropped")).count(), 15, "{log:?}");
    assert!(log.iter().any(|l| l.contains("the camera command was dropped: the manifest lists neither")), "{log:?}");
    assert!(log.iter().any(|l| l.contains("the cheat command was dropped: the manifest lists neither")), "{log:?}");
}

/// The cheat goes only to the mod that registered it, whatever the case typed, with the rest of the line as
/// `args`; an unknown code is left to the game. A UI action reaches its owner only.
#[test]
fn cheats_and_ui_actions_reach_their_owner() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (mut mods, _) = load(dir.path(), &[(manifest("deck", ALL), deck)]);
    month(&mut mods);
    let mut out = Vec::new();
    assert!(mods.cheat_code(&World, "  ORBIT fast  2 ", &mut out));
    assert!(!mods.cheat_code(&World, "moolah", &mut out));
    let mut event = UiActionEvent {
        action: avenue_mod_api::ui::action_id("dash/on"),
        id: "dash/on".to_owned(),
        value: Some(SettingValue::Bool(true)),
        scope: avenue_mod_api::Scope::City,
    };
    assert!(mods.ui_action_to(&World, "deck", &mut event, &mut out));
    assert!(!mods.ui_action_to(&World, "nobody", &mut event, &mut out));
    let log = log(&mods, "deck");
    assert!(log.iter().any(|l| l == "cheat orbit [fast  2]"), "{log:?}");
    assert!(log.iter().any(|l| l.starts_with("ui ") && l.contains("dash/on Some(Bool(true))")), "{log:?}");
}

/// The mouse goes to every subscriber in load order until one consumes it: the middle button stops at the first
/// mod, the left one reaches both.
#[test]
fn the_mouse_is_consumable() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (mut mods, _) = load(
        dir.path(),
        &[(manifest("deck", ALL), deck), (manifest("watcher", "capabilities = [\"ui\", \"input\"]"), watcher)],
    );
    let mut out = Vec::new();
    let mut middle = mouse(Some(MouseButton::Middle), MouseAction::Down);
    assert_eq!(mods.mouse_input(&World, &mut middle, &mut out), EventAction::Consume);
    let mut wheel = MouseInputEvent { wheel_delta: 2.0, ..mouse(None, MouseAction::Wheel) };
    assert_eq!(mods.mouse_input(&World, &mut wheel, &mut out), EventAction::Pass);
    let watched = log(&mods, "watcher");
    assert_eq!(watched, ["watcher saw None"], "the consumed middle press never reached it");
    let deck_log = log(&mods, "deck");
    assert!(deck_log.iter().any(|l| l == "mouse None Wheel wheel=2"), "{deck_log:?}");
}

/// `CitySaveBegin` / `CitySaveEnd` reach the subscribers in order, and their commands come out.
#[test]
fn save_lifecycle_hooks_fire_in_order() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (mut mods, _) = load(dir.path(), &[(manifest("deck", ALL), deck)]);
    let mut out = Vec::new();
    mods.notify_city_save_begin(&World, &mut out);
    mods.notify_city_save_end(&World, &mut out);
    assert_eq!(commands(&out), [Command::Camera(CameraCommand::SetMode(CameraMode::Classic))]);
    let log = log(&mods, "deck");
    let begin = log.iter().position(|l| l == "save begin").expect("begin");
    let end = log.iter().position(|l| l == "save end").expect("end");
    assert!(begin < end);
}

/// Disabling the mod removes everything it registered and gives the cursor back; the orthographic camera falls back
/// to the game's, as the free one does.
#[test]
fn disabling_the_mod_removes_its_ui_and_releases_the_cursor() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (mut mods, _) = load(dir.path(), &[(manifest("deck", ALL), deck)]);
    month(&mut mods);
    assert!(mods.cursor_captured());
    let before = mods.ui_state().revision();
    let mut out = Vec::new();
    mods.disable_live_in(&World, "deck", &mut out).expect("disabled");
    assert_eq!(
        out.last().map(|order| &order.command),
        Some(&Command::Camera(CameraCommand::SetMode(CameraMode::Classic)))
    );
    let ui = mods.ui_state();
    assert!(ui.revision() > before);
    assert!(ui.panels().is_empty() && ui.huds().is_empty() && ui.toolbar_buttons().is_empty());
    assert!(ui.keybindings().is_empty() && ui.cheats().is_empty() && ui.pending_toasts().is_empty());
    assert!(!mods.cursor_captured());
    assert!(!mods.cheat_code(&World, "orbit", &mut out), "the cheat went with the mod");
}

/// A reload keeps the UI and the capture with the mod (same id), as it keeps the camera.
#[test]
fn reloading_the_mod_keeps_its_ui() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (mut mods, _) = load(dir.path(), &[(manifest("deck", ALL), deck)]);
    month(&mut mods);
    let mut out = Vec::new();
    mods.reload_live_in(&World, "deck", &mut out).expect("reloaded");
    assert_eq!(mods.ui_state().panels().len(), 1);
    assert!(mods.cursor_captured());
}

/// `CameraInput` is raised by the app's frame, `MouseInput`, `Key` and the key bindings' `UiAction` by the app's
/// input (avenue `mod_world::input`), the other `UiAction`s by the windows the app draws from the mods' UI (avenue
/// `mod_world::ui`), `CheatCode` by the cheat box and the two save hooks around a save; the hooks with no game
/// site yet are listed as unwired.
#[test]
fn the_input_ui_and_save_hooks_are_wired_and_the_others_are_not_yet() {
    for hook in [
        Hook::CameraInput,
        Hook::MouseInput,
        Hook::Key,
        Hook::UiAction,
        Hook::CheatCode,
        Hook::CitySaveBegin,
        Hook::CitySaveEnd,
    ] {
        assert!(av_mods::is_wired(hook), "{hook:?}");
    }
    assert!(av_mods::is_wired(Hook::DayReady), "the simulator raises it every day");
    for hook in [Hook::PlaceLot, Hook::ScriptCommand] {
        assert!(!av_mods::is_wired(hook), "{hook:?}");
    }
}

fn ui_lines(mods: &Mods) -> Vec<String> {
    log(mods, "deck").into_iter().filter(|l| l.starts_with("ui ")).collect()
}

/// What the player does with a drawn element changes the host's copy first (a toggle flips, a slider steps inside
/// its range, a closed panel is closed) and then reaches the owner as one `UiAction`: the element's id for a
/// toolbar button, `panel/widget` with the new value for a control, the panel's id with `Bool(false)` for its
/// close button and with the tab's id for a tab.
#[test]
fn the_players_input_updates_the_ui_and_reaches_the_owner_as_a_ui_action() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (mut mods, _) = load(dir.path(), &[(manifest("deck", ALL), deck)]);
    month(&mut mods);
    let deck_id = ModId::new("deck").expect("a valid id");
    let mut out = Vec::new();
    let panel = "dash".to_owned();
    let widget = |name: &str| name.to_owned();
    let inputs = [
        UiInput::ToolbarButton { id: "cam".to_owned() },
        UiInput::Toggle { panel: panel.clone(), widget: widget("on") },
        // The slider stands at its top (2.0, step 0.1): one step up stays, three down is 1.7.
        UiInput::Slider { panel: panel.clone(), widget: widget("speed"), steps: 1 },
        UiInput::Slider { panel: panel.clone(), widget: widget("speed"), steps: -3 },
        UiInput::SelectTab { panel: panel.clone(), tab: "main".to_owned() },
        UiInput::ClosePanel { panel: panel.clone() },
    ];
    let revision = mods.ui_state().revision();
    for input in &inputs {
        assert!(mods.ui_input(&World, &deck_id, input, &mut out), "{input:?}");
    }
    let lines = ui_lines(&mods);
    let tail =
        |line: &String| line.split_once(' ').and_then(|(_, rest)| rest.split_once(' ')).map(|(_, t)| t.to_owned());
    let tails: Vec<String> = lines.iter().filter_map(tail).collect();
    assert_eq!(
        tails,
        [
            "cam None",
            "dash/on Some(Bool(true))",
            "dash/speed Some(Float(2.0))",
            "dash/speed Some(Float(1.7000000476837158))",
            "dash Some(Text(\"main\"))",
            "dash Some(Bool(false))",
        ]
    );
    assert!(lines[0].starts_with(&format!("ui {} ", avenue_mod_api::ui::action_id("cam"))), "{lines:?}");
    // The host's copy followed: what the game draws next is what the mod was told.
    let ui = mods.ui_state();
    assert!(ui.revision() > revision);
    let spec = &ui.panels()[0].spec;
    assert!(!spec.open);
    assert!(matches!(spec.tabs[0].widgets[1], UiWidget::Toggle { value: true, .. }));
    assert!(matches!(spec.tabs[0].widgets[2], UiWidget::Slider { value, .. } if (value - 1.7).abs() < 1e-6));
}

/// A click on something that is no longer there (the mod replaced its panel between the draw and the click), on a
/// widget of the wrong kind or on another mod's element changes nothing and reaches nobody.
#[test]
fn input_on_a_missing_element_is_dropped() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (mut mods, _) = load(dir.path(), &[(manifest("deck", ALL), deck)]);
    month(&mut mods);
    let deck_id = ModId::new("deck").expect("a valid id");
    let mut out = Vec::new();
    let revision = mods.ui_state().revision();
    let stale = [
        UiInput::ToolbarButton { id: "gone".to_owned() },
        UiInput::Keybinding { id: "gone".to_owned() },
        UiInput::Button { panel: "dash".to_owned(), widget: "on".to_owned() },
        UiInput::Toggle { panel: "dash".to_owned(), widget: "speed".to_owned() },
        UiInput::Slider { panel: "dash".to_owned(), widget: "funds".to_owned(), steps: 1 },
        UiInput::SelectTab { panel: "dash".to_owned(), tab: "gone".to_owned() },
        UiInput::ClosePanel { panel: "gone".to_owned() },
    ];
    for input in &stale {
        assert!(!mods.ui_input(&World, &deck_id, input, &mut out), "{input:?}");
    }
    let other = ModId::new("nobody").expect("a valid id");
    assert!(!mods.ui_input(&World, &other, &UiInput::ToolbarButton { id: "cam".to_owned() }, &mut out));
    assert_eq!(mods.ui_state().revision(), revision);
    assert!(ui_lines(&mods).is_empty());
}

/// A registered key binding fires a `UiAction` with its id when its key goes down with exactly its modifiers;
/// any other key or modifier set is nobody's.
#[test]
fn a_key_binding_fires_its_ui_action() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (mut mods, _) = load(dir.path(), &[(manifest("deck", ALL), deck)]);
    month(&mut mods);
    let mut out = Vec::new();
    assert!(!mods.keybinding_pressed(&World, 0x57, 1, &mut out), "shift+W is not bound");
    assert!(!mods.keybinding_pressed(&World, 0x41, 0, &mut out));
    assert!(mods.keybinding_pressed(&World, 0x57, 0, &mut out));
    let lines = ui_lines(&mods);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].ends_with(" forward None"), "{lines:?}");
}
