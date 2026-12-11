//! The mods' in-game UI on real windows: a probe mod registers a toolbar button, a panel and toasts on a real
//! `Mods` runtime (folders in a temp dir), the shell builds them through the UI script service, and the mouse goes
//! through the window manager as the player's does.

use std::path::Path;
use std::time::Duration;

use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, run_inline};
use av_win::message::msg;
use avenue_mod_api::ui::{TabSpec, UiWidget};
use avenue_mod_api::{
    API, Command, Date, Hook, Hooks, MonthEvent, NativeMod, Registrar, SimHost, UiActionEvent, UiCommand,
};

use super::*;
use crate::mod_world::CityWorld;

const PROBE: &str = "id = \"probe\"\nname = \"Probe\"\nversion = \"0.1.0\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"ui\"]\n[native]\nbuild = \"test\"\n";

fn widget(id: &str) -> (String, String) {
    ("dash".to_owned(), id.to_owned())
}

fn dash() -> PanelSpec {
    let tab = |id: &str, widgets| TabSpec { id: id.to_owned(), title: id.to_owned(), widgets };
    PanelSpec {
        id: "dash".to_owned(),
        title: "Dashboard".to_owned(),
        tabs: vec![
            tab(
                "one",
                vec![
                    UiWidget::Button { id: "go".to_owned(), label: "Go now".to_owned() },
                    UiWidget::Toggle { id: "on".to_owned(), label: "On".to_owned(), value: false },
                ],
            ),
            tab("two", vec![UiWidget::Button { id: "other".to_owned(), label: "Second page".to_owned() }]),
        ],
        width: 300,
        height: 160,
        open: true,
    }
}

/// On the month: registers a toolbar button and an open two-tab panel. Logs every UI action; the toolbar button
/// opens the panel again.
struct Probe;

impl Hooks for Probe {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
        r.subscribe(Hook::UiAction);
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        host.command(Command::Ui(UiCommand::RegisterToolbarButton(ToolbarButtonSpec {
            id: "probe".to_owned(),
            label: "Probe".to_owned(),
            tooltip: String::new(),
            icon_tgi: None,
        })));
        host.command(Command::Ui(UiCommand::RegisterPanel(dash())));
    }

    fn ui_action(&self, host: &mut dyn SimHost, e: &mut UiActionEvent) {
        host.log(&format!("ui {} {:?}", e.id, e.value));
        if e.id == "probe" {
            host.command(Command::Ui(UiCommand::SetPanelOpen { id: "dash".to_owned(), open: true }));
        }
    }
}

fn probe() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Probe) } }
}

fn owner() -> ModId {
    ModId::new("probe").expect("a valid id")
}

fn boot(dir: &Path) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    choices.set_enabled(owner(), true);
    choices.set_trusted("probe@0.1.0".to_owned(), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { locales: &[], manifest: PROBE, entry: probe }],
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

/// An 800x600 screen with a window standing in for the city view under everything, and the probe running with
/// its UI registered. The shell of this thread starts empty.
fn setup(dir: &Path) -> (Rc<av_win::mgr::WindowManager>, WinRef) {
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let font: Rc<dyn av_win::draw::FontInterface> = av_win::testing::MonoFont::new(6, 12);
    av_win::services::wcm()
        .expect("a control manager")
        .set_system_font(av_win::ctrl_mgr::sys::FONT_DEFAULT, Some(font));
    let city = windows_from_script(
        "<LEGACY clsid=GZWinGen iid=IGZWinGen id=0x00c17e00 area=(0,0,800,600) winflag_visible=yes winflag_enabled=yes>",
        None,
    )
    .remove(0);
    SHELL.with(|shell| *shell.borrow_mut() = Shell::default());
    TABS.with(|tabs| tabs.borrow_mut().clear());
    TAB_PICKED.set(false);
    site::install(site::Session { mods: boot(dir), world: Box::new(CityWorld) });
    site::with_session(|mods, world, out| mods.month(world, &mut MonthEvent { date: Date::default() }, out));
    (wm, city)
}

fn draw(arrived: Vec<Toast>, now: Instant) {
    SHELL.with(|shell| shell.borrow_mut().draw(arrived, now));
}

fn root(wm: &av_win::mgr::WindowManager, id: u32) -> Option<WinRef> {
    wm.get_main_window()?.get_child_window_from_id(id)
}

/// The screen point at the middle of the control of the panel that means `input`.
fn point_of(wm: &av_win::mgr::WindowManager, tab: usize, input: &UiInput) -> (i32, i32) {
    let built = layout::panel(&owner(), &dash(), tab, (784, 500));
    let hit = built.hits.iter().find(|hit| hit.input == *input).unwrap_or_else(|| panic!("no {input:?}"));
    let panel = root(wm, ROOT_PANEL).expect("the panel is on screen");
    let control = panel.get_child_window_from_id_recursive(hit.cid).expect("the control was built");
    let area = control.get_area_absolute();
    ((area.left + area.right) / 2, (area.top + area.bottom) / 2)
}

fn click(wm: &av_win::mgr::WindowManager, (x, y): (i32, i32)) {
    for kind in [msg::MOUSE_DOWN_L, msg::MOUSE_UP_L] {
        wm.process_mouse_message(&mut Message::mouse(kind, x, y, 0, 0));
        wm.process_posted_messages();
    }
}

fn actions() -> Vec<String> {
    site::with_mods(|mods| mods.log_lines("probe").iter().map(|line| (*line).to_owned()).collect()).unwrap_or_default()
}

fn captions(window: &WinRef) -> Vec<String> {
    let mut out = vec![window.win().caption_string()];
    for child in window.win().children().iter() {
        out.extend(captions(child));
    }
    out
}

/// Whether `window` is `ancestor` or inside it.
fn inside(window: &WinRef, ancestor: &WinRef) -> bool {
    let mut at = Some(window.clone());
    while let Some(w) = at {
        if w.win().handle() == ancestor.win().handle() {
            return true;
        }
        at = w.get_parent_win();
    }
    false
}

fn toast(text: &str, seconds: f32) -> Toast {
    Toast { owner: owner(), text: text.to_owned(), seconds }
}

/// Behaviour: the strip and the open panel are built from what the mod registered; a click on the toolbar
/// button, a button, a toggle, a tab and the close button goes through the window manager to the control and
/// reaches the owner as the matching `UiAction`; the windows follow (the toggle shows its new state, the other tab
/// shows, the closed panel is gone, the toolbar button brings it back).
/// Why: port-only; this is the whole way from the player's click to `Hook::UiAction` and back to the screen.
#[test]
fn clicks_on_the_strip_and_the_panel_reach_the_owner_and_the_windows_follow() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (wm, _city) = setup(dir.path());
    let now = Instant::now();
    draw(Vec::new(), now);
    let strip = root(&wm, ROOT_TOOLBAR).expect("the strip is on screen");
    let panel = root(&wm, ROOT_PANEL).expect("the open panel is on screen");
    let (strip_area, panel_area) = (strip.get_area_absolute(), panel.get_area_absolute());
    assert_eq!((strip_area.right, strip_area.top), (800 - MARGIN, MARGIN), "top right corner");
    assert!(panel_area.top >= strip_area.bottom + MARGIN && panel_area.right == 800 - MARGIN, "under the strip");
    assert!(captions(&panel).iter().any(|c| c == "Dashboard"), "{:?}", captions(&panel));
    assert!(captions(&panel).iter().any(|c| c == "Go now"));
    assert!(!captions(&panel).iter().any(|c| c == "Second page"), "the second tab does not show yet");

    let (panel_id, go) = widget("go");
    click(&wm, point_of(&wm, 0, &UiInput::Button { panel: panel_id, widget: go }));
    assert_eq!(actions(), ["ui dash/go None"]);

    let (panel_id, on) = widget("on");
    let toggle = UiInput::Toggle { panel: panel_id, widget: on };
    click(&wm, point_of(&wm, 0, &toggle));
    assert_eq!(actions().last().map(String::as_str), Some("ui dash/on Some(Bool(true))"));
    draw(Vec::new(), now);
    let panel = root(&wm, ROOT_PANEL).expect("the panel was rebuilt");
    let built = layout::panel(&owner(), &dash(), 0, (784, 500));
    let box_id = built.hits.iter().find(|hit| hit.input == toggle).expect("the toggle").cid;
    assert!(av_win::controls::utils::get_button_toggle_state(&*panel, box_id), "the checkbox shows the new state");

    click(&wm, point_of(&wm, 0, &UiInput::SelectTab { panel: "dash".to_owned(), tab: "two".to_owned() }));
    assert_eq!(actions().last().map(String::as_str), Some("ui dash Some(Text(\"two\"))"));
    draw(Vec::new(), now);
    let panel = root(&wm, ROOT_PANEL).expect("the panel was rebuilt");
    assert!(captions(&panel).iter().any(|c| c == "Second page"), "{:?}", captions(&panel));
    assert!(!captions(&panel).iter().any(|c| c == "Go now"));

    click(&wm, point_of(&wm, 1, &UiInput::ClosePanel { panel: "dash".to_owned() }));
    assert_eq!(actions().last().map(String::as_str), Some("ui dash Some(Bool(false))"));
    draw(Vec::new(), now);
    assert!(root(&wm, ROOT_PANEL).is_none(), "the closed panel is gone");
    let strip = root(&wm, ROOT_TOOLBAR).expect("the strip stays");

    let area = strip.get_area_absolute();
    click(&wm, ((area.left + area.right) / 2, (area.top + area.bottom) / 2));
    assert_eq!(actions().last().map(String::as_str), Some("ui probe None"));
    draw(Vec::new(), now);
    let panel = root(&wm, ROOT_PANEL).expect("the toolbar button opened the panel again");
    assert!(captions(&panel).iter().any(|c| c == "Second page"), "it still shows the tab the player picked");
    site::uninstall();
}

/// Behaviour: every point of the strip and of a panel (a control, a label, the bare background) is taken by the
/// mods' window, not by the window under it; the toast banner lets the point through.
/// Why: the city view's tools and the mods' `MouseInput` act on a click only when the cursor hit test
/// (`GetChildWindowFromCursorPoint`) answers the city view, so a click on a panel must never build on the terrain.
#[test]
fn a_point_on_a_panel_is_the_panels_and_a_toast_lets_it_through() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (wm, city) = setup(dir.path());
    let now = Instant::now();
    draw(vec![toast("Curve dropped", 3.0)], now);
    let main = wm.get_main_window().expect("a main window");
    let under = |x: i32, y: i32| main.get_child_window_from_cursor_point(x, y).expect("a window at the point");
    let panel = root(&wm, ROOT_PANEL).expect("the panel is on screen");
    let strip = root(&wm, ROOT_TOOLBAR).expect("the strip is on screen");
    let banner = root(&wm, ROOT_TOASTS).expect("the banner is on screen");
    let area = panel.get_area_absolute();
    for (x, y) in [
        (area.left + 1, area.top + 1),
        (area.left + 20, area.top + 14),
        ((area.left + area.right) / 2, area.bottom - 2),
        (area.right - 1, area.bottom - 1),
    ] {
        assert!(inside(&under(x, y), &panel), "({x}, {y}) of the panel");
    }
    let strip_area = strip.get_area_absolute();
    assert!(inside(&under(strip_area.left + 1, strip_area.top + 1), &strip));
    assert!(inside(&under(area.left - 4, area.bottom + 4), &city), "beside the panel: the city view");
    let banner_area = banner.get_area_absolute();
    let middle = ((banner_area.left + banner_area.right) / 2, (banner_area.top + banner_area.bottom) / 2);
    assert!(captions(&banner).iter().any(|c| c == "Curve dropped"));
    assert!(inside(&under(middle.0, middle.1), &city), "under the banner: still the city view");
    site::uninstall();
}

/// Behaviour: a toast is on screen, centred at the top, for its seconds; a later one joins it; when the last one's
/// time is over the banner is gone.
/// Why: port-only; `ShowToast { text, seconds }`.
#[test]
fn the_banner_shows_each_toast_for_its_seconds() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (wm, _city) = setup(dir.path());
    let start = Instant::now();
    let after = |seconds: f32| start + Duration::from_secs_f32(seconds);
    draw(Vec::new(), start);
    assert!(root(&wm, ROOT_TOASTS).is_none(), "no toast, no banner");
    draw(vec![toast("first", 1.0)], start);
    let banner = root(&wm, ROOT_TOASTS).expect("the banner is on screen");
    let area = banner.get_area_absolute();
    assert_eq!(area.left + area.right, 800, "centred");
    assert_eq!(area.top, MARGIN);
    draw(vec![toast("second", 2.0)], after(0.5));
    let lines = captions(&root(&wm, ROOT_TOASTS).expect("the banner"));
    assert!(lines.iter().any(|c| c == "first") && lines.iter().any(|c| c == "second"), "{lines:?}");
    draw(Vec::new(), after(1.2));
    let lines = captions(&root(&wm, ROOT_TOASTS).expect("the banner"));
    assert!(!lines.iter().any(|c| c == "first") && lines.iter().any(|c| c == "second"), "{lines:?}");
    draw(Vec::new(), after(2.6));
    assert!(root(&wm, ROOT_TOASTS).is_none(), "the last toast's time is over");
    site::uninstall();
}

/// Behaviour: the windows are rebuilt only when what they show changed, and all of them go when the frame finds no
/// city view (or no running mod).
/// Why: port-only; an idle panel must cost nothing per frame, and the mods' UI belongs to the city view.
#[test]
fn an_unchanged_ui_is_left_alone_and_leaving_the_city_clears_it() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (wm, _city) = setup(dir.path());
    let now = Instant::now();
    draw(vec![toast("hello", 5.0)], now);
    let handles = |wm: &av_win::mgr::WindowManager| -> Vec<Option<u64>> {
        [ROOT_TOOLBAR, ROOT_PANEL, ROOT_TOASTS].iter().map(|id| root(wm, *id).map(|w| w.win().handle())).collect()
    };
    let before = handles(&wm);
    assert!(before.iter().all(Option::is_some), "{before:?}");
    draw(Vec::new(), now + Duration::from_secs(1));
    assert_eq!(handles(&wm), before, "the same windows: nothing was rebuilt");
    // The test has no city view: the frame takes everything down.
    assert_eq!(wanted(false, true, false), Wanted::Nothing);
    frame(Vec::new());
    assert_eq!(handles(&wm), [None, None, None]);
    site::uninstall();
}

/// Behaviour: deterministic runs never get a mod window (their frames stay the game's own); otherwise the mods'
/// UI shows only while a mod runs on an open city view.
/// Why: `framework::clock::deterministic()` runs must stay bit-exact, and a game with no mod enabled is the
/// original's.
#[test]
fn the_ui_shows_only_with_a_running_mod_on_a_city_view_and_never_in_deterministic_runs() {
    assert_eq!(wanted(true, true, true), Wanted::Untouched);
    assert_eq!(wanted(true, false, false), Wanted::Untouched);
    assert_eq!(wanted(false, true, true), Wanted::Shown);
    assert_eq!(wanted(false, false, true), Wanted::Nothing);
    assert_eq!(wanted(false, true, false), Wanted::Nothing);
}

/// Behaviour: the roots of the strip, the panels and the toast banner have no private buffer: they draw straight
/// to the screen on every frame.
/// Why: the city view repaints the whole screen every frame; a buffered root is painted once, counts as clean from
/// then on and never comes back on top, so the toolbar button was on screen for one frame only.
#[test]
fn the_roots_draw_straight_to_the_screen_every_frame() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (wm, _city) = setup(dir.path());
    draw(vec![toast("hello", 5.0)], Instant::now());
    for id in [ROOT_TOOLBAR, ROOT_PANEL, ROOT_TOASTS] {
        let window = root(&wm, id).expect("on screen");
        assert!(!window.get_flag(av_win::flags::PRIVATE_BUFFER), "{id:#x} is buffered");
        assert!(window.get_private_buffer().is_none(), "{id:#x} has a buffer");
    }
    site::uninstall();
}

/// Behaviour: building the strip, a panel or the banner leaves the keyboard where it was.
/// Why: a new window takes the keyboard when it is made; the mods' keys are heard only while the city view has it,
/// so with the keyboard on the strip a mod's shortcut went to the game's own key instead.
#[test]
fn building_the_windows_leaves_the_keyboard_on_the_city_view() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (wm, city) = setup(dir.path());
    wm.set_focus(Some(&city));
    draw(vec![toast("hello", 5.0)], Instant::now());
    assert!(root(&wm, ROOT_TOOLBAR).is_some() && root(&wm, ROOT_PANEL).is_some() && root(&wm, ROOT_TOASTS).is_some());
    let focus = wm.get_focus().map(|w| w.win().handle());
    assert_eq!(focus, Some(city.win().handle()));
    site::uninstall();
}

/// Behaviour: the strip keeps clear of a game window in the top right corner (it sits to its left) and goes back to
/// the corner when that window is gone; a window as large as the screen (the city view) is not in its way.
/// Why: the tutorial window and the game's message boxes open in that corner and would hide the toolbar button or
/// be hidden by it.
#[test]
fn the_strip_keeps_clear_of_a_game_window_in_its_corner() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let (wm, _city) = setup(dir.path());
    let now = Instant::now();
    draw(Vec::new(), now);
    let right = |wm: &av_win::mgr::WindowManager| root(wm, ROOT_TOOLBAR).expect("the strip").get_area_absolute().right;
    assert_eq!(right(&wm), 800 - MARGIN);
    let tutorial = windows_from_script(
        "<LEGACY clsid=GZWinGen iid=IGZWinGen id=0x00c17e01 area=(600,4,800,200) winflag_visible=yes winflag_enabled=yes>",
        None,
    )
    .remove(0);
    draw(Vec::new(), now);
    assert_eq!(right(&wm), 600 - MARGIN, "left of the game's window");
    assert_eq!(root(&wm, ROOT_TOOLBAR).expect("the strip").get_area_absolute().top, MARGIN);
    let panel = root(&wm, ROOT_PANEL).expect("the panel").get_area_absolute();
    assert!(panel.right <= 600 - MARGIN, "the panel follows the strip: {panel:?}");
    tutorial.hide_window();
    draw(Vec::new(), now);
    assert_eq!(right(&wm), 800 - MARGIN, "back in the corner");
    site::uninstall();
}

/// Behaviour: where the strip goes: the top right corner, moved left past every window in its way; the corner
/// again when there is no room on the left.
/// Why: port-only; see `the_strip_keeps_clear_of_a_game_window_in_its_corner`.
#[test]
fn the_strips_place_is_left_of_what_is_in_its_way() {
    use framework::math::Rect;
    let screen = (800, 600);
    assert_eq!(strip_left(screen, (100, 34), &[]), 692);
    assert_eq!(strip_left(screen, (100, 34), &[Rect::new(600, 4, 800, 200)]), 492);
    assert_eq!(strip_left(screen, (100, 34), &[Rect::new(600, 4, 800, 200), Rect::new(450, 0, 560, 60)]), 342);
    assert_eq!(strip_left(screen, (100, 34), &[Rect::new(600, 100, 800, 200)]), 692, "below the strip");
    assert_eq!(strip_left(screen, (100, 34), &[Rect::new(50, 0, 800, 60)]), 692, "no room on the left");
}
