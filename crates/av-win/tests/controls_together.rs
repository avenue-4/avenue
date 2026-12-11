//! Controls of different modules working together through the window
//! manager and the message server, as in the game (each module's own tests
//! use recorders on the other side).

use std::cell::Cell;
use std::rc::Rc;

use av_win::com;
use av_win::controls::btn::{WinBtn, WinBtnInterface, btn_flag};
use av_win::controls::tooltip::{self, WinToolTipMgrInterface};
use av_win::draw::FontInterface;
use av_win::message::{Message, msg};
use av_win::rz;
use av_win::services;
use av_win::testing::{self, MonoFont};
use av_win::win::{WinInterface, WinRef};

thread_local! {
    static NOW: Cell<u32> = const { Cell::new(0) };
}

struct Teardown;

impl Drop for Teardown {
    fn drop(&mut self) {
        rz::set_clock(None);
        services::clear_all();
    }
}

/// A button's tip is sent as a show-tip message carrying its tip info. The tooltip manager picks it up and writes the tip ID back into the button.
/// The button's default flags 0x6A0 give tip flags (0x600 >> 9) = 3 = `TIP_SHOW_NOW` | `TIP_NO_TIMER`: the tip window shows the button's text on the next frame and stays up.
/// Pressing the button sends the hide message, which the manager turns into hide-all (p1 = 0xDEADBEEF).
#[test]
fn a_button_tip_is_shown_and_hidden_by_the_tool_tip_manager() {
    let _t = Teardown;
    let (wm, _gs) = testing::setup(800, 600);
    NOW.with(|n| n.set(1000));
    rz::set_clock(Some(Rc::new(|| NOW.with(std::cell::Cell::get))));
    let obj = com::get_class_object(tooltip::CLSID_GZWIN_TOOLTIP_MGR, tooltip::IID_IGZWINTOOLTIPMGR)
        .expect("tool tip manager class");
    let mgr = tooltip::as_tooltip_mgr(&obj).expect("tool tip manager");
    let font: Rc<dyn FontInterface> = MonoFont::new(6, 12);
    assert!(WinToolTipMgrInterface::init(&*mgr, Some(font), 2, 1));

    let main = wm.get_main_window().unwrap();
    let b = WinBtn::new();
    let bw: WinRef = b.clone();
    assert!(main.child_add(&bw));
    b.set_area(100, 100, 200, 130);
    b.set_tip_text("Save");
    assert!(b.get_btn_flag(btn_flag::HAS_TIP));

    let frame = || {
        wm.on_tick(0);
        services::ms().unwrap().on_tick();
    };
    // Hovering starts the tip: the manager answers with tip ID 1.
    wm.process_mouse_message(&mut Message::mouse(msg::MOUSE_MOVE, 150, 115, 0, 0));
    assert_eq!(b.tip_id(), 1);
    assert_eq!(mgr.current_tip_id(), 1);
    let tip = main.get_child_window_from_id(tooltip::TIP_WINDOW_ID).expect("tip window");
    assert_eq!(tip.get_caption(), "Save");
    assert!(mgr.is_shown());
    assert!(!mgr.timer().is_running());
    frame();
    assert!(tip.is_visible());
    // No timer: still up long after the 750 ms period.
    NOW.with(|n| n.set(5000));
    frame();
    assert!(tip.is_visible());
    // Pressing the button hides the tip.
    wm.process_mouse_message(&mut Message::mouse(msg::MOUSE_DOWN_L, 150, 115, 0, 0));
    frame();
    assert!(!mgr.is_shown());
    assert!(!tip.is_visible());
    wm.process_mouse_message(&mut Message::mouse(msg::MOUSE_UP_L, 150, 115, 0, 0));
}
