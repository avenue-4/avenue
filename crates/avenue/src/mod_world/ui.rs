//! This exists only in Avenue: the running mods' in-game UI on the city view: the toolbar strip
//! (`RegisterToolbarButton`), the open panels (`RegisterPanel`, `SetPanelOpen`) and the toast banner (`ShowToast`).
//! No original function matches this layer (the original has no mods).
//!
//! It is drawn the game's own way (docs/MODDING-UI-STANDARD.md): each element is a UI script ([`layout`]) the
//! game's UI script service builds from the retail controls, as a child of the window manager's main window. So
//! the window manager does the hit-testing: a click on a panel, its buttons or the strip goes to that window and
//! never reaches the city view under it (nor the mods' `MouseInput`, which asks the same hit test), while the
//! toast banner lets the mouse through. A click on a control comes back as that control's notification to the
//! window's procedure ([`Clicks`]), which hands the matching `UiInput` to the host (`Mods::ui_input`): the host
//! updates its copy and tells the owner (`Hook::UiAction`).
//!
//! The windows are rebuilt only when the mods' UI changed (`UiState::revision`), the main window was resized or
//! the player picked another tab. Nothing is drawn without a running mod, without a city view, or in deterministic
//! runs.

mod layout;
mod toasts;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Instant;

use av_iface::prelude::ctx;
use av_mods::{Owned, Toast, UiInput, site};
use av_ui::game_preferences::MSG_CONTROL_NOTIFY;
use av_ui::mods_screen::layout::font;
use av_ui::mods_screen::windows_from_script;
use av_win::controls::r#gen as wgen;
use av_win::controls::{btn, text};
use av_win::types::RectExt;
use av_win::win::WinProcInterface;
use av_win::{Message, WinInterface, WinRef};
use avenue_mod_api::ui::{PanelSpec, ToolbarButtonSpec};
use framework::math::Rect;

use layout::{Built, Hit};
use toasts::Toasts;

/// The window message type of a control notification.
const MSG_TYPE_CONTROL: u32 = 3;
/// The root windows' IDs: the toolbar strip, the toast banner, and the panels from [`ROOT_PANEL`] up.
const ROOT_TOOLBAR: u32 = layout::BASE | 0xf000;
const ROOT_TOASTS: u32 = layout::BASE | 0xf001;
const ROOT_PANEL: u32 = layout::BASE | 0xf100;
/// The gap between the screen's edge, the strip and the panels.
const MARGIN: i32 = 8;
/// How far each further open panel is set off from the one before, so its title stays in reach.
const CASCADE: i32 = 28;

thread_local! {
    static SHELL: RefCell<Shell> = RefCell::new(Shell::default());
    /// The tab each panel shows, by (owner, panel id): the tab's id. A panel not listed shows its first tab.
    static TABS: RefCell<BTreeMap<(String, String), String>> = const { RefCell::new(BTreeMap::new()) };
    /// The player picked a tab since the windows were built.
    static TAB_PICKED: Cell<bool> = const { Cell::new(false) };
}

/// The procedure of one root window: what a click on each of its controls means.
struct Clicks {
    /// The root window's handle.
    root: u64,
    hits: Vec<Hit>,
}

impl WinProcInterface for Clicks {
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut Message) -> bool {
        if win.win().handle() != self.root
            || !win.is_visible()
            || msg.msg_type != MSG_TYPE_CONTROL
            || msg.p1 != MSG_CONTROL_NOTIFY
        {
            return false;
        }
        let clicked = u32::try_from(msg.p2 & 0xffff_ffff).ok();
        if let Some(hit) = self.hits.iter().find(|hit| Some(hit.cid) == clicked) {
            act(hit);
        }
        true
    }
}

/// One click on a control: a picked tab is remembered for the next build, the host updates its copy of the element
/// and tells the owner, and the keyboard goes back to the city view (the click gave it to the control, and the
/// mods' keys are only heard while the city view has it).
fn act(hit: &Hit) {
    if let UiInput::SelectTab { panel, tab } = &hit.input {
        TABS.with(|tabs| tabs.borrow_mut().insert((hit.owner.as_str().to_owned(), panel.clone()), tab.clone()));
        TAB_PICKED.set(true);
    }
    site::with_session(|mods, world, out| mods.ui_input(world, &hit.owner, &hit.input, out));
    if let Some(wm) = av_win::services::wm() {
        let view = ctx().try_view3d_win().and_then(|view| view.win().this());
        wm.set_focus(view.as_ref());
    }
}

fn destroy(window: &WinRef) {
    if let Some(wm) = window.get_window_manager() {
        wm.destroy_window(window);
    }
}

/// The fonts of the texts and buttons a script made, and `notify` as the buttons' target. A text that names a font
/// style the game registered already has it; any other gets the default system font. The buttons get the dialogs'
/// body font: the mods' buttons are smaller than the retail push buttons their skin comes from.
fn wire(windows: &[WinRef], notify: &WinRef) {
    let wcm = av_win::services::wcm();
    let default = wcm.as_ref().and_then(|w| w.system_font(av_win::ctrl_mgr::sys::FONT_DEFAULT));
    let body = wcm.as_ref().and_then(|w| w.system_font(font::BODY.cast_signed())).or_else(|| default.clone());
    for window in windows {
        if let Some(button) = btn::as_btn(&**window) {
            use av_win::controls::btn::WinBtnInterface;
            // SetFont lays the button out again (autosize to the caption): the script's area stays.
            let area = window.get_area();
            button.set_font(body.clone());
            window.set_area(area.left, area.top, area.right, area.bottom);
            window.set_notification_target(Some(notify));
        } else if let Some(label) = text::as_text(&**window) {
            use av_win::controls::text::WinTextInterface;
            let styled = label
                .get_font_style()
                .is_some_and(|style| wcm.as_ref().is_some_and(|w| w.system_font(style.cast_signed()).is_some()));
            if !styled {
                label.set_font(default.clone());
            }
        }
    }
}

/// Builds one window of the mods' UI at (x, y) of the main window, in front of the others: a bare root (no title
/// bar, no frame, nothing painted, so it is exactly the script's size) that holds the procedure, and the script's
/// panel as its child. `through` lets the mouse pass. `None` when the UI script service
/// could not build it.
///
/// The root has no private buffer: the city view under it repaints the whole screen every frame, and only a window
/// that draws straight to the screen is drawn again on top of it each time (a buffered one is painted once and
/// then counts as clean). The keyboard stays where it was: a new window takes it when it is made, and the mods'
/// keys are heard only while the city view has it.
fn open(id: u32, (x, y): (i32, i32), built: Built, through: bool) -> Option<WinRef> {
    let mouse = if through { " winflag_ignoremouse=yes" } else { "" };
    let root_script = format!(
        "<LEGACY clsid=GZWinGen iid=IGZWinGen id={id:#010x} area=({x},{y},{},{}) paint=no fill=no titlebar=no closevisible=no minmaxvisible=no gobackvisible=no moveable=no sizeable=no bluebar=no sidebar=no winflag_visible=yes winflag_enabled=yes winflag_pbuff=no{mouse}>",
        x + built.width,
        y + built.height
    );
    let (root, created) = super::keeping_keyboard(|| {
        let root = windows_from_script(&root_script, None).into_iter().next()?;
        let created = windows_from_script(&built.script, Some(&root));
        Some((root, created))
    })?;
    let Some(frame) = wgen::as_win_gen(&*root) else {
        destroy(&root);
        return None;
    };
    wire(&created, &root);
    if let Some(content) = created.first() {
        for (cid, on) in &built.checks {
            av_win::controls::utils::set_button_toggle_state(&**content, *cid, *on);
        }
    }
    frame.set_win_proc(Some(Rc::new(Clicks { root: root.win().handle(), hits: built.hits })));
    root.pull_to_front();
    Some(root)
}

/// The left edge of a strip of `size` on `screen`: against the right margin, moved left past each rectangle of
/// `taken` it would touch; against the right margin again when it would leave the screen on the left.
fn strip_left(screen: (i32, i32), size: (i32, i32), taken: &[Rect]) -> i32 {
    let corner = screen.0 - MARGIN - size.0;
    let mut left = corner;
    // Each pass moves the strip left past one more rectangle, so there are at most as many passes as rectangles.
    for _ in 0..=taken.len() {
        let strip = Rect::new(left - MARGIN, 0, left + size.0 + MARGIN, 2 * MARGIN + size.1);
        let Some(next) = taken.iter().filter(|r| r.overlaps(&strip)).map(|r| r.left - MARGIN - size.0).min() else {
            return left;
        };
        if next < MARGIN {
            return corner;
        }
        left = next;
    }
    corner
}

/// The game's windows the strip keeps clear of: every shown window of the main window that is not one of the
/// mods' own and is smaller than the screen (the city view and the other full-screen layers are under everything).
fn game_windows(screen: (i32, i32)) -> Vec<Rect> {
    let Some(main) = av_win::services::wm().and_then(|wm| wm.get_main_window()) else { return Vec::new() };
    let ours = |id: u32| id == ROOT_TOOLBAR || id == ROOT_TOASTS || (ROOT_PANEL..ROOT_PANEL + 0x100).contains(&id);
    let windows = main.win().children();
    windows
        .iter()
        .filter(|w| w.is_visible() && !ours(w.get_id()))
        .map(|w| w.get_area_absolute())
        .filter(|area| area.right - area.left < screen.0 || area.bottom - area.top < screen.1)
        .collect()
}

/// The size of the window manager's main window.
fn screen() -> Option<(i32, i32)> {
    let main = av_win::services::wm()?.get_main_window()?;
    Some((main.get_w(), main.get_h()))
}

/// The windows on screen and what they were built from.
#[derive(Default)]
struct Shell {
    /// The `UiState` revision and the screen size the strip and the panels were built from.
    built_from: Option<(u64, (i32, i32))>,
    /// The strip on screen: its left edge and its size.
    strip: Option<(i32, (i32, i32))>,
    /// The toolbar strip and the open panels.
    windows: Vec<WinRef>,
    toasts: Toasts,
    /// The toast banner and the screen size it was placed on.
    banner: Option<(WinRef, (i32, i32))>,
}

impl Shell {
    /// Takes everything off the screen (no running mod, or no city view).
    fn clear(&mut self) {
        for window in self.windows.drain(..) {
            destroy(&window);
        }
        if let Some((banner, _)) = self.banner.take() {
            destroy(&banner);
        }
        self.built_from = None;
        self.strip = None;
        self.toasts.clear();
        self.toasts.take_changed();
        TABS.with(|tabs| tabs.borrow_mut().clear());
        TAB_PICKED.set(false);
    }

    /// One frame at `now`: the strip and the panels are rebuilt when what they show changed, `arrived` joins the
    /// toasts on screen, those whose time is over go, and the banner is rebuilt when its lines changed.
    fn draw(&mut self, arrived: Vec<Toast>, now: Instant) {
        let Some(screen) = screen() else { return };
        // A control is held down (the window manager's capture): a rebuild now would destroy it before its
        // release and lose the click, so what changed is drawn once the button is up.
        let held = av_win::services::wm().is_some_and(|wm| wm.get_capture().is_some());
        let rebuilt = if held { false } else { self.sync_windows(screen) };
        for toast in arrived {
            self.toasts.push(toast.text, toast.seconds, now);
        }
        self.toasts.expire(now);
        let moved = self.banner.as_ref().is_some_and(|(_, placed)| *placed != screen);
        if self.toasts.take_changed() || moved {
            self.build_banner(screen);
        } else if rebuilt && let Some((banner, _)) = &self.banner {
            // The banner stays in front of the panels just built.
            banner.pull_to_front();
        }
    }

    /// Rebuilds the strip and the panels when the mods' UI, the screen or a picked tab changed. True when it did.
    fn sync_windows(&mut self, screen: (i32, i32)) -> bool {
        let picked = TAB_PICKED.get();
        // A game window opened or closed where the strip is: the strip and the panels under it are placed again.
        if self.strip.is_some_and(|(left, size)| strip_left(screen, size, &game_windows(screen)) != left) {
            self.built_from = None;
        }
        let built_from = self.built_from;
        let Some(Some((revision, toolbar, panels))) = site::with_mods(|mods| {
            let ui = mods.ui_state();
            (picked || built_from != Some((ui.revision(), screen))).then(|| {
                let open: Vec<Owned<PanelSpec>> = ui.panels().iter().filter(|p| p.spec.open).cloned().collect();
                (ui.revision(), ui.toolbar_buttons().to_vec(), open)
            })
        }) else {
            return false;
        };
        TAB_PICKED.set(false);
        self.built_from = Some((revision, screen));
        self.build_windows(&toolbar, &panels, screen);
        true
    }

    /// The strip in the top right corner of the screen, left of any game window in that corner ([`strip_left`]), and
    /// the open panels under it, each further one set off down and to the left, all inside the screen.
    fn build_windows(&mut self, toolbar: &[Owned<ToolbarButtonSpec>], panels: &[Owned<PanelSpec>], screen: (i32, i32)) {
        for window in self.windows.drain(..) {
            destroy(&window);
        }
        let mut top = MARGIN;
        let mut right = screen.0 - MARGIN;
        self.strip = None;
        if let Some(strip) = layout::toolbar(toolbar, screen.0 - 2 * MARGIN) {
            let size = (strip.width, strip.height);
            let x = strip_left(screen, size, &game_windows(screen));
            self.strip = Some((x, size));
            right = x + size.0;
            self.windows.extend(open(ROOT_TOOLBAR, (x, top), strip, false));
            top += size.1 + MARGIN;
        }
        let mut shift = 0;
        for (id, panel) in (ROOT_PANEL..).zip(panels) {
            let tab = TABS.with(|tabs| {
                let key = (panel.owner.as_str().to_owned(), panel.spec.id.clone());
                let shown = tabs.borrow().get(&key).cloned();
                shown.and_then(|shown| panel.spec.tabs.iter().position(|tab| tab.id == shown)).unwrap_or(0)
            });
            let room = (screen.0 - 2 * MARGIN, screen.1 - top - MARGIN);
            let built = layout::panel(&panel.owner, &panel.spec, tab, room);
            let x = (right - built.width - shift).max(0);
            let y = (top + shift).min(screen.1 - built.height).max(0);
            self.windows.extend(open(id, (x, y), built, false));
            shift += CASCADE;
        }
    }

    /// The banner at the top centre of the screen, in front of everything; none when no toast is left.
    fn build_banner(&mut self, screen: (i32, i32)) {
        if let Some((banner, _)) = self.banner.take() {
            destroy(&banner);
        }
        let Some(built) = layout::toasts(&self.toasts.lines(), screen.0 - 2 * MARGIN) else { return };
        let at = (((screen.0 - built.width) / 2).max(0), MARGIN);
        self.banner = open(ROOT_TOASTS, at, built, true).map(|banner| (banner, screen));
    }
}

/// What a frame does with the mods' windows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Wanted {
    /// A deterministic run: the mods' UI is never looked at.
    Untouched,
    /// No running mod, or no city view: nothing of the mods' is on screen.
    Nothing,
    Shown,
}

fn wanted(deterministic: bool, mod_running: bool, city_view: bool) -> Wanted {
    match (deterministic, mod_running && city_view) {
        (true, _) => Wanted::Untouched,
        (false, false) => Wanted::Nothing,
        (false, true) => Wanted::Shown,
    }
}

/// Once per drawn frame on the game thread, with the toasts the mods queued since the last one: keeps the mods'
/// windows in step with what they registered. Nothing is drawn in deterministic runs (their frames stay the
/// game's own), and everything is taken down while no mod runs or no city view is open.
pub(super) fn frame(arrived: Vec<Toast>) {
    let want = wanted(framework::clock::deterministic(), site::active(), ctx().try_view3d().is_some());
    if want == Wanted::Untouched {
        return;
    }
    SHELL.with(|shell| {
        let mut shell = shell.borrow_mut();
        if want == Wanted::Shown {
            shell.draw(arrived, Instant::now());
        } else {
            shell.clear();
        }
    });
}

#[cfg(test)]
mod tests;
