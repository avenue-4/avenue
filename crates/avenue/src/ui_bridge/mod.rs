//! The game's side of the HTML HUD (`avenue-ui` drawn by `avenue-ui-blitz`).
//!
//! Opt-in: on only when `AVENUE_HTML_UI=<theme>` or `--ui-theme <theme>` names a theme. The native classic UI is the
//! default; no value, `classic`, an empty value or a deterministic run leave everything as it is:
//! no document, no painter, no watcher and no window exist, and [`frame`] returns after one flag read.
//!
//! The HUD stands over one [`Scene`]: a city's view (`scene = "city"`) or the region screen (`scene = "region"`).
//! Entering or leaving a city shuts the HUD of one scene and opens the other's.
//!
//! When on, the game's own UI never reaches the screen: from the boot on ([`gate_classic_ui`]) the window manager
//! draws and gives input only to the game world (the city's view, the region's own windows) and the HUD; the classic
//! panels and dialogs still exist and run, and the HUD's modules read them (see `classic`).
//!
//! Once per drawn frame [`frame`]:
//! - reads the city or the region into a [`UiStateSnapshot`] and hands it to the session, which renders only what
//!   changed; an open game dialog is mirrored there and answered through its own buttons;
//! - paints the damaged part of the HUD and uploads it to the compositor's HUD layer, over the 3D world in a city
//!   and over the UI layer (where the region is drawn) in the region;
//! - draws the game's minimap into the `<av-view name="minimap">` region.
//!
//! Input reaches the HUD the way it reaches any game window: a transparent child of the scene's window, as large
//! as it, that claims a point only where the HUD's hit test finds an element. Everywhere else the point is the
//! scene's, so pans, zooms, rotations, tools and the region's own clicks work exactly as without the HUD, on every
//! platform.
//!
//! What the HUD asks of the game is a [`UiCall`]; each runs through the command or view call the classic buttons
//! use.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use av_iface::prelude::ctx;
use av_ui::win_region_screen::{REGION_SCREEN_ID, WinRegionScreen};
use av_win::WinRef;
use avenue_ui::QueryNode;
use framework::cast::*;

use crate::view3_d_win::View3DWin;

mod advisors;
mod budget;
mod build;
mod city;
mod classic;
mod compat;
/// `pub(crate)` for the mod command evidence (`mod_world::tests_live_commands` reads the HUD's mod snapshot).
pub(crate) mod extras;
pub mod faces;
mod game;
mod hud;
mod layout;
mod map_draw;
mod media;
mod minimap;
/// The mods' panel controls; the city reads them after `extras`, which fills the mods' keys and panels.
mod mod_settings;
mod mod_ui;
mod pictures;
pub mod preview;
mod query;
/// `pub(crate)` for the mod command evidence (`mod_world::tests_live_commands` reads the region's mod slots).
pub(crate) mod region;
mod views;
mod watch;

use hud::HudWin;

/// Names the theme: `classic` (or unset) keeps the game's own panels.
pub const THEME_ENV: &str = "AVENUE_HTML_UI";
/// A theme folder to load over the built-in theme and to watch for changes.
pub const THEME_DIR_ENV: &str = "AVENUE_HTML_UI_DIR";
/// The HUD theme that ships with the game (`--ui-theme default`, or its older name `console`); opened only when
/// something names it.
pub const DEFAULT_THEME: &str = avenue_ui::DEFAULT_THEME;
/// The theme name that means "no HTML HUD".
pub const CLASSIC: &str = "classic";

/// What names the theme: nothing yet (the environment is read on first use), or the choice of `select`, `force` or
/// `disable`, which may be none.
static REQUESTED: Mutex<Option<Option<String>>> = Mutex::new(None);
/// The theme an enabled UI mod names, used while nothing else chose one.
static MOD_THEME: Mutex<Option<String>> = Mutex::new(None);
/// The folder holding that UI mod's theme files, when the mod ships them (a built-in theme has none).
static MOD_THEME_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
/// Whether a deterministic run (a test) opted in to the HUD with [`force`].
static FORCED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// The open HUD, if any.
    static HUD: RefCell<Option<Rc<HudWin>>> = const { RefCell::new(None) };
    /// The most recent calls the HUD made to the game, oldest first.
    static CALLS: RefCell<VecDeque<CallRecord>> = const { RefCell::new(VecDeque::new()) };
}

/// How many calls [`recent_calls`] remembers.
const CALL_LOG_CAPACITY: usize = 256;

/// One call the HUD asked of the game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallRecord {
    /// The call's name in the theme (`sim.setSpeed`, `tool.select`, ...).
    pub name: String,
    /// What the HUD stood over: `city` or `region`.
    pub scene: &'static str,
    /// Whether the game ran it; false for a call the game has no wiring for.
    pub wired: bool,
}

/// The calls the HUD made to the game, oldest first (the last few hundred).
#[must_use]
pub fn recent_calls() -> Vec<CallRecord> {
    CALLS.with_borrow(|log| log.iter().cloned().collect())
}

/// Forgets the remembered calls.
pub fn clear_calls() {
    CALLS.with_borrow_mut(VecDeque::clear);
}

fn record_call(name: &str, scene: &'static str, wired: bool) {
    CALLS.with_borrow_mut(|log| {
        if log.len() == CALL_LOG_CAPACITY {
            log.pop_front();
        }
        log.push_back(CallRecord { name: name.to_owned(), scene, wired });
    });
}

/// The theme a setting asks for: none (the native classic UI) for no value, an empty one or `classic`. The HTML HUD
/// is an opt-in: a theme must be named by `--ui-theme`, `AVENUE_HTML_UI` or an installed UI-theme mod.
#[must_use]
pub fn theme_of(value: Option<&str>) -> Option<String> {
    let value = value?;
    let value = value.trim();
    (!value.is_empty() && !value.eq_ignore_ascii_case(CLASSIC)).then(|| value.to_owned())
}

/// The command line's choice (`--ui-theme`), which wins over the environment. Call before the first frame.
pub fn select(theme: &str) {
    *REQUESTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(theme_of(Some(theme)));
}

/// Opts a deterministic run (an end-to-end test) in to the HTML HUD with the named theme. Deterministic runs keep
/// the classic UI otherwise.
pub fn force(theme: &str) {
    select(theme);
    FORCED.store(true, Ordering::Relaxed);
}

/// Takes back [`force`]: a deterministic run is classic again. A live run may stop the HUD the same way with
/// [`disable`].
pub fn clear_force() {
    FORCED.store(false, Ordering::Relaxed);
}

/// Whether [`force`] opted this run in.
#[must_use]
pub fn forced() -> bool {
    FORCED.load(Ordering::Relaxed)
}

/// Turns the HUD off for good, at run time: the HUD closes and the game's own UI is drawn and clickable again, as if
/// no theme had been named. [`select`] or [`force`] and [`gate_classic_ui`] bring it back.
pub fn disable() {
    clear_force();
    *REQUESTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(None);
    close();
    classic::uninstall_gate();
}

/// The theme the command line or the environment named, if either did: `Some(None)` for an explicit `classic` (or
/// an empty value), which wins over a UI mod just like a named theme does.
fn explicit() -> Option<Option<String>> {
    if let Some(choice) = REQUESTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
        return Some(choice);
    }
    let value = std::env::var(THEME_ENV).ok().filter(|v| !v.trim().is_empty())?;
    Some(theme_of(Some(&value)))
}

/// Whether the command line or the environment chose a theme, `classic` included.
#[must_use]
pub fn has_override() -> bool {
    explicit().is_some()
}

fn requested() -> Option<String> {
    // `--vanilla`: always the original's UI, whatever a flag, the environment or a UI mod names.
    if framework::vanilla::vanilla() {
        return None;
    }
    explicit().unwrap_or_else(|| MOD_THEME.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone())
}

/// Sets the theme the running UI mods name (`None` when no UI mod runs) and the folder with its files (`None` for a
/// built-in theme). It only takes effect while neither the command line nor the environment chose a theme; then the
/// HUD opens, changes theme or folder, or closes, and the classic UI comes back when the mod is gone.
pub fn set_mod_theme(theme: Option<&str>, dir: Option<&Path>) {
    let theme = theme_of(theme);
    let before = (enabled_theme(), theme_dir());
    *MOD_THEME.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = theme;
    *MOD_THEME_DIR.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = dir.map(Path::to_path_buf);
    let after = (enabled_theme(), theme_dir());
    if before == after {
        return;
    }
    close();
    if after.0.is_some() {
        classic::install_gate();
    } else {
        classic::uninstall_gate();
    }
}

/// The folder the HUD's theme is loaded from instead of the built-in one: [`THEME_DIR_ENV`] when it names a folder,
/// else the folder of the UI mod's theme while no theme was chosen on the command line or in the environment.
fn theme_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(THEME_DIR_ENV).map(PathBuf::from).filter(|d| d.is_dir()) {
        return Some(dir);
    }
    if explicit().is_some() {
        return None;
    }
    MOD_THEME_DIR.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

fn enabled_theme() -> Option<String> {
    requested().filter(|_| !framework::clock::deterministic() || forced())
}

/// Whether the HTML HUD is in use in this run.
#[must_use]
pub fn enabled() -> bool {
    requested().is_some() && (!framework::clock::deterministic() || forced())
}

/// Keeps the game's own UI off the screen and away from the input while the HUD is in use. Call once, after the game
/// has initialised its window manager and before its first frame; does nothing in a run without the HUD. Either way
/// the classic region panel gets Avenue's button for restoring a backup.
pub fn gate_classic_ui() {
    region::install_classic_extras();
    if enabled() {
        classic::install_gate();
    }
}

/// Once per drawn frame, before the frame is committed: opens, updates or closes the HUD. `scale` is the number of
/// physical pixels a logical one takes, `dt` the seconds since the last frame.
pub fn frame(scale: u32, dt: f32) {
    drive(scale, dt, crate::platform::frame::compositor().as_deref());
    note_text_focus();
}

/// [`frame`] for a run without a GPU (an end-to-end test): the HUD opens, lays out and takes input as usual, and
/// nothing is uploaded. Only for a run that opted in with [`force`]; any other run stays as it is.
pub fn frame_without_compositor(scale: u32, dt: f32) {
    if forced() {
        drive(scale, dt, None);
        note_text_focus();
    } else {
        frame(scale, dt);
    }
}

/// Tells the window whether a field of the HUD has the keyboard, so that it takes text input only then
/// ([`crate::platform::text_input`]).
fn note_text_focus() {
    let editing = HUD.with_borrow(|hud| hud.as_ref().is_some_and(|hud| hud.editing()));
    crate::platform::text_input::set_hud_focus(editing);
}

fn drive(scale: u32, dt: f32, comp: Option<&graphic::wgpu_driver::compositor::Compositor>) {
    if !enabled() {
        close();
        return;
    }
    let (Some(theme), Some(scene)) = (requested(), scene()) else {
        close();
        return;
    };
    if comp.is_none() && !forced() {
        close();
        return;
    }
    let hud = HUD.with_borrow(Clone::clone).filter(|h| h.scene.is(&scene));
    let hud = match hud {
        Some(hud) => hud,
        None => {
            close();
            let Some(hud) = HudWin::open(&scene, &theme, scale.max(1)) else { return };
            if let Some(comp) = comp {
                comp.set_hud_over_ui(matches!(scene, Scene::Region(_)));
            }
            HUD.set(Some(hud.clone()));
            hud
        }
    };
    hud.update(comp, scale.max(1), dt);
}

/// Removes the HUD. Nothing to do when it is not up.
fn close() {
    close_with(true);
}

/// Removes the HUD; `give_back` is false for a screen that is being destroyed.
fn close_with(give_back: bool) {
    let Some(hud) = HUD.take() else { return };
    hud.shut(give_back);
    if let Some(comp) = crate::platform::frame::compositor() {
        comp.set_hud(None);
        comp.set_hud_over_ui(false);
    }
}

/// A screen is about to be destroyed (a region to a city, a city to the region, a region switch, a tutorial reset):
/// closes the HUD, removes its overlay and key filters and clears the compositor's HUD layer. The dying screen is
/// not given anything back.
pub fn screen_closing() {
    close_with(false);
}

/// What the HUD stands over.
#[derive(Clone)]
pub(super) enum Scene {
    /// A city's view, once the city is loaded and its panels exist.
    City(Rc<View3DWin>),
    /// The region screen, once its map is up.
    Region(Rc<WinRegionScreen>),
}

impl Scene {
    /// The scene's name in the call log.
    pub(super) fn name(&self) -> &'static str {
        match self {
            Scene::City(_) => "city",
            Scene::Region(_) => "region",
        }
    }

    /// The window the HUD is a child of.
    pub(super) fn window(&self) -> WinRef {
        match self {
            Scene::City(view) => view.clone(),
            Scene::Region(screen) => screen.clone(),
        }
    }

    /// Whether both are the same window.
    fn is(&self, other: &Scene) -> bool {
        match (self, other) {
            (Scene::City(a), Scene::City(b)) => Rc::ptr_eq(a, b),
            (Scene::Region(a), Scene::Region(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// The scene the game shows now: a city's view, else the region screen; none while one is loading.
fn scene() -> Option<Scene> {
    city_view().map(Scene::City).or_else(|| region_screen().map(Scene::Region))
}

/// The city's view window, once a city is loaded and its panels exist.
fn city_view() -> Option<Rc<View3DWin>> {
    ctx().try_city()?;
    let view = View3DWin::concrete(&ctx().try_view3d()?)?;
    let ready = view.main_panel.borrow().is_some() && view.progress_screen.borrow().is_none();
    ready.then_some(view)
}

/// The region screen, once it is the game's screen and its map is up.
pub(super) fn region_screen() -> Option<Rc<WinRegionScreen>> {
    let window = crate::sl::win_app()?.current_screen.borrow().clone()?;
    if window.get_id() != REGION_SCREEN_ID {
        return None;
    }
    let screen = WinRegionScreen::concrete(&window)?;
    let ready = screen.region_view.borrow().is_some();
    ready.then_some(screen)
}

// ---- For the QA tools ----------------------------------------------------------------------------------------------

/// What the QA tools read of the HUD.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub theme: String,
    pub backend: &'static str,
    /// The layer's size in physical pixels.
    pub size: (u32, u32),
    pub scale: u32,
    /// How many times the tree was rendered: it only moves when the state changes.
    pub renders: u64,
    /// The problems of the theme files and templates, one line each.
    pub errors: Vec<String>,
    /// Frames the HUD was updated in, and how many of them painted something.
    pub frames: u64,
    pub paints: u64,
    /// The mean cost of a frame's whole update (state, layout, paint, upload) and of a painting frame's paint
    /// alone, in microseconds.
    pub update_us: u64,
    pub paint_us: u64,
}

/// The HUD's status; None when it is not up.
#[must_use]
pub fn status() -> Option<Status> {
    let hud = HUD.with_borrow(Clone::clone)?;
    let session = hud.session.try_borrow().ok()?;
    let (_, _, scale) = hud.size.get();
    let layer = hud.layer.borrow();
    let cost = hud.cost.get();
    Some(Status {
        theme: session.themes().id().to_owned(),
        backend: avenue_ui::UiBackend::name(session.backend()),
        size: (layer.width, layer.height),
        scale,
        renders: session.renders(),
        errors: session.errors().iter().map(ToString::to_string).collect(),
        frames: cost.frames,
        paints: cost.paints,
        update_us: mean_us(cost.update, cost.frames),
        paint_us: mean_us(cost.paint, cost.paints),
    })
}

fn mean_us(total: Duration, count: u64) -> u64 {
    if count == 0 { 0 } else { (total.as_micros() / u128::from(count)).trunc::<u64>() }
}

/// What the HUD's frames cost since it opened.
#[derive(Clone, Copy, Default)]
pub(super) struct Cost {
    pub(super) frames: u64,
    pub(super) paints: u64,
    pub(super) update: Duration,
    pub(super) paint: Duration,
}

/// The HUD's elements matching a CSS selector, rectangles in the game's logical screen pixels.
pub fn query(selector: &str) -> Result<Vec<QueryNode>, String> {
    let hud = HUD.with_borrow(Clone::clone).ok_or("the HTML HUD is not up (start with --ui-theme)")?;
    let mut nodes = hud.session.try_borrow_mut().map_err(|_| "the HUD is busy")?.query(selector);
    let (mut x, mut y) = (0, 0);
    hud.scene.window().window_to_screen_coordinates(&mut x, &mut y);
    for node in &mut nodes {
        node.rect.x += x.to_f32_lossy();
        node.rect.y += y.to_f32_lossy();
    }
    Ok(nodes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: in vanilla mode no theme is requested, even one a UI mod names, so the classic UI stays.
    /// Why: port-only; `--vanilla` is the original's UI.
    #[test]
    fn vanilla_requests_no_theme() {
        let _switches = hold_switches();
        set_mod_theme(Some("console"), None);
        let before = requested();
        let _g = framework::vanilla::force_vanilla(true);
        assert_eq!(requested(), None);
        assert!(!enabled());
        drop(_g);
        assert_eq!(requested(), before);
        set_mod_theme(None, None);
    }

    /// The native classic UI is the default: nothing named, `classic` or an empty value never builds a document or a
    /// painter; naming a theme opts the HTML HUD in.
    #[test]
    fn unset_means_classic_and_a_named_theme_opts_in() {
        assert_eq!(theme_of(None), None);
        assert_eq!(DEFAULT_THEME, "default");
        assert_eq!(theme_of(Some("default")), Some("default".to_owned()));
        assert_eq!(theme_of(Some("console")), Some("console".to_owned()));
        assert_eq!(theme_of(Some("")), None);
        assert_eq!(theme_of(Some("  ")), None);
        assert_eq!(theme_of(Some("classic")), None);
        assert_eq!(theme_of(Some("Classic")), None);
        assert_eq!(theme_of(Some("modern-l")), Some("modern-l".to_owned()));
    }

    /// The HUD switches are process-wide and the tests run in parallel: a test that changes them holds this lock, so
    /// it never sees another test's theme.
    static SWITCHES: Mutex<()> = Mutex::new(());

    /// Takes [`SWITCHES`]; a test that failed while holding it does not fail the others.
    fn hold_switches() -> std::sync::MutexGuard<'static, ()> {
        SWITCHES.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Runs `body` on a window manager of its own, alone among the tests that change the process-wide HUD switches,
    /// and puts the switches back as they were.
    fn with_manager(body: impl FnOnce()) {
        let _switches = hold_switches();
        let (_wm, _gs) = av_win::testing::setup(800, 600);
        body();
        classic::uninstall_gate();
        *REQUESTED.lock().unwrap() = None;
        *MOD_THEME.lock().unwrap() = None;
        *MOD_THEME_DIR.lock().unwrap() = None;
        clear_force();
    }

    /// A deterministic run is classic however a theme is named, until a test opts in with `force`; `clear_force`
    /// and `disable` take it back.
    #[test]
    fn a_deterministic_run_only_shows_the_hud_when_forced() {
        let _guard = framework::clock::deterministic_on_this_thread(true);
        with_manager(|| {
            select("console");
            assert!(!enabled(), "naming a theme is not enough in a deterministic run");
            force("console");
            assert!(forced() && enabled());
            clear_force();
            assert!(!forced() && !enabled());
            force("console");
            disable();
            assert!(!forced() && !enabled());
            select("classic");
            assert!(!enabled());
        });
    }

    /// Classic -> HUD on -> HUD off puts the game's own UI back: no window gate, its dialogs for questions, and no
    /// question key filter on the manager.
    #[test]
    fn disabling_the_hud_restores_the_classic_ui() {
        with_manager(|| {
            assert!(av_win::services::wm().is_some(), "the window manager");
            assert!(!classic::gated() && !av_win::question::hosted(), "classic is the start");
            force("console");
            classic::install_gate();
            assert!(classic::gated() && av_win::question::hosted(), "the gate stands while the HUD is on");
            assert!(classic::keys_installed());
            disable();
            assert!(!classic::gated(), "every window is drawn and clickable again");
            assert!(!av_win::question::hosted(), "questions are the game's dialogs again");
            assert!(!classic::keys_installed(), "the question keys are off");
            disable();
            assert!(!classic::gated(), "a second disable changes nothing");
        });
    }

    /// An explicit choice (even `classic`) blocks the theme a UI mod names; with no choice the mod's theme opens the
    /// HUD, and when the mod goes the classic UI is back.
    #[test]
    fn a_ui_mod_picks_the_theme_only_without_an_explicit_choice() {
        with_manager(|| {
            if std::env::var_os(THEME_ENV).is_some() {
                return;
            }
            assert!(!has_override() && !enabled());
            set_mod_theme(Some("console"), None);
            assert!(enabled() && requested().as_deref() == Some("console"));
            assert!(classic::gated(), "the HUD took the window gate");
            set_mod_theme(None, None);
            assert!(!enabled() && !classic::gated(), "classic is back");
            select("classic");
            assert!(has_override());
            set_mod_theme(Some("console"), None);
            assert!(!enabled(), "an explicit classic blocks the mod");
            *REQUESTED.lock().unwrap() = None;
            select("custom");
            assert_eq!(requested().as_deref(), Some("custom"), "an explicit theme beats the mod's");
        });
    }

    /// Writes a third-party theme folder `id` (a manifest, a stylesheet and a template) under `root`.
    fn write_theme(root: &std::path::Path, id: &str) -> PathBuf {
        let dir = root.join("ui").join(id);
        std::fs::create_dir_all(dir.join("templates")).unwrap();
        std::fs::write(
            dir.join("theme.toml"),
            format!("id = \"{id}\"\nname = \"Third party\"\nversion = \"0.1.0\"\nkind = \"ui-theme\"\ncss = [\"theme.css\"]\n"),
        )
        .unwrap();
        std::fs::write(dir.join("theme.css"), ":root { --av-accent: red; }").unwrap();
        std::fs::write(dir.join("templates/status-bar.html"), "<div class=\"x\"></div>").unwrap();
        dir
    }

    /// Behaviour: a UI mod's theme folder is handed to the HUD together with its name; a different folder for the
    /// same name changes what is opened, and a theme chosen on the command line wins over the mod's folder. The
    /// folder's theme loads under the mod's own id with no "no built-in theme" fallback.
    /// Why: port-only; a third-party `.citymod` theme must show instead of the default theme.
    #[test]
    fn a_mod_theme_folder_reaches_the_hud() {
        with_manager(|| {
            if std::env::var_os(THEME_ENV).is_some() || std::env::var_os(THEME_DIR_ENV).is_some() {
                return;
            }
            let root = tempfile::tempdir().unwrap();
            let (first, second) =
                (write_theme(root.path(), "custom_x"), write_theme(&root.path().join("b"), "custom_x"));
            set_mod_theme(Some("custom_x"), Some(&first));
            assert_eq!(theme_dir().as_deref(), Some(first.as_path()));
            set_mod_theme(Some("custom_x"), Some(&second));
            assert_eq!(theme_dir().as_deref(), Some(second.as_path()), "the same name from another folder");
            let themes = watch::load_themes("custom_x", theme_dir().as_deref());
            assert_eq!(themes.id(), "custom_x");
            assert!(themes.errors.is_empty(), "{:?}", themes.errors);
            assert!(!hud::is_builtin_source(theme_dir().as_deref()));
            set_mod_theme(None, None);
            assert_eq!(theme_dir(), None);
            select("classic");
            set_mod_theme(Some("custom_x"), Some(&first));
            assert_eq!(theme_dir(), None, "an explicit choice keeps the mod's folder out");
        });
    }

    /// Behaviour: a folder theme that declares the built-in id (`default`, or its older name `console`) still loads as
    /// a folder, so it is not the built-in theme and the calls that destroy data are refused for it.
    /// Why: port-only; trust must follow where the theme was loaded from, not an id the theme writes for itself.
    #[test]
    fn a_folder_theme_cannot_pass_as_the_builtin_default() {
        for id in [DEFAULT_THEME, avenue_ui::CONSOLE_ALIAS] {
            let root = tempfile::tempdir().unwrap();
            let dir = write_theme(root.path(), id);
            let themes = watch::load_themes(id, Some(&dir));
            assert_eq!(themes.id(), id, "the folder claims the built-in id");
            assert!(!hud::is_builtin_source(Some(&dir)));
            assert!(hud::is_builtin_source(None));
            assert!(!region::destructive_calls_allowed(Some(hud::is_builtin_source(Some(&dir)))));
        }
    }

    /// Behaviour: `--ui-theme default` names the built-in default theme: the HUD it opens loads the theme built into
    /// the game, with no error and no fallback, and `--ui-theme console` (the theme's older name) opens the same one.
    /// Why: port-only; `default` is the name players and theme authors use for the game's own HUD theme.
    #[test]
    fn the_default_theme_flag_loads_the_built_in_default_theme() {
        with_manager(|| {
            if std::env::var_os(THEME_DIR_ENV).is_some() {
                return;
            }
            select("default");
            assert_eq!(requested().as_deref(), Some(DEFAULT_THEME));
            assert_eq!(theme_dir(), None, "the built-in theme has no folder");
            let themes = watch::load_themes(&requested().unwrap(), theme_dir().as_deref());
            assert_eq!(themes.errors, Vec::new());
            assert_eq!(themes.id(), DEFAULT_THEME);
            assert!(hud::is_builtin_source(theme_dir().as_deref()));
            assert!(avenue_ui::ThemeSet::is_builtin(DEFAULT_THEME));
            let older = watch::load_themes("console", None);
            assert_eq!(older.errors, Vec::new());
            assert_eq!(older.id(), DEFAULT_THEME, "`console` is the default theme's older name");
            assert_eq!(older.stylesheets(), themes.stylesheets());
        });
    }

    /// The call log keeps the latest calls, oldest first, with whether the game ran each.
    #[test]
    fn the_call_log_is_a_ring_of_the_latest_calls() {
        clear_calls();
        for i in 0..CALL_LOG_CAPACITY + 3 {
            record_call("sim.setSpeed", "city", i % 2 == 0);
        }
        record_call("tool.select", "region", false);
        let calls = recent_calls();
        assert_eq!(calls.len(), CALL_LOG_CAPACITY);
        assert_eq!(calls.last().map(|c| (c.name.as_str(), c.scene, c.wired)), Some(("tool.select", "region", false)));
        clear_calls();
        assert!(recent_calls().is_empty());
    }
}
