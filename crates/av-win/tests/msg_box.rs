//! Covers the message box dialog: the factory function that creates it, the layout for each style (labels, buttons, IDs, captions, colours, default and cancel buttons, centring), the dialog result from a modal loop driven by canvas events (button clicks, Return, Escape, Alt+F4), dragging, and painting.

mod common;

use std::cell::Cell;
use std::rc::Rc;

use av_win::controls::btn::{self, WinBtnInterface};
use av_win::controls::dlg;
use av_win::controls::msg_box::{self, WinMsgBox, WinMsgBoxInterface, button, style};
use av_win::controls::text;
use av_win::flags::*;
use av_win::ids;
use av_win::message::{Message, key_flags, msg, vk};
use av_win::mgr::WindowManager;
use av_win::platform::{CanvasEvent, WinEventQueue};
use av_win::services;
use av_win::testing;
use av_win::win::{WinInterface, WinRef};
use common::*;

fn env() -> (Rc<WindowManager>, WinRef) {
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let wcm = services::wcm().unwrap();
    let label: Rc<dyn av_win::draw::FontInterface> = RecFont::new(6, 12);
    wcm.set_system_font(av_win::ctrl_mgr::sys::FONT_DEFAULT, Some(label));
    let bfont: Rc<dyn av_win::draw::FontInterface> = RecFont::new(6, 12);
    wcm.set_system_font(av_win::ctrl_mgr::sys::FONT_BUTTON, Some(bfont));
    (wm, main)
}

/// A box created and initialised under the main window (what `DoModalWin`'s
/// `ChildAdd` does).
fn init_box(main: &WinRef, text: &str, caption: &str, st: u32) -> Rc<WinMsgBox> {
    let b = WinMsgBox::new();
    assert!(WinMsgBoxInterface::create_dlg(&*b, text, caption, st));
    assert!(main.child_add(&as_ref(&b)), "Init");
    b
}

fn buttons(b: &WinMsgBox) -> Vec<WinRef> {
    let mut v: Vec<WinRef> = b.win.children().iter().filter(|c| btn::as_btn(&***c).is_some()).cloned().collect();
    v.sort_by_key(|c| c.get_l());
    v
}

#[test]
fn constants_factory_and_query_interface() {
    let (_wm, _main) = env();
    // Class ID 1427 (0x57C) is added to the COM class table and matched when interface queries are resolved.
    assert_eq!(msg_box::CLSID_GZWINMSGBOX, 1427);
    assert_eq!(msg_box::IID_IGZWINMSGBOX, 1404);
    // Init: SetID(-1449543850).
    assert_eq!(msg_box::ID_MSG_BOX.cast_signed(), -1449543850);
    // create_and_add_button's IDs (1392607558 …).
    assert_eq!(
        [button::ABORT, button::CANCEL, button::IGNORE, button::NO, button::OK, button::RETRY, button::YES],
        [1392607558, 1392607559, 1392607560, 1392607561, 1392607562, 1392607563, 1392607564]
    );
    let b = WinMsgBox::new();
    // The interface lookup: 1404, WinDlg's IID, Window's.
    for iid in [1404, dlg::IID_IGZWINDLG, ids::IID_IGZWIN, ids::IID_IGZUNKNOWN] {
        assert!(b.query_interface(iid), "{iid}");
    }
    assert!(!b.query_interface(ids::IID_IGZWINBTN));
    assert!(dlg::query_dlg(b.as_win()).is_some(), "a cGZWinDlg");
    assert!(msg_box::as_msg_box(b.as_win()).is_some());
    // Constructor: the title bar fill is RGB (124, 144, 255), stored as the packed value 0x7C90FF.
    assert_eq!(b.title_fill_color(), 0x7C90FF);
    let w = av_win::com::create_window(1427).expect("CreatecGZWinMsgBox");
    assert!(msg_box::as_msg_box(&*w).is_some());
    // MsgBox's factory: GetClassObject(1427, 1404).
    assert!(av_win::com::create_msg_box().is_some());
    // SetTitleFillColor overloads; CreateDlg(text, style) clears the title colour.
    b.set_title_fill_color_rgb(1, 2, 3);
    assert_eq!(b.title_fill_color(), 0x010203);
    b.set_title_fill_color(77);
    assert_eq!(b.title_fill_color(), 77);
    assert!(b.create_dlg_text("Hi", style::YES_NO));
    assert_eq!((b.message(), b.style(), b.title_fill_color()), ("Hi".to_string(), style::YES_NO, 0));
    // CreateDlg(text, caption, style): the caption is the window caption.
    assert!(WinMsgBoxInterface::create_dlg(&*b, "Body", "Head", style::OK));
    assert_eq!(b.message(), "Body");
    assert_eq!(b.get_caption(), "Head");
}

/// The geometry of Init, checked against the children it made.
fn check_layout(b: &WinMsgBox, st: u32, ids_left_to_right: &[u32], has_title: bool) {
    let (base_w, group_w) = msg_box::base_widths(st);
    let msg_w = b.get_message_text().expect("message label");
    let bt = buttons(b);
    assert_eq!(bt.iter().map(|w| w.get_id()).collect::<Vec<_>>(), ids_left_to_right);
    let bw = b.get_w();
    // The labels: 16 narrower than the box, at (8, 8) / below the title.
    assert_eq!(msg_w.get_w(), bw - 16);
    let title = b.get_title_text();
    let y = if let (Some(t), true) = (&title, has_title) {
        assert_eq!((t.get_l(), t.get_t(), t.get_w()), (8, 8, bw - 16));
        assert_eq!(msg_w.get_t(), t.get_b() + 8);
        t.get_h() + msg_w.get_h() + 24
    } else {
        assert!(title.is_none());
        assert_eq!((msg_w.get_l(), msg_w.get_t()), (8, 8));
        msg_w.get_h() + 24
    };
    // The buttons: 100 wide, on one row at y.
    for w in &bt {
        assert_eq!(w.get_w(), 100);
        assert_eq!(w.get_t(), y);
    }
    // The first at x = (width - group) / 2 + 8 (width before the last button
    // was fitted in); then 16 (and 8 before a third) apart.
    let last = bt.last().unwrap();
    assert_eq!(b.get_h(), last.get_b() + 8);
    assert!(bw - 8 >= last.get_r());
    let width_before = if last.get_r() == bw - 8 { None } else { Some(bw - 8) };
    let x0 = bt[0].get_l() - 8;
    if let Some(wb) = width_before {
        assert_eq!(x0, (wb - group_w) / 2);
    }
    assert!(bw - 8 >= base_w);
    if bt.len() > 1 {
        assert_eq!(bt[1].get_l(), x0 + bt[0].get_w() + 16);
    }
    if bt.len() > 2 {
        assert_eq!(bt[2].get_l(), bt[1].get_l() + bt[1].get_w() + 8);
    }
    // Centred in the main window (800 x 600).
    assert_eq!((b.get_l(), b.get_t()), ((800 - bw) / 2, (600 - b.get_h()) / 2));
}

#[test]
fn layout_per_style() {
    let (_wm, main) = env();
    let cases: [(u32, &[u32], &[&str]); 6] = [
        (style::OK, &[button::OK], &["OK"]),
        (style::OK_CANCEL, &[button::OK, button::CANCEL], &["OK", "Cancel"]),
        (style::RETRY_CANCEL, &[button::RETRY, button::CANCEL], &["Retry", "Cancel"]),
        (style::YES_NO, &[button::YES, button::NO], &["Yes", "No"]),
        (style::YES_NO_CANCEL, &[button::YES, button::NO, button::CANCEL], &["Yes", "No", "Cancel"]),
        (style::ABORT_RETRY_IGNORE, &[button::ABORT, button::RETRY, button::IGNORE], &["Abort", "Retry", "Ignore"]),
    ];
    for (st, ids_, caps) in cases {
        let b = init_box(&main, "Something happened.", "Title", st);
        check_layout(&b, st, ids_, true);
        let bt = buttons(&b);
        assert_eq!(bt.iter().map(|w| w.get_caption()).collect::<Vec<_>>(), caps);
        // Default: the first; cancel: the last (style OK: the same button).
        let d = b.get_default_button().unwrap();
        let c = b.get_cancel_button().unwrap();
        assert!(Rc::ptr_eq(&d, &bt[0]));
        assert!(Rc::ptr_eq(&c, bt.last().unwrap()));
        // Colours: Abort/Cancel/No red, OK/Retry/Yes green, Ignore yellow.
        for w in &bt {
            let want = match w.get_id() {
                button::ABORT | button::CANCEL | button::NO => 0xC00000,
                button::IGNORE => 0xC0C000,
                _ => 0x00C000,
            };
            assert_eq!(w.get_fill_color_rgb(), want, "{}", w.get_caption());
            // FitSizeToContent, then FIT_TO_CONTENT cleared.
            assert!(!btn::as_btn(&**w).unwrap().get_btn_flag(btn::btn_flag::FIT_TO_CONTENT));
        }
        // The title label: opaque in the title colour, notifying its parent.
        let t = b.get_title_text().unwrap();
        let ti = text::query_text(&*t).unwrap();
        assert!(ti.is_background_opaque());
        assert!(ti.get_win_text_flag(text::text_flag::NOTIFY_PARENT));
        assert_eq!(t.get_fill_color_rgb(), 0x7C90FF);
        // The message label: centred, wrapped, transparent.
        let m = b.get_message_text().unwrap();
        let mi = text::query_text(&*m).unwrap();
        assert_eq!(mi.get_alignment(), text::align::CENTER);
        assert!(mi.get_win_text_flag(text::text_flag::WRAP));
        assert!(!mi.get_win_text_flag(text::text_flag::OPAQUE));
        // The box: ID, fill, frame colours, private buffer.
        assert_eq!(b.get_id(), msg_box::ID_MSG_BOX);
        assert_eq!(b.get_fill_color_rgb(), 0x7C90FF);
        assert_eq!(b.outline_colors(), (0xFFFF_FFFF, 0xFF80_8080));
        assert!(b.get_flag(PRIVATE_BUFFER));
    }
    // No caption: no title label, the message at (8, 8).
    let b = init_box(&main, "Just text", "", style::OK_CANCEL);
    check_layout(&b, style::OK_CANCEL, &[button::OK, button::CANCEL], false);
    // A long message widens the box by 16 until it is less than half as
    // high as wide.
    let long = "word ".repeat(120);
    let b = init_box(&main, &long, "T", style::OK);
    let m = b.get_message_text().unwrap();
    assert!(m.get_h() * 2 < b.get_w() - 8);
    assert_eq!((b.get_w() - 8 - 200) % 16, 0);
    // WCM texts replace the captions.
    services::wcm().unwrap().set_default_text(button::OK.cast_signed(), Some("Okay"));
    let b = init_box(&main, "x", "y", style::OK);
    assert_eq!(buttons(&b)[0].get_caption(), "Okay");
    // A style above 5: Init fails.
    let bad = WinMsgBox::new();
    WinMsgBoxInterface::create_dlg(&*bad, "x", "y", 6);
    assert!(!main.child_add(&as_ref(&bad)));
    // Only the low 16 bits of the style count.
    let b = init_box(&main, "x", "y", 0x1_0003);
    assert_eq!(buttons(&b).iter().map(|w| w.get_id()).collect::<Vec<_>>(), [button::YES, button::NO]);
}

#[test]
fn create_and_add_button_rejects_unknown_ids() {
    let (_wm, main) = env();
    let b = init_box(&main, "x", "y", style::OK);
    let n = b.get_child_count();
    assert!(b.create_and_add_button(12345).is_none());
    assert_eq!(b.get_child_count(), n);
    let ok = b.create_and_add_button(button::RETRY).unwrap();
    assert_eq!(ok.get_caption(), "Retry");
    assert_eq!(b.get_child_count(), n + 1);
}

/// Runs `MsgBox` with a canvas whose idle hook feeds `events(step, box)`
/// and processes the posted messages; returns the result.
fn run_msg_box(wm: &Rc<WindowManager>, st: u32, events: impl Fn(u32, &WinRef) -> Vec<CanvasEvent> + 'static) -> i32 {
    let (canvas, _sender) = WinEventQueue::new();
    wm.set_canvas(Some(canvas.clone()));
    let step = Rc::new(Cell::new(0u32));
    {
        let (wm2, c2, step) = (wm.clone(), canvas.clone(), step.clone());
        testing::framework_with_idle(&wm2.clone(), &c2.clone(), move || {
            step.set(step.get() + 1);
            wm2.process_posted_messages();
            if let Some(m) = wm2.get_modal_win() {
                for ev in events(step.get(), &m) {
                    c2.push(ev);
                }
            }
            if step.get() > 50 {
                // Never hang a test.
                if let Some(m) = wm2.get_modal_win() {
                    wm2.end_modal(&m, 0xDEAD);
                }
            }
        });
    }
    wm.msg_box("The message", "The title", st)
}

fn click(w: &WinRef) -> Vec<CanvasEvent> {
    let a = w.get_area_absolute();
    let (x, y) = ((a.left + a.right) / 2, (a.top + a.bottom) / 2);
    vec![
        CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x, y, key_flags: 0, wheel: 0 },
        CanvasEvent::Mouse { kind: msg::MOUSE_UP_L, x, y, key_flags: 0, wheel: 0 },
    ]
}

fn key(k: u32, f: u32) -> Vec<CanvasEvent> {
    vec![CanvasEvent::Key { kind: msg::KEY_DOWN, key: k, key_flags: f, repeat: 1 }]
}

#[test]
fn msg_box_returns_the_button_clicked() {
    let (wm, main) = env();
    let before = main.get_child_count();
    // Clicking a button: it posts its activation to the box, whose
    // OnCommand posts EndModal(box, button ID).
    let r = run_msg_box(&wm, style::OK_CANCEL, |step, m| {
        if step != 1 {
            return vec![];
        }
        let b = msg_box::as_msg_box(&**m).unwrap();
        click(&b.get_cancel_button().unwrap())
    });
    assert_eq!(r.cast_unsigned(), button::CANCEL);
    let r = run_msg_box(&wm, style::YES_NO_CANCEL, |step, m| {
        if step != 1 {
            return vec![];
        }
        let b = msg_box::as_msg_box(&**m).unwrap();
        // The middle button (No) is neither default nor cancel.
        let no = buttons(b).into_iter().find(|w| w.get_id() == button::NO).unwrap();
        click(&no)
    });
    assert_eq!(r.cast_unsigned(), button::NO);
    // DoModalWin removed the box from the main window; MsgBox shut it down.
    assert_eq!(main.get_child_count(), before);
}

#[test]
fn keys_return_escape_and_alt_f4() {
    let (wm, _main) = env();
    // Return → OK.
    let r = run_msg_box(&wm, style::OK_CANCEL, |step, _| if step == 1 { key(vk::RETURN, 0) } else { vec![] });
    assert_eq!(r.cast_unsigned(), button::OK);
    // ESC → Cancel (even for style Yes/No: the code, not a button).
    let r = run_msg_box(&wm, style::YES_NO, |step, _| if step == 1 { key(vk::ESCAPE, 0) } else { vec![] });
    assert_eq!(r.cast_unsigned(), button::CANCEL);
    // F4 alone does nothing (the box is still there for the Return two steps
    // later); Alt+F4 → Cancel.
    let r = run_msg_box(&wm, style::OK, |step, _| match step {
        1 => key(vk::F4, 0),
        3 => key(vk::RETURN, 0),
        _ => vec![],
    });
    assert_eq!(r.cast_unsigned(), button::OK);
    let r = run_msg_box(&wm, style::OK, |step, _| if step == 1 { key(vk::F4, key_flags::ALT) } else { vec![] });
    assert_eq!(r.cast_unsigned(), button::CANCEL);
}

#[test]
fn keys_and_commands_directly() {
    let (wm, main) = env();
    let (canvas, _sender) = WinEventQueue::new();
    wm.set_canvas(Some(canvas.clone()));
    let b = init_box(&main, "x", "y", style::OK);
    let h = b.win.handle();
    // Every key is swallowed; key ups and characters too (WinDlg).
    assert!(b.on_key_down(65, 0));
    assert!(b.on_key_up(65, 0));
    assert!(b.on_character(65));
    assert!(canvas.pop().is_none());
    assert!(b.on_key_down(vk::RETURN, 0));
    assert_eq!(canvas.pop(), Some(CanvasEvent::Private { code: 1792, data1: h, data2: u64::from(button::OK) }));
    // OnCommand: only the button activation code.
    assert!(!b.on_command(btn::NOTIFY_STATE, 5));
    assert!(canvas.pop().is_none());
    assert!(b.on_command(btn::NOTIFY_ACTIVATED, 5));
    assert_eq!(canvas.pop(), Some(CanvasEvent::Private { code: 1792, data1: h, data2: 5 }));
    // EndDialog (WinDlg) works on the box as well.
    let d = dlg::query_dlg(b.as_win()).unwrap();
    d.end_dialog(9);
    assert_eq!(canvas.pop(), Some(CanvasEvent::Private { code: 1792, data1: h, data2: 9 }));
}

#[test]
fn dragging_the_box() {
    let (wm, main) = env();
    let b = init_box(&main, "x", "y", style::OK);
    let (l, t) = (b.get_l(), b.get_t());
    // Down on the frame (outside the children): drag flag + capture.
    let mut m = Message::mouse(msg::MOUSE_DOWN_L, l + 2, t + 2, 0, 0);
    wm.process_mouse_message(&mut m);
    assert!(b.get_flag(msg_box::DRAGGING));
    let bw: WinRef = b.clone();
    assert!(Rc::ptr_eq(&wm.get_capture().unwrap(), &bw));
    let mut m = Message::mouse(msg::MOUSE_MOVE, l + 12, t + 7, 0, 0);
    wm.process_mouse_message(&mut m);
    assert_eq!((b.get_l(), b.get_t()), (l + 10, t + 5));
    let mut m = Message::mouse(msg::MOUSE_UP_L, l + 12, t + 7, 0, 0);
    wm.process_mouse_message(&mut m);
    assert!(!b.get_flag(msg_box::DRAGGING));
    assert!(wm.get_capture().is_none());
    // An up without a drag: false; moves do nothing.
    assert!(!b.on_mouse_up_l(0, 0, 0));
    assert!(b.on_mouse_move(50, 50, 0));
    assert_eq!((b.get_l(), b.get_t()), (l + 10, t + 5));
}

#[test]
fn paint_and_shutdown() {
    let (_wm, main) = env();
    let b = init_box(&main, "x", "y", style::OK);
    take_dc_log(&*b);
    b.on_paint();
    let a = b.win.area_to_draw_to();
    let l = take_dc_log(&*b);
    // SetColor(fill), Fill(area), then Draw3DRectangleOutline(white, grey).
    assert_eq!(l[0], format!("SetColor({:#x})", 0x7C90FF));
    assert_eq!(l[1], format!("Fill({},{},{},{})", a.left, a.top, a.right, a.bottom));
    assert_eq!(l[2], "SetColor(0xffffffff)");
    assert_eq!(l[5], "SetColor(0xff808080)");
    assert_eq!(l.len(), 8);
    // DestroyDlg = Shutdown: the references go, the box is hidden and loses
    // its private buffer.
    assert!(b.destroy_dlg());
    assert!(b.get_default_button().is_none() && b.get_title_text().is_none() && b.get_message_text().is_none());
    assert!(!b.is_visible());
    assert!(b.win.private_buffer_ref().is_none());
    assert!(!b.get_flag(INITIALIZED));
}

#[test]
fn without_a_wcm_the_box_builds_its_own_controls() {
    let (_wm, main) = env();
    services::set_wcm(None);
    let b = init_box(&main, "x", "", style::OK_CANCEL);
    let bt = buttons(&b);
    // `new WinBtn` + SetStyle(2, 0, 0) + SetID(id); `new WinText`.
    assert_eq!(bt.iter().map(|w| w.get_id()).collect::<Vec<_>>(), [button::OK, button::CANCEL]);
    assert_eq!(btn::as_btn(&*bt[0]).unwrap().get_style(), btn::style::PUSH);
    assert!(text::query_text(&*b.get_message_text().unwrap()).is_some());
}
