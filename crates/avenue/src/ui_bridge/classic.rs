//! The game's own windows while the HUD is in use: only the game world reaches the screen and the input.
//!
//! [`install_gate`] gives the window manager a gate ([`av_win::mgr::WindowManager::set_window_gate`]) that lets through the
//! app window, the game's current screen (the splash, the region screen or the city's view) and, on the region
//! screen, the windows that make up the region itself: its backdrop, the map, the scroller and the clouds. Every
//! other window is classic UI: it still exists, runs and can be read by the HUD's modules, but the window manager never
//! paints it and never gives it a mouse or keyboard event. The HUD's own window keeps the mouse as the manager's
//! overlay.

use std::cell::RefCell;
use std::rc::Rc;

use av_ui::win_region_screen::{REGION_SCREEN_ID, WinRegionScreen};
use av_win::WinRef;
use av_win::mgr::WindowGate;
use av_win::win::WinMessageFilter;

thread_local! {
    /// The question key filter [`install_gate`] put on the window manager, so that [`uninstall_gate`] can take it off.
    static QUESTION_KEYS: RefCell<Option<Rc<dyn WinMessageFilter>>> = const { RefCell::new(None) };
}

/// Installs the gate on the window manager, once the manager exists. From then on the game asks its questions
/// without dialog windows ([`av_win::question`]): the HUD shows them, and Escape answers them
/// ([`super::media::QuestionKeys`]).
pub(super) fn install_gate() {
    let Some(wm) = av_win::services::wm() else { return };
    let gate: Rc<WindowGate> = Rc::new(is_world);
    wm.set_window_gate(Some(gate));
    av_win::question::set_hosted(true);
    let keys: Rc<dyn WinMessageFilter> = Rc::new(super::media::QuestionKeys);
    wm.register_key_filter(keys.clone());
    if let Some(old) = QUESTION_KEYS.replace(Some(keys)) {
        wm.unregister_key_filter(&old);
    }
}

/// Undoes [`install_gate`]: every window of the game is drawn and takes input again, the game's questions go back
/// to its own dialogs, the questions still waiting are ended and the question keys are off the window manager. Does nothing when no gate is installed.
pub(super) fn uninstall_gate() {
    let Some(wm) = av_win::services::wm() else { return };
    if let Some(keys) = QUESTION_KEYS.take() {
        wm.unregister_key_filter(&keys);
    }
    if wm.window_gate().is_none() {
        return;
    }
    wm.set_window_gate(None);
    av_win::question::set_hosted(false);
    // Only the HUD showed the open questions: each ends as Escape would, so no modal loop is left waiting.
    av_win::question::end_all(0);
    if let Some(main) = wm.get_main_window() {
        main.invalidate_self();
    }
}

/// Whether the question keys are on the window manager.
#[cfg(test)]
pub(super) fn keys_installed() -> bool {
    QUESTION_KEYS.with_borrow(Option::is_some)
}

/// Whether the gate is installed.
#[cfg(test)]
pub(super) fn gated() -> bool {
    av_win::services::wm().is_some_and(|wm| wm.window_gate().is_some())
}

/// Whether a window is the game world or the frame holding it: the app window, the current screen and the region
/// screen's own panes. Asked for windows below the main window only.
fn is_world(window: &WinRef) -> bool {
    let Some(app) = crate::sl::win_app() else { return false };
    if std::ptr::addr_eq(Rc::as_ptr(window), Rc::as_ptr(&app)) {
        return true;
    }
    let Some(screen) = app.current_screen.try_borrow().ok().and_then(|s| s.clone()) else { return false };
    if same(window, &screen) {
        return true;
    }
    if screen.get_id() != REGION_SCREEN_ID || !window.get_parent_win().is_some_and(|p| same(&p, &screen)) {
        return false;
    }
    WinRegionScreen::concrete(&screen).is_some_and(|region| region_pane(&region, window))
}

/// One of the windows that draw the region: the backdrop, the map, the scroller and the clouds.
fn region_pane(screen: &WinRegionScreen, window: &WinRef) -> bool {
    let is = |slot: Option<*const ()>| slot.is_some_and(|w| std::ptr::addr_eq(w, Rc::as_ptr(window)));
    is(screen.background.borrow().as_ref().map(|w| Rc::as_ptr(w).cast::<()>()))
        || is(screen.region_view.borrow().as_ref().map(|w| Rc::as_ptr(w).cast::<()>()))
        || is(screen.scroll.borrow().as_ref().map(|w| Rc::as_ptr(w).cast::<()>()))
        || is(screen.clouds.borrow().as_ref().map(|w| Rc::as_ptr(w).cast::<()>()))
}

fn same(a: &WinRef, b: &WinRef) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

/// The signposts the region map puts up over a picked city (and the tutorial's): the HUD's card stands in for them.
pub(super) fn region_signposts(screen: &WinRegionScreen) -> Vec<WinRef> {
    let Some(view) = screen.region_view.borrow().clone() else { return Vec::new() };
    let cities = view.cities.borrow();
    cities.iter().filter_map(|c| c.signpost.borrow().clone()).collect()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use av_win::controls::msg_box::{button, style};
    use av_win::platform::WinEventQueue;
    use av_win::question::{self, Question};

    use super::*;

    /// Turning the HUD off while it shows a question ends that question as Escape would: nothing else can answer it.
    #[test]
    fn uninstalling_the_gate_ends_the_open_question() {
        let (wm, _gs) = av_win::testing::setup(800, 600);
        let (canvas, _sender) = WinEventQueue::new();
        wm.set_canvas(Some(canvas.clone()));
        let turns = Rc::new(Cell::new(0u32));
        {
            let turns = turns.clone();
            av_win::testing::framework_with_idle(&wm, &canvas, move || {
                turns.set(turns.get() + 1);
                if turns.get() == 1 {
                    uninstall_gate();
                } else if turns.get() == 8 {
                    // The question was left open: end it so that the test fails instead of hanging.
                    question::end_all(0);
                }
            });
        }
        install_gate();
        let reply = wm.ask(Question::message_box("Save first?", "City", style::YES_NO_CANCEL).unwrap());
        assert_eq!(reply.code, button::CANCEL);
        assert!(turns.get() < 8, "the question stayed open after the HUD was turned off");
        assert!(!question::is_open());
    }
}
