//! B0005 / B0007: the two script dialogs that the window-creation call makes with a null parent,
//! opened the way production opens them, after a headless boot with the real `GameData` (as
//! boot.rs).
//! - The preferences dialog's show call creates its window {0, 0x96a006b0, 0x0a7df315} with id
//!   0x2a57db82, stores it in the win proc's window field, and becomes its win proc. The message
//!   handler then reads that field without a check. Before the fix the app installed no services
//!   for it, no window was made and the first control message panicked ("janela nula").
//! - The sim picker's `Init` creates the dialog {0, 0x96a006b0, 0x0a243d80} with id 0x6a243d9e,
//!   stores it in its dialog field and runs it modal. Its buttons reach the message handler, which
//!   reads that field without a check. Before the fix `Init` itself panicked on the null field.

use std::cell::Cell;
use std::rc::Rc;

use av_ui::win_region_screen::REGION_SCREEN_WINDOW_ID;
use av_win::Message;
use av_win::win::WinProcInterface;
use avenue::app::Application;
use framework::cast::*;

mod common;

fn game_data() -> Option<String> {
    common::game_data_dir().map(|p| p.to_string_lossy().into_owned())
}

/// Message type 3 (command) with p1 0x287259f6 (button click) and the control id in p2: what
/// a script button posts to its notification target.
fn click(id: u32) -> Message {
    Message::new(3, 0x2872_59f6, u64::from(id), 0)
}

/// The framework, the app and the fake clock that [`boot`] returns.
type Boot = (Rc<av_base::Framework>, Rc<Application>, Rc<Cell<u32>>);

/// The boot of boot.rs up to the region screen.
fn boot() -> Option<Boot> {
    let Some(gd) = game_data() else {
        eprintln!("skip: no GameData");
        return None;
    };
    // SAFETY: single test in this binary sets it before anything reads it.
    unsafe { std::env::set_var("AVENUE_GAMEDATA", &gd) };
    let now = Rc::new(Cell::new(1000u32));
    let n = now.clone();
    av_win::rz::set_clock(Some(Rc::new(move || n.get())));
    let fw = av_base::Framework::new();
    let app = Application::new("SimCity 4");
    fw.set_application(app.clone());
    avenue::platform::set_display(Some(Rc::new(avenue::platform::FixedDisplay {
        current: (1024, 768, 32),
        window_max: (1024, 768),
        natives: vec![(1024, 768)],
    })));
    let d = graphic::wgpu_driver::WgpuDriver::new_headless_ready(1024, 768).expect("headless wgpu driver");
    avenue::platform::add_gdriver(d);
    let (_wm, _gs) = av_win::graphic_bind::setup(1024, 768).expect("Graphic draw system");
    let cmdline = vec!["SimCity 4".to_string(), "-w".to_string()];
    assert!(fw.s_init(&cmdline, false), "SInit");
    let win = app.get_win_app().expect("cWinSC4App");
    for _ in 0..5 {
        fw.on_idle();
    }
    now.set(now.get() + 3100);
    for _ in 0..20 {
        fw.on_idle();
        if win.current_screen.borrow().as_ref().is_some_and(|s| s.get_id() == REGION_SCREEN_WINDOW_ID) {
            break;
        }
    }
    for _ in 0..5 {
        fw.on_idle();
    }
    assert_eq!(app.get_app_state(), 1, "region screen");
    Some((fw, app, now))
}

/// B0007. Behaviour: `ShowDialog` makes the window and its controls reach `HandleControlMessage`. Why: the app never installed the dialog's services, so the window was never made.
#[test]
fn game_preferences_dialog_gets_its_window() {
    let Some((_fw, _app, _now)) = boot() else { return };

    // Construct, AddRef, ShowDialog(0), the same sequence the region screen uses.
    use av_ui::game_preferences::{GamePreferencesWinProc, id};
    let p = GamePreferencesWinProc::new();
    p.add_ref();
    p.show_dialog(0);
    let w = p.win.borrow().clone().expect("ShowDialog made the window (+0x8)");
    assert_eq!(w.get_id(), 0x2a57_db82);
    assert!(av_ui::game_preferences::is_displayed(), "mbDisplayed");
    // The page button swaps the pages in the message handler; Cancel ends the dialog.
    assert!(WinProcInterface::do_win_proc_message(&*p, &*w, &mut click(id::PAGE_B)));
    assert!(w.get_child_window_from_id_recursive(id::PAGE_WIN_B).unwrap().is_visible());
    assert!(WinProcInterface::do_win_proc_message(&*p, &*w, &mut click(id::CANCEL)));
    assert!(!av_ui::game_preferences::is_displayed(), "Cancel ran EndDialog");
    p.release();
    av_win::rz::set_clock(None);
}

/// B0005. Behaviour: Init makes the dialog and a Cancel click ends its modal loop. Why: the app never installed the dialog's services, so the dialog was never made and Init panicked on the null field.
#[test]
fn pick_sim_dialog_gets_its_window() {
    let Some((_fw, _app, _now)) = boot() else { return };

    // The sim-adding path creates the picker, AddRefs it, runs Init (modal), then Shutdown and Release. A Cancel click (0x0a243dd1) waits in the posted queue (a broadcast, since the dialog's handle does not exist yet). The modal loop delivers it to the dialog, whose message handler reads its dialog field and runs EndDialog, which ends the modal loop.
    let wm = av_win::services::wm().expect("RZ::WM()");
    wm.post_message_to_target(None, click(av_ui::pick_sim_win_proc::ID_CANCEL.trunc::<u32>()));
    let ps = av_ui::pick_sim_win_proc::PickSimWinProc::new(0);
    ps.add_ref();
    assert_eq!(ps.init(), 0);
    assert!(ps.win.borrow().is_some(), "Init made the dialog (+0x20)");
    ps.shutdown();
    ps.release();
    av_win::rz::set_clock(None);
}

/// Records the ID of each window that goes modal: the modal runner sends `MSG_BEGIN_MODAL` (win ID in p1) through the message service before its loop. In this headless boot the loop ends with its default result (`MODAL_FAILED` 0x80000000, observed) instead of a button's, so the message is what shows that the dialog was made and run modal.
#[derive(Default)]
struct ModalSeen(std::cell::RefCell<Vec<u32>>);

impl av_win::rz::MessageTarget for ModalSeen {
    fn do_message(&self, msg: &mut Message) -> bool {
        if msg.msg_type == av_win::ids::MSG_BEGIN_MODAL {
            self.0.borrow_mut().push(msg.p1.trunc::<u32>());
        }
        true
    }
}

fn modal_seen() -> Rc<ModalSeen> {
    let t = Rc::new(ModalSeen::default());
    let target: Rc<dyn av_win::rz::MessageTarget> = t.clone();
    av_win::services::ms().expect("RZ::MS()").add_notification(&target, av_win::ids::MSG_BEGIN_MODAL);
    t
}

/// B0280 (credits). Behaviour: the game preferences' Credits button makes the credits dialog (`CreateWindowFromScript` with a null parent), runs it modal, then the preferences dialog goes on. The credits dialog's modal runner and message handler read its window field untested. Why: the app never installed the credits services, so no window was made and the modal runner panicked.
#[test]
fn credits_dialog_opens_from_game_preferences() {
    let Some((_fw, _app, _now)) = boot() else { return };

    use av_ui::game_preferences::{GamePreferencesWinProc, id};
    let p = GamePreferencesWinProc::new();
    p.add_ref();
    p.show_dialog(0);
    let w = p.win.borrow().clone().expect("game preferences window");
    let seen = modal_seen();
    assert!(WinProcInterface::do_win_proc_message(&*p, &*w, &mut click(id::CREDITS)));
    assert_eq!(*seen.0.borrow(), [av_ui::credits::CREDITS_WINDOW_INFO.2], "the credits dialog ran modal");
    assert!(av_ui::game_preferences::is_displayed(), "back in the preferences dialog");
    assert!(WinProcInterface::do_win_proc_message(&*p, &*w, &mut click(id::CANCEL)));
    p.release();
    av_win::rz::set_clock(None);
}

/// B0280 (video preferences). Behaviour: the region screen's video button makes the dialog (`ShowDialog`), runs it modal and ends it. `SetButtonsBasedOnPreferences` reads the native resolution list. Why: no services were installed, so no window was made and the dialog never opened.
#[test]
fn video_preferences_dialog_gets_its_window() {
    let Some((_fw, _app, _now)) = boot() else { return };

    use av_ui::video_preferences::VideoPreferencesWinProc;
    let seen = modal_seen();
    let v = VideoPreferencesWinProc::new();
    v.add_ref();
    v.show_dialog(0);
    assert!(v.win.borrow().is_some(), "ShowDialog made the window (+0x8)");
    assert!(av_ui::video_preferences::is_displayed(), "mbDisplayed");
    assert!(v.do_modal_win());
    assert_eq!(*seen.0.borrow(), [av_ui::video_preferences::VIDEO_WINDOW_INFO.2], "the dialog ran modal");
    assert!(!av_ui::video_preferences::is_displayed(), "DoModalWin ran EndDialog");
    v.release();
    av_win::rz::set_clock(None);
}

/// B0280 (advisor popup). Behaviour: the tracker's `CreateWindowFromScript({0, 0x96a006b0, mood instance}, null, 0x4a9db60c)` gives a window-generator handle. Why: no UI script service was installed, so the popup was never made and advisor popups never showed.
#[test]
fn advisor_popup_window_is_made() {
    let Some((_fw, _app, _now)) = boot() else { return };

    use av_ui::advisor_popup::{POPUP_SCRIPT_GOOD, POPUP_WINDOW_ID, PopupTrackerCalls};
    struct Game;
    impl PopupTrackerCalls for Game {}
    let w = Game.create_window_from_script(POPUP_SCRIPT_GOOD).expect("the popup window");
    assert_eq!(w.get_id(), POPUP_WINDOW_ID);
    let wm = av_win::services::wm().expect("RZ::WM()");
    wm.destroy_window(&w);
    av_win::rz::set_clock(None);
}

/// B0280 (region dialogs). Behaviour: the region screen's `GenericConfirmationDialog` makes the dialog and runs it modal. It returns false when popup modal dialogs are disabled; otherwise it returns whether the modal result == 0x8a8dfd4e. Why: the region dialogs' services were never installed, so popups read as disabled and the confirmation always answered "no" without showing.
#[test]
fn region_confirmation_dialog_shows() {
    let Some((_fw, _app, _now)) = boot() else { return };

    let seen = modal_seen();
    let t = av_iface::EngineString::from_str("title");
    let x = av_iface::EngineString::from_str("text");
    // Headless, the modal loop returns its default (not the Yes button), so the answer is false.
    assert!(!av_ui::region_dialogs::generic_confirmation_dialog(&t, &x, None, None));
    assert_eq!(*seen.0.borrow(), [0x8a8d_fcf5], "the confirmation dialog was made and ran modal");
    av_win::rz::set_clock(None);
}

/// The screen centre of the button `id` under `w`.
fn button_center(w: &av_win::WinRef, id: u32) -> (i32, i32) {
    let b = w.get_child_window_from_id_recursive(id).expect("button");
    let (mut x, mut y) = (b.get_w() / 2, b.get_h() / 2);
    b.window_to_screen_coordinates(&mut x, &mut y);
    (x, y)
}

fn push_click(q: &av_win::platform::WinEventQueue, (x, y): (i32, i32)) {
    use av_win::message::msg;
    use av_win::platform::CanvasEvent;
    q.push(CanvasEvent::Mouse { kind: msg::MOUSE_MOVE, x, y, key_flags: 0, wheel: 0 });
    q.push(CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x, y, key_flags: 0x10, wheel: 0 });
    q.push(CanvasEvent::Mouse { kind: msg::MOUSE_UP_L, x, y, key_flags: 0, wheel: 0 });
}

/// Owner report (city view): the options dialogs did not close with Cancel. Behaviour: with the platform event queue as the canvas (as the app installs it), a real Cancel click inside the preferences dialog's modal loop reaches the message handler and then `EndDialog`. `EndDialog` posts message 15, which ends the modal loop, and destroys the window, taking it off screen.
#[test]
fn game_preferences_cancel_click_closes_the_modal_dialog() {
    let Some((fw, _app, _now)) = boot() else { return };
    let wm = av_win::services::wm().expect("RZ::WM()");
    let (queue, _sender) = av_win::platform::WinEventQueue::new();
    queue.set_canvas_rect(framework::math::Rect::new(0, 0, 1024, 768));
    wm.set_canvas(Some(queue.clone()));
    av_win::platform::install_event_pump(&fw, &queue);

    use av_ui::game_preferences::{GamePreferencesWinProc, id};
    let p = GamePreferencesWinProc::new();
    p.add_ref();
    p.show_dialog(0);
    let w = p.win.borrow().clone().expect("game preferences window");
    push_click(&queue, button_center(&w, id::CANCEL));
    assert!(p.do_modal_win());
    assert!(!av_ui::game_preferences::is_displayed(), "Cancel ran EndDialog");
    assert!(wm.get_modal_win().is_none() && !wm.is_modal(), "the modal loop ended");
    assert!(!w.is_visible() || w.get_parent_win().is_none(), "the dialog left the screen");
    p.release();
    wm.set_canvas(None);
    av_win::rz::set_clock(None);
}
