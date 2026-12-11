//! Covers the button widget's defaults, press/toggle/radio state machine, notifications sent to the parent, keyboard handling, flash timer, sounds, tool tips, layout and paint call sequences.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::controls::btn::{self, TooltipInfo, WinBtn, WinBtnInterface, as_btn, btn_flag, style};
use av_win::ctrl_mgr::{SndMgrInterface, set_snd_mgr_service, sys};
use av_win::draw::{BufferInterface, FontInterface};
use av_win::flags::*;
use av_win::ids;
use av_win::message::{Message, msg, vk};
use av_win::mgr::WindowManager;
use av_win::rz::{self, MessageTarget};
use av_win::script_props::{self, ResKey, ScriptParam, ScriptResources};
use av_win::services::{self, SndEventStd, SndSysInterface};
use av_win::testing::{self, MemBuffer, SoftDrawContext, TestGraphicSystem};
use av_win::types::Point;
use av_win::win::{WinInterface, WinRef, Window, finish_new};
use framework::VariantValue;
use framework::cast::*;
use framework::math::Rect;

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// A parent that logs every message reaching `DoMessage`.
struct Rec {
    win: Window,
    log: RefCell<Vec<Message>>,
    ret: Cell<bool>,
}

impl Rec {
    fn new() -> Rc<Rec> {
        finish_new(Rec { win: Window::new(), log: RefCell::new(Vec::new()), ret: Cell::new(false) })
    }
    /// The `OnCommand` notifications (type 3) as (code, p2 = ID, p3 = value).
    fn cmds(&self) -> Vec<(u32, u64, u64)> {
        self.log
            .borrow()
            .iter()
            .filter(|m| m.msg_type == msg::COMMAND)
            .map(|m| (m.p1.trunc::<u32>(), m.p2, m.p3))
            .collect()
    }
    fn of_type(&self, t: u32) -> Vec<Message> {
        self.log.borrow().iter().filter(|m| m.msg_type == t).cloned().collect()
    }
    fn clear(&self) {
        self.log.borrow_mut().clear();
    }
}

impl WinInterface for Rec {
    av_win::impl_win_plumbing!(win);
    fn do_message(&self, m: &mut Message) -> bool {
        self.log.borrow_mut().push(m.clone());
        let r = av_win::win::base::do_message(self, m);
        // `ret` answers forwarded keys only (not the key-filter envelopes).
        r || (self.ret.get() && (m.msg_type == msg::KEY_DOWN || m.msg_type == msg::KEY_UP))
    }
}

struct Env {
    wm: Rc<WindowManager>,
    gs: Rc<TestGraphicSystem>,
    parent: Rc<Rec>,
}

/// Main window 800x600, a recording parent at (100, 100)-(400, 300).
fn env() -> Env {
    rz::set_clock(None);
    services::set_ss(None);
    script_props::set_script_resources(None);
    let (wm, gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let parent = Rec::new();
    let p: WinRef = parent.clone();
    assert!(main.child_add(&p));
    parent.set_area(100, 100, 400, 300);
    Env { wm, gs, parent }
}

/// A button added to the parent at the relative area given (screen = +100).
fn add_btn(e: &Env, l: i32, t: i32, r: i32, b: i32) -> Rc<WinBtn> {
    let bt = WinBtn::new();
    let w: WinRef = bt.clone();
    let p: WinRef = e.parent.clone();
    assert!(p.child_add(&w));
    bt.set_area(l, t, r, b);
    bt
}

fn mouse(wm: &WindowManager, kind: u32, x: i32, y: i32) {
    let mut m = Message::mouse(kind, x, y, 0, 0);
    wm.process_mouse_message(&mut m);
}

fn key(wm: &WindowManager, kind: u32, k: u32) -> bool {
    let mut m = Message::key(kind, k, 0, 1);
    wm.process_keyboard_message(&mut m)
}

fn as_ref(b: &Rc<WinBtn>) -> WinRef {
    b.clone()
}

fn soft(gs: &TestGraphicSystem) -> Rc<SoftDrawContext> {
    gs.screen.soft_context()
}

fn take_log(dc: &SoftDrawContext) -> Vec<String> {
    dc.take_log()
}

/// A font with fixed metrics that records its draw calls with the colours.
struct RecFont {
    char_w: i32,
    line_h: i32,
    fg: u32,
    bg: u32,
    calls: RefCell<Vec<String>>,
}

impl RecFont {
    fn new(char_w: i32, line_h: i32) -> Rc<RecFont> {
        Rc::new(RecFont { char_w, line_h, fg: 0x0011_2233, bg: 0x0044_5566, calls: RefCell::new(Vec::new()) })
    }
}

impl FontInterface for RecFont {
    fn get_name(&self) -> String {
        "Rec".into()
    }
    fn get_style(&self) -> u32 {
        0
    }
    fn get_style_bit(&self, _bit: i32) -> bool {
        false
    }
    fn set_style(&self, _bit: i32, _on: bool) {}
    fn get_size(&self) -> u32 {
        self.line_h.cast_unsigned()
    }
    fn set_size(&self, _size: u32) {}
    fn get_font_color(&self) -> u32 {
        self.fg
    }
    fn get_font_background_color(&self) -> u32 {
        self.bg
    }
    fn set_font_color(&self, _fg: u32, _bg: u32) {}
    fn get_antialiasing(&self) -> i32 {
        0
    }
    fn set_antialiasing(&self, _mode: i32) {}
    fn get_code_page(&self) -> i32 {
        1252
    }
    fn get_line_height(&self) -> i32 {
        self.line_h
    }
    fn char_width(&self, _text: &[u8]) -> i32 {
        self.char_w
    }
    fn char_height(&self, _text: &[u8]) -> i32 {
        self.line_h
    }
    fn get_size_above_baseline(&self) -> i32 {
        self.line_h
    }
    fn get_size_below_baseline(&self) -> i32 {
        0
    }
    fn get_advance_width(&self, _text: &[u8]) -> i32 {
        self.char_w
    }
    fn calculate_words_to_fit_in_width(&self, text: &[u8], width: u32, out: &mut u32, _mode: u32) -> u32 {
        let n = (width.cast_signed() / self.char_w).min(text.len().trunc::<i32>()).max(0).cast_unsigned();
        *out = n * self.char_w.cast_unsigned();
        n
    }
    fn calculate_chars_to_fit_in_width(&self, text: &[u8], width: u32, out: &mut u32) -> u32 {
        self.calculate_words_to_fit_in_width(text, width, out, 0)
    }
    fn calculate_number_of_lines(&self, text: &[u8], width: u32) -> u32 {
        self.calls.borrow_mut().push(format!("lines({},{width})", String::from_utf8_lossy(text)));
        let per = (width.cast_signed() / self.char_w).max(1).wrap::<usize>();
        text.len().div_ceil(per).max(1).trunc::<u32>()
    }
    fn calculate_width_of_lines(&self, text: &[u8], width: u32) -> u32 {
        self.calls.borrow_mut().push(format!("width_of_lines({},{width})", String::from_utf8_lossy(text)));
        (text.len().trunc::<u32>() * self.char_w.cast_unsigned()).min(width)
    }
    fn calculate_text_area(&self, text: &[u8], r: &mut Rect, _a: bool, _b: bool) -> bool {
        r.right = r.left + text.len().trunc::<i32>() * self.char_w;
        r.bottom = r.top + self.line_h;
        true
    }
    fn calculate_text_area_ex(&self, text: &[u8], r: &mut Rect, _a: i32, _b: i32, _c: i32) -> bool {
        self.calculate_text_area(text, r, false, false)
    }
    fn text_area(&self, text: &[u8], r: &mut Rect) -> bool {
        self.calculate_text_area(text, r, false, false)
    }
    fn get_string_width(&self, text: &[u8]) -> i32 {
        text.len().trunc::<i32>() * self.char_w
    }
    fn get_string_visible_width(&self, text: &[u8], out: &mut u32) -> i32 {
        *out = (text.len().trunc::<i32>() * self.char_w).cast_unsigned();
        (*out).cast_signed()
    }
    fn format_for_ellipsis(&self, out: &mut Vec<u8>, input: &[u8], _rect: &Rect, _flag: bool) -> bool {
        out.clear();
        out.extend_from_slice(input);
        false
    }
    fn draw_text_line(
        &self,
        _t: &Rc<dyn BufferInterface>,
        x: i32,
        y: i32,
        text: &[u8],
        color: u32,
        flags: u32,
        clip: Option<&Rect>,
        _e: Option<&mut Point>,
    ) -> bool {
        let c = clip.map(|c| format!("{},{},{},{}", c.left, c.top, c.right, c.bottom)).unwrap_or_default();
        self.calls
            .borrow_mut()
            .push(format!("line({x},{y},{},{color:#x},{flags:#x},{c})", String::from_utf8_lossy(text)));
        true
    }
    fn draw_text_paragraph(
        &self,
        _t: &Rc<dyn BufferInterface>,
        r: &Rect,
        text: &[u8],
        align: i32,
        color: u32,
        flags: u32,
        clip: Option<&Rect>,
        _e: Option<&mut Point>,
    ) -> bool {
        let c = clip.map(|c| format!("{},{},{},{}", c.left, c.top, c.right, c.bottom)).unwrap_or_default();
        self.calls.borrow_mut().push(format!(
            "para({},{},{},{},{},{align},{color:#x},{flags:#x},{c})",
            r.left,
            r.top,
            r.right,
            r.bottom,
            String::from_utf8_lossy(text)
        ));
        true
    }
}

/// A sound system that records `EventCreate` / `DoEvent`.
#[derive(Default)]
struct FakeSnd {
    log: RefCell<Vec<String>>,
}

/// The sound event the fake hands out: the sound id it was created with.
struct SndEvt(u32);
impl SndEventStd for SndEvt {}

impl SndSysInterface for FakeSnd {
    fn event_create(&self, class: u32, iid: u32, id: u32, a: u32, b: u32, c: u32) -> Option<Rc<dyn SndEventStd>> {
        self.log.borrow_mut().push(format!("create({class},{iid},{id:#x},{a},{b},{c})"));
        Some(Rc::new(SndEvt(id)))
    }
    fn do_event(&self, ev: &Rc<dyn SndEventStd>) -> bool {
        self.log
            .borrow_mut()
            .push(format!("do({:#x})", (&**ev as &dyn std::any::Any).downcast_ref::<SndEvt>().unwrap().0));
        true
    }
}

/// The tool tip manager side of the message server.
#[derive(Default)]
struct TipTarget {
    starts: RefCell<Vec<TooltipInfo>>,
    hides: RefCell<Vec<u64>>,
    next_id: Cell<u32>,
}

impl MessageTarget for TipTarget {
    fn do_message(&self, m: &mut Message) -> bool {
        match m.msg_type {
            btn::MSG_TIP_START => {
                let info = m.tip_info().unwrap();
                self.next_id.set(self.next_id.get() + 1);
                info.borrow_mut().tip_id = 100 + self.next_id.get();
                self.starts.borrow_mut().push(info.borrow().clone());
            }
            btn::MSG_TIP_HIDE => self.hides.borrow_mut().push(m.p1),
            _ => {}
        }
        true
    }
}

fn strip(frames: u32, fw: u32, fh: u32) -> Rc<MemBuffer> {
    MemBuffer::new(frames * fw, fh)
}

// ---------------------------------------------------------------------------
// Constants and defaults
// ---------------------------------------------------------------------------

#[test]
fn constants_match_the_binary() {
    // The button class is registered with the COM director and answers interface queries for its class ID.
    assert_eq!(btn::CLSID_GZWINBTN, 585956423);
    assert_eq!(btn::IID_IGZWINBTN, 34832);
    // Activated and right-clicked notifications are sent to the parent. The flag values 0x2872_59F7 to 0x2872_59F9 are the neighbouring notification codes handled by `set_btn_flag`.
    assert_eq!(btn::NOTIFY_ACTIVATED, 0x2872_59F6);
    assert_eq!(btn::NOTIFY_RIGHT_CLICK, 0x2872_59F0);
    assert_eq!(btn::NOTIFY_STATE, 0x2872_59F7);
    assert_eq!(btn::NOTIFY_PRESSED, 0x2872_59F8);
    assert_eq!(btn::NOTIFY_HOVER, 0x2872_59F9);
    // The flash timer callback is delivered as message `0xC7EC_278E`, which is dispatched in the message handler.
    assert_eq!(btn::MSG_FLASH, 0xC7EC_278E);
    // Shows and hides the tool tip. The start message uses code `0x22C0_10D0`.
    assert_eq!(btn::MSG_TIP_START, 0x22C0_10D0);
    assert_eq!(btn::MSG_TIP_HIDE, 0x22C0_10D8);
    // Playing a sound creates a sound event with type 1 and IID `0x5B52_3BA4`.
    assert_eq!(services::IID_SND_EVENT, 0x5B52_3BA4);
}

#[test]
fn defaults_from_the_constructor() {
    let e = env();
    let b = WinBtn::new();
    // ctor: f158 |= 0x6A0; SetFlag(0x800, false); SetFillColor(0xFFC0C0C0)
    assert_eq!(b.btn_flags(), 0x6A0);
    assert!(!b.get_flag(SORTABLE));
    assert_eq!(b.win.flags(), DEFAULT_FLAGS & !SORTABLE);
    assert_eq!(b.get_fill_color_rgb(), 0xFFC0_C0C0);
    // memset_pattern16(0x1AC, {0x8000000 x4}, 24): six unset colour slots
    for i in 0..6 {
        assert_eq!(b.get_font_color(i), None);
    }
    // 0x234 = 0, 0x238 = 0xFFFFE0, 0x23C = 0
    assert_eq!(b.get_tip_color(0), (0, 0, 0));
    assert_eq!(b.get_tip_color(1), (0xFF, 0xFF, 0xE0));
    assert_eq!(b.get_tip_color(2), (0, 0, 0));
    assert_eq!(b.get_style(), 0);
    assert_eq!(b.get_caption_style(), 0);
    assert_eq!(b.get_gutters(), (0, 0, 0, 0));
    assert_eq!(b.get_font_style(), None);
    assert_eq!(b.get_tip_placement_type(), 0);
    assert_eq!(b.flash_count(), 0);
    assert!(!b.flash_timer_running());
    for i in 0..3 {
        assert_eq!(b.get_sound_id(i), 0);
    }
    // The interface lookup: 34832 and Window's IIDs.
    assert!(b.query_interface(34832));
    assert!(b.query_interface(ids::IID_IGZWIN));
    assert!(b.query_interface(ids::IID_GZWIN_BASE));
    assert!(b.query_interface(ids::IID_IGZUNKNOWN));
    assert!(!b.query_interface(ids::IID_IGZWINTEXT));
    // The factory is registered under the CLSID.
    let w = av_win::com::create_window(btn::CLSID_GZWINBTN).expect("factory");
    assert!(as_btn(w.as_win()).is_some());
    let _ = e;
}

#[test]
fn init_takes_the_default_style_bitmap_and_sounds() {
    let e = env();
    // A WCM with the button bitmap and a sound manager.
    struct Snd;
    impl SndMgrInterface for Snd {
        fn set_system_snd_vol(&self, _v: i32) {}
        fn get_system_snd_vol(&self) -> i32 {
            0
        }
        fn system_snd_id(&self, i: i32) -> u32 {
            0x500 + i.cast_unsigned()
        }
        fn set_system_snd_id(&self, _i: i32, _id: u32) {}
    }
    let wcm = services::wcm().unwrap();
    wcm.shutdown();
    set_snd_mgr_service(Some(Rc::new(Snd)));
    wcm.init();
    set_snd_mgr_service(None);
    let bmp: Rc<dyn BufferInterface> = strip(4, 20, 10);
    wcm.set_system_bmp(sys::BMP_BUTTON, Some(bmp.clone()));
    let b = WinBtn::new();
    b.set_sound_id(1, 0x77);
    let w: WinRef = b.clone();
    let p: WinRef = e.parent.clone();
    assert!(p.child_add(&w));
    // Init: SetStyle(2, SystemBMP(-392806671), &its area) → 4 frames of 20x10.
    assert_eq!(b.get_style(), style::PUSH);
    assert_eq!(b.layout_mode(), 1);
    assert_eq!(b.get_image_area(), Rect::new(0, 0, 20, 10));
    assert!(b.get_buffer().is_some());
    // Unset sound IDs come from SystemSndID(i); set ones stay.
    assert_eq!((b.get_sound_id(0), b.get_sound_id(1), b.get_sound_id(2)), (0x500, 0x77, 0x502));
    // FIT_TO_CONTENT: GetMinMaxInfo of style 2 without caption = image size.
    assert_eq!(b.get_area(), Rect::new(0, 0, 20, 10));
}

// ---------------------------------------------------------------------------
// Press / release / toggle / radio
// ---------------------------------------------------------------------------

#[test]
fn press_and_release_inside_activates_on_release() {
    let e = env();
    let b = add_btn(&e, 10, 10, 110, 40);
    b.set_id(42);
    mouse(&e.wm, msg::MOUSE_DOWN_L, 150, 120);
    assert!(b.get_btn_flag(btn_flag::PRESSED));
    assert!(e.wm.get_capture().is_some_and(|c| c.win().handle() == b.win.handle()));
    e.wm.process_posted_messages();
    // Enter (hover) then pressed; nothing activated yet.
    assert_eq!(e.parent.cmds(), vec![(btn::NOTIFY_HOVER, 42, 1), (btn::NOTIFY_PRESSED, 42, 1)]);
    e.parent.clear();
    mouse(&e.wm, msg::MOUSE_UP_L, 150, 120);
    e.wm.process_posted_messages();
    // On left mouse-up the button is released, toggled and activated. The capture release that follows clears the hover flag.
    assert_eq!(
        e.parent.cmds(),
        vec![
            (btn::NOTIFY_PRESSED, 42, 0),
            (btn::NOTIFY_STATE, 42, 1),
            (btn::NOTIFY_ACTIVATED, 42, 1),
            (btn::NOTIFY_HOVER, 42, 0),
        ]
    );
    assert!(e.wm.get_capture().is_none());
    // A push button flips its state bit too.
    assert!(b.is_on());
}

#[test]
fn release_outside_does_not_activate() {
    let e = env();
    let b = add_btn(&e, 10, 10, 110, 40);
    mouse(&e.wm, msg::MOUSE_DOWN_L, 150, 120);
    // Captured: moves outside reach the button, which ignores them.
    mouse(&e.wm, msg::MOUSE_MOVE, 350, 250);
    assert!(b.get_btn_flag(btn_flag::PRESSED));
    mouse(&e.wm, msg::MOUSE_UP_L, 350, 250);
    e.wm.process_posted_messages();
    let codes: Vec<u32> = e.parent.cmds().iter().map(|c| c.0).collect();
    assert_eq!(codes, vec![btn::NOTIFY_HOVER, btn::NOTIFY_PRESSED, btn::NOTIFY_PRESSED, btn::NOTIFY_HOVER]);
    assert!(!b.is_on());
    assert!(e.wm.get_capture().is_none());
}

#[test]
fn toggle_button_alternates_state() {
    let e = env();
    let b = add_btn(&e, 10, 10, 110, 40);
    b.set_id(7);
    assert!(b.set_style(style::TOGGLE, Some(strip(4, 100, 30)), None));
    for expected in [1u64, 0, 1] {
        e.parent.clear();
        mouse(&e.wm, msg::MOUSE_DOWN_L, 150, 120);
        mouse(&e.wm, msg::MOUSE_UP_L, 150, 120);
        e.wm.process_posted_messages();
        let c = e.parent.cmds();
        assert!(c.contains(&(btn::NOTIFY_STATE, 7, expected)));
        assert!(c.contains(&(btn::NOTIFY_ACTIVATED, 7, expected)));
        assert_eq!(b.is_on(), expected == 1);
    }
}

#[test]
fn radio_style_uses_eight_frames_and_no_label_shift() {
    let e = env();
    let b = add_btn(&e, 10, 10, 110, 40);
    assert!(b.get_btn_flag(btn_flag::SHIFT_LABEL_PRESSED));
    // Style 4 maps to mode 2 and clears flag `0x80`. The strip width is divided by 8.
    assert!(b.set_style(style::RADIO_CHECK, Some(strip(8, 12, 12)), None));
    assert!(!b.get_btn_flag(btn_flag::SHIFT_LABEL_PRESSED));
    assert_eq!(b.layout_mode(), 2);
    assert_eq!(b.get_image_w(), 12);
    // Off, normal → frame 1; check it → frame 0.
    b.set_btn_flag(btn_flag::HOVER, false);
    assert_eq!(b.image_frame_x(), 12);
    b.set_checked(true);
    assert_eq!(b.image_frame_x(), 0);
    // A click toggles it like a toggle button (exclusivity is WinOptGrp's).
    mouse(&e.wm, msg::MOUSE_DOWN_L, 115, 115);
    // pressed + on → frame 4
    assert_eq!(b.image_frame_x(), 48);
    mouse(&e.wm, msg::MOUSE_UP_L, 115, 115);
    assert!(!b.is_checked());
    // disabled: (on ^ 7) → off = frame 7
    b.set_flag(ENABLED, false);
    assert_eq!(b.image_frame_x(), 7 * 12);
}

#[test]
fn activate_on_down_flag() {
    let e = env();
    let b = add_btn(&e, 10, 10, 110, 40);
    b.set_btn_flag(btn_flag::ACTIVATE_ON_DOWN, true);
    mouse(&e.wm, msg::MOUSE_DOWN_L, 150, 120);
    e.wm.process_posted_messages();
    let codes: Vec<u32> = e.parent.cmds().iter().map(|c| c.0).collect();
    assert_eq!(codes, vec![btn::NOTIFY_HOVER, btn::NOTIFY_PRESSED, btn::NOTIFY_STATE, btn::NOTIFY_ACTIVATED]);
    e.parent.clear();
    mouse(&e.wm, msg::MOUSE_UP_L, 150, 120);
    e.wm.process_posted_messages();
    let codes: Vec<u32> = e.parent.cmds().iter().map(|c| c.0).collect();
    assert_eq!(codes, vec![btn::NOTIFY_PRESSED, btn::NOTIFY_HOVER]);
    // With RIGHT_ACTIVATES the left button never activates ((f & 0x802) == 2).
    b.set_btn_flag(btn_flag::RIGHT_ACTIVATES, true);
    e.parent.clear();
    mouse(&e.wm, msg::MOUSE_DOWN_L, 150, 120);
    mouse(&e.wm, msg::MOUSE_UP_L, 150, 120);
    e.wm.process_posted_messages();
    assert!(!e.parent.cmds().iter().any(|c| c.0 == btn::NOTIFY_ACTIVATED));
}

#[test]
fn right_click_path() {
    let e = env();
    let b = add_btn(&e, 10, 10, 110, 40);
    b.set_id(9);
    // Right mouse-up inside the button fires the right-clicked notification with value 0.
    mouse(&e.wm, msg::MOUSE_DOWN_R, 150, 120);
    mouse(&e.wm, msg::MOUSE_UP_R, 150, 120);
    e.wm.process_posted_messages();
    assert_eq!(
        e.parent.cmds(),
        vec![
            (btn::NOTIFY_HOVER, 9, 1),
            (btn::NOTIFY_PRESSED, 9, 1),
            (btn::NOTIFY_PRESSED, 9, 0),
            (btn::NOTIFY_RIGHT_CLICK, 9, 0),
            (btn::NOTIFY_HOVER, 9, 0),
        ]
    );
    assert!(!b.is_on());
    // Released outside: nothing.
    e.parent.clear();
    mouse(&e.wm, msg::MOUSE_DOWN_R, 150, 120);
    mouse(&e.wm, msg::MOUSE_UP_R, 390, 290);
    e.wm.process_posted_messages();
    assert!(!e.parent.cmds().iter().any(|c| c.0 == btn::NOTIFY_RIGHT_CLICK));
    // RIGHT_ACTIVATES: the right button toggles and activates.
    b.set_btn_flag(btn_flag::RIGHT_ACTIVATES, true);
    e.parent.clear();
    mouse(&e.wm, msg::MOUSE_DOWN_R, 150, 120);
    mouse(&e.wm, msg::MOUSE_UP_R, 150, 120);
    e.wm.process_posted_messages();
    assert!(e.parent.cmds().contains(&(btn::NOTIFY_ACTIVATED, 9, 1)));
    // ACTIVATE_ON_DOWN without RIGHT_ACTIVATES: right click on the down.
    b.set_btn_flag(btn_flag::RIGHT_ACTIVATES, false);
    b.set_btn_flag(btn_flag::ACTIVATE_ON_DOWN, true);
    e.parent.clear();
    mouse(&e.wm, msg::MOUSE_DOWN_R, 150, 120);
    e.wm.process_posted_messages();
    assert_eq!(e.parent.cmds().last(), Some(&(btn::NOTIFY_RIGHT_CLICK, 9, 0)));
    mouse(&e.wm, msg::MOUSE_UP_R, 150, 120);
}

#[test]
fn disabled_button_gets_no_clicks() {
    let e = env();
    let b = add_btn(&e, 10, 10, 110, 40);
    assert!(b.set_style(style::PUSH, Some(strip(4, 100, 30)), None));
    b.set_flag(ENABLED, false);
    // SetFlag(2) re-layouts: frame 0 for a disabled push button.
    assert_eq!(b.image_frame_x(), 0);
    e.parent.clear();
    mouse(&e.wm, msg::MOUSE_DOWN_L, 150, 120);
    mouse(&e.wm, msg::MOUSE_UP_L, 150, 120);
    e.wm.process_posted_messages();
    // The parent got the clicks itself; the button posted nothing.
    assert!(e.parent.cmds().is_empty());
    assert_eq!(e.parent.of_type(msg::MOUSE_DOWN_L).len(), 1);
    assert!(!b.get_btn_flag(btn_flag::PRESSED));
    b.set_flag(ENABLED, true);
    assert_eq!(b.image_frame_x(), 100);
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

#[test]
fn space_presses_and_return_activates() {
    let e = env();
    let b = add_btn(&e, 10, 10, 110, 40);
    b.set_id(5);
    let w = as_ref(&b);
    e.wm.set_focus(Some(&w));
    // Pressing space sends message 7 to the button itself with arguments 1 and 1, plus the key flags.
    assert!(key(&e.wm, msg::KEY_DOWN, vk::SPACE));
    assert!(b.get_btn_flag(btn_flag::SPACE_DOWN));
    assert!(b.get_btn_flag(btn_flag::PRESSED));
    // Auto-repeat is ignored.
    assert!(key(&e.wm, msg::KEY_DOWN, vk::SPACE));
    e.wm.process_posted_messages();
    assert_eq!(e.parent.cmds(), vec![(btn::NOTIFY_PRESSED, 5, 1)]);
    e.parent.clear();
    // Key up: SendMsg(this, 10, 1, 1, flags): released at (1, 1), inside.
    assert!(key(&e.wm, msg::KEY_UP, vk::SPACE));
    assert!(!b.get_btn_flag(btn_flag::SPACE_DOWN));
    e.wm.process_posted_messages();
    // No mouse enter happened, so the capture release has no hover to clear.
    assert_eq!(
        e.parent.cmds(),
        vec![(btn::NOTIFY_PRESSED, 5, 0), (btn::NOTIFY_STATE, 5, 1), (btn::NOTIFY_ACTIVATED, 5, 1)]
    );
    e.parent.clear();
    // Return: ButtonActivated only (no toggle: value = current state).
    assert!(key(&e.wm, msg::KEY_DOWN, vk::RETURN));
    e.wm.process_posted_messages();
    assert_eq!(e.parent.cmds(), vec![(btn::NOTIFY_ACTIVATED, 5, 1)]);
}

#[test]
fn other_keys_go_to_the_notification_target() {
    let e = env();
    let b = add_btn(&e, 10, 10, 110, 40);
    let w = as_ref(&b);
    e.wm.set_focus(Some(&w));
    e.parent.clear();
    // SendMsg(notificationTarget, 5, key, flags, 0) and its result.
    assert!(!key(&e.wm, msg::KEY_DOWN, vk::LEFT));
    e.parent.ret.set(true);
    assert!(key(&e.wm, msg::KEY_UP, vk::LEFT));
    let downs = e.parent.of_type(msg::KEY_DOWN);
    let ups = e.parent.of_type(msg::KEY_UP);
    assert_eq!(downs.len(), 1);
    assert_eq!((downs[0].p1, downs[0].p2, downs[0].p3), (u64::from(vk::LEFT), 0, 0));
    assert_eq!(ups.len(), 1);
    // Directly, without a target: false.
    let lone = WinBtn::new();
    assert!(!lone.on_key_down(vk::LEFT, 0));
}

#[test]
fn key_equivalent_resets_the_caption() {
    let e = env();
    let b = add_btn(&e, 10, 10, 110, 40);
    b.set_font(Some(RecFont::new(8, 12)));
    WinInterface::set_caption(&*b, "Go");
    assert!(b.get_btn_flag(btn_flag::CAPTION));
    // Clear the caption flag directly. Setting the key equivalent re-applies the current caption, which sets the flag again.
    b.set_btn_flag(btn_flag::CAPTION, false);
    b.set_key_equivalent(0x0002_0047);
    assert_eq!(b.get_key_equivalent(), 0x0002_0047);
    assert!(b.check_key_equivalent(0x47, 2));
    assert!(b.get_btn_flag(btn_flag::CAPTION));
    assert_eq!(b.text_size(), (16, 12));
    // An empty caption clears CAPTION.
    WinInterface::set_caption(&*b, "");
    assert!(!b.get_btn_flag(btn_flag::CAPTION));
    assert_eq!(b.text_size(), (0, 0));
}

// ---------------------------------------------------------------------------
// Notifications without a target, flash, sounds, tips
// ---------------------------------------------------------------------------

#[test]
fn notifications_without_a_target_are_broadcast() {
    let e = env();
    let lone = WinBtn::new();
    lone.set_id(3);
    // PostMsg(null, …): ProcessPostedMessages hands it to every valid window.
    lone.button_activated();
    assert_eq!(e.wm.posted_count(), 1);
    e.wm.process_posted_messages();
    assert_eq!(e.parent.cmds(), vec![(btn::NOTIFY_ACTIVATED, 3, 0)]);
}

#[test]
fn flash_timer_steps_the_counter() {
    let e = env();
    let clock = Rc::new(Cell::new(1000u32));
    let c2 = clock.clone();
    rz::set_clock(Some(Rc::new(move || c2.get())));
    let b = add_btn(&e, 10, 10, 110, 40);
    assert!(b.set_style(style::PUSH, Some(strip(4, 100, 30)), None));
    // Flash sets the counter, re-lays out the button, and starts the periodic timer with the given period.
    assert!(b.flash(3, 100));
    assert!(b.flash_timer_running());
    assert_eq!(b.flash_count(), 3);
    // Odd counter → highlighted frame 3.
    assert_eq!(b.image_frame_x(), 300);
    let mut frames = Vec::new();
    for _ in 0..5 {
        clock.set(clock.get() + 100);
        // The timer callback posts MSG_FLASH to the button through WM().
        rz::poll_timers();
        assert!(e.wm.posted_count() <= 1);
        e.wm.process_posted_messages();
        frames.push((b.flash_count(), b.image_frame_x()));
    }
    // DoMessage lays out with the old counter, then decrements; at 0 the
    // timer stops (the counter stays 0).
    assert_eq!(frames, vec![(2, 300), (1, 100), (0, 300), (0, 100), (0, 100)]);
    assert!(!b.flash_timer_running());
    // A count of -1 (`u32::MAX`) and -2 both end at -1, since the stored value is -2 and is then incremented by one.
    assert!(b.flash(u32::MAX, 100));
    clock.set(clock.get() + 100);
    e.wm.on_tick(0);
    assert_eq!(b.flash_count(), -1);
    let mut m = Message::new(btn::MSG_FLASH, 0, 0, 0);
    b.flash(u32::MAX - 1, 100);
    assert_eq!(b.flash_count(), -2);
    assert!(b.do_message(&mut m));
    assert_eq!(b.flash_count(), -1);
    rz::set_clock(None);
}

#[test]
fn sounds_are_requested_through_the_sound_system() {
    let e = env();
    let snd = Rc::new(FakeSnd::default());
    services::set_ss(Some(snd.clone()));
    let b = add_btn(&e, 10, 10, 110, 40);
    b.set_sound_id(btn::sound::DOWN, 0x111);
    b.set_sound_id(btn::sound::UP, 0x222);
    b.set_sound_id(btn::sound::ACTIVATE, 0x333);
    mouse(&e.wm, msg::MOUSE_DOWN_L, 150, 120);
    mouse(&e.wm, msg::MOUSE_UP_L, 150, 120);
    let iid = services::IID_SND_EVENT;
    assert_eq!(
        *snd.log.borrow(),
        vec![
            format!("create(1,{iid},0x111,0,0,0)"),
            "do(0x111)".to_string(),
            format!("create(1,{iid},0x222,0,0,0)"),
            "do(0x222)".to_string(),
            format!("create(1,{iid},0x333,0,0,0)"),
            "do(0x333)".to_string(),
        ]
    );
    // A 0 ID plays nothing.
    snd.log.borrow_mut().clear();
    b.set_sound_id(btn::sound::DOWN, 0);
    b.play_sound(btn::sound::DOWN);
    assert!(snd.log.borrow().is_empty());
    services::set_ss(None);
}

#[test]
fn tool_tip_messages() {
    let e = env();
    let tips = Rc::new(TipTarget::default());
    let target: Rc<dyn MessageTarget> = tips.clone();
    let ms = services::ms().unwrap();
    ms.add_notification(&target, btn::MSG_TIP_START);
    ms.add_notification(&target, btn::MSG_TIP_HIDE);
    let b = add_btn(&e, 10, 10, 110, 40);
    // No tip text: entering shows nothing.
    mouse(&e.wm, msg::MOUSE_MOVE, 150, 120);
    assert!(tips.starts.borrow().is_empty());
    mouse(&e.wm, msg::MOUSE_MOVE, 390, 290);
    b.set_tip_text("Hello");
    assert!(b.get_btn_flag(btn_flag::HAS_TIP));
    b.set_tip_placement_type(0x40);
    b.set_tip_color(0, 1, 2, 3);
    mouse(&e.wm, msg::MOUSE_MOVE, 150, 120);
    assert_eq!(
        tips.starts.borrow().last().cloned(),
        Some(TooltipInfo {
            version: 1,
            // (0x6A0 & 0x600) >> 9 = 3, | placement
            flags: 0x43,
            text: Some("Hello".into()),
            rect: Rect::new(110, 110, 210, 140),
            text_color: 0x010203,
            background_color: 0xFFFFE0,
            border_color: 0,
            tip_id: 101,
        })
    );
    assert_eq!(b.tip_id(), 101);
    // Pressing hides the tip by its ID.
    tips.hides.borrow_mut().clear();
    mouse(&e.wm, msg::MOUSE_DOWN_L, 150, 120);
    assert_eq!(tips.hides.borrow().first(), Some(&101));
    mouse(&e.wm, msg::MOUSE_UP_L, 150, 120);
    // Anchored at the offsets (window → screen) with 0x1_0000.
    b.set_tip_placement_type(btn::TIP_PLACE_AT_OFFSETS);
    b.set_tip_placement_offsets(5, -3);
    assert_eq!(b.get_tip_placement_offsets(), (5, -3));
    assert!(b.show_tip());
    let last = tips.starts.borrow().last().cloned().unwrap();
    assert_eq!(last.rect, Rect::new(115, 107, 115, 107));
    assert_eq!(last.flags, 0x1_0003);
    // An empty text clears the flag and hides.
    tips.hides.borrow_mut().clear();
    b.set_tip_text("");
    assert!(!b.get_btn_flag(btn_flag::HAS_TIP));
    assert_eq!(*tips.hides.borrow(), vec![102]);
    assert!(!b.show_tip());
}

// ---------------------------------------------------------------------------
// Layout, sizes
// ---------------------------------------------------------------------------

#[test]
fn caption_layout_and_alignment() {
    let e = env();
    let b = add_btn(&e, 10, 10, 110, 40);
    b.set_font(Some(RecFont::new(8, 12)));
    WinInterface::set_caption(&*b, "OK");
    // Style 2 without an image: SetStyle left layout mode 0.
    assert_eq!(b.layout_mode(), 0);
    // Centre: ((100 - 16) / 2, (30 - 12) / 2)
    assert_eq!(b.text_pos(), (42, 9));
    // Caption alignment is looked up by shifting the constant `0x2_0000_0001` right by `style << 4` bits.
    b.set_caption_style(btn::caption_style::LEFT);
    assert_eq!((b.text_pos(), b.text_align()), ((0, 9), 0));
    b.set_caption_style(btn::caption_style::RIGHT);
    assert_eq!((b.text_pos(), b.text_align()), ((84, 9), 2));
    b.set_caption_style(btn::caption_style::CENTER);
    assert_eq!(b.text_align(), 1);
    // Gutters shrink the rect in mode 0.
    b.set_gutters(10, 4, 30, 0);
    assert_eq!(b.text_pos(), (10 + (60 - 16) / 2, 4 + (26 - 12) / 2));
    b.set_gutters2(2, 3);
    assert_eq!(b.get_gutters(), (2, 3, 2, 3));
    assert_eq!(b.get_gutters2(), (2, 3));
    // An unknown caption style puts the text at (0, 0).
    b.set_caption_style(5);
    assert_eq!(b.text_pos(), (0, 0));
}

#[test]
fn radio_layout_puts_the_image_beside_the_caption() {
    let e = env();
    let b = add_btn(&e, 10, 10, 110, 40);
    b.set_font(Some(RecFont::new(8, 12)));
    WinInterface::set_caption(&*b, "Opt");
    b.set_style(style::RADIO_CHECK, Some(strip(8, 16, 16)), None);
    b.set_gutters(4, 2, 0, 0);
    // Caption style 0: image at x 0, centred; text rect {16 + 4, 2, 24 + 20, 12 + 2}.
    assert_eq!(b.image_pos(), (0, 7));
    assert_eq!(b.text_pos(), (20, 2));
    // Caption style 1 (left): the image moves to the right edge.
    b.set_caption_style(btn::caption_style::LEFT);
    assert_eq!(b.image_pos(), (100 - 16, 7));
    assert_eq!(b.text_pos(), (4, 2));
    // Caption style 3 in mode 2: on_layout returns false before touching the
    // image or text position.
    assert!(b.set_caption_style(3));
    assert_eq!(b.image_pos(), (100 - 16, 7));
    assert_eq!(b.text_pos(), (4, 2));
}

#[test]
fn min_max_info_and_fit_size() {
    let e = env();
    let b = add_btn(&e, 10, 10, 110, 40);
    b.set_font(Some(RecFont::new(8, 12)));
    WinInterface::set_caption(&*b, "OK");
    b.set_gutters(2, 3, 4, 5);
    let mut r = Rect::new(0, 0, 0, 0);
    // Style 2, caption, no image: max(gutters + text, image) per axis.
    assert!(b.get_min_max_info(&mut r));
    assert_eq!(r, Rect::new(22, 20, 0x7FFF_FFFF, 0x7FFF_FFFF));
    assert!(b.fit_size_to_content());
    assert_eq!(b.get_area(), Rect::new(10, 10, 32, 30));
    // Style 1: gutters + text.
    b.set_style(style::TEXT, None, None);
    assert!(b.get_min_max_info(&mut r));
    assert_eq!(r, Rect::new(22, 20, 0x7FFF_FFFF, 0x7FFF_FFFF));
    // Style 4 with caption: image + text + horizontal gutters, max(image, text) high.
    b.set_style(style::RADIO_CHECK, Some(strip(8, 10, 30)), None);
    assert!(b.get_min_max_info(&mut r));
    assert_eq!(r, Rect::new(10 + 16 + 6, 30, 0x7FFF_FFFF, 30));
    // Style 4 without caption: the frame size, bounded.
    WinInterface::set_caption(&*b, "");
    assert!(b.get_min_max_info(&mut r));
    assert_eq!(r, Rect::new(10, 30, 10, 30));
}

#[test]
fn set_area_clamps_negative_sizes() {
    let e = env();
    let b = add_btn(&e, 10, 10, 110, 40);
    b.set_area(50, 60, 40, 30);
    assert_eq!(b.get_area(), Rect::new(50, 60, 50, 60));
}

#[test]
fn image_strip_rect_and_button_style() {
    let e = env();
    let b = add_btn(&e, 10, 10, 110, 40);
    // With a rect: frame width = (r - l) / frames + l, bottom = r.b.
    let img: Rc<dyn BufferInterface> = strip(4, 25, 20);
    assert!(b.set_style(style::PUSH, Some(img.clone()), Some(&Rect::new(4, 2, 104, 22))));
    assert_eq!(b.get_image_area(), Rect::new(4, 2, 29, 22));
    assert_eq!((b.get_image_w(), b.get_image_h()), (25, 20));
    // The whole strip is four times the frame size, then the style is set to 4.
    assert!(b.set_button_style(style::RADIO_CHECK));
    assert_eq!(b.get_image_area(), Rect::new(4, 2, (100 / 8) + 4, 22));
    // Style 1 keeps the image; style 0 is refused; unknown styles too.
    assert!(b.set_style(style::TEXT, None, None));
    assert_eq!(b.layout_mode(), 0);
    assert!(b.get_buffer().is_some());
    assert!(!b.set_style(0, None, None));
    assert!(!b.set_style(9, None, None));
    assert_eq!(b.get_style(), 9);
    // No image and no rect: mode 0 and false.
    assert!(!b.set_style(style::PUSH, None, None));
    assert_eq!(b.layout_mode(), 0);
    // SetBuffer: SetStyle(style, image, null).
    b.set_style(style::PUSH, Some(img.clone()), None);
    let other: Rc<dyn BufferInterface> = strip(4, 10, 10);
    assert!(b.set_buffer(Some(other.clone())));
    assert_eq!(b.get_image_area(), Rect::new(0, 0, 10, 10));
}

#[test]
fn font_colours() {
    let e = env();
    let b = add_btn(&e, 10, 10, 110, 40);
    b.set_font_color(btn::font_color::HIGHLIGHT, 0x123456);
    // SetFont fills only the unset slots: fg into even, bg into odd slots.
    let f = RecFont::new(8, 12);
    b.set_font(Some(f.clone()));
    assert_eq!(b.get_font_color(0), Some(0x0011_2233));
    assert_eq!(b.get_font_color(1), Some(0x0044_5566));
    assert_eq!(b.get_font_color(2), Some(0x123456));
    assert_eq!(b.get_font_color(3), Some(0x0044_5566));
    // Color versions convert through the buffer drawn to (test: identity + alpha).
    b.set_font_color_rgb(4, 0x00AB_CDEF);
    assert_eq!(b.get_font_color(4), Some(0x00AB_CDEF));
    assert_eq!(b.get_font_color_rgb(4), Some(0xFFAB_CDEF));
    // ClearFontColor → SetFontColor(slot, 0x8000000) → unset.
    b.clear_font_color(4);
    assert_eq!(b.get_font_color(4), None);
    assert_eq!(b.get_font_color_rgb(4), None);
    // SetFontStyle after Init: SetFont(SystemFont(id)).
    let wcm = services::wcm().unwrap();
    let f2: Rc<dyn FontInterface> = RecFont::new(6, 10);
    wcm.set_system_font(77, Some(f2.clone()));
    b.set_font_style(77);
    assert_eq!(b.get_font_style(), Some(77));
    assert!(b.font().is_some_and(|f| Rc::ptr_eq(&f, &f2)));
}

// ---------------------------------------------------------------------------
// Paint call sequences
// ---------------------------------------------------------------------------

#[test]
fn paint_flat_states() {
    let e = env();
    let dc = soft(&e.gs);
    let b = add_btn(&e, 10, 10, 110, 40);
    // DrawRaisedRect(areaToDrawTo, 0xFFC0C0C0, raised): fill, light top/left
    // (192 + 56), dark bottom/right (192 - 56).
    let raised = vec![
        "SetColor(0xffc0c0c0)",
        "Fill(0,0,100,30)",
        "SetColor(0xfff8f8f8)",
        "Fill(0,0,100,1)",
        "Fill(0,0,1,30)",
        "SetColor(0xff888888)",
        "Fill(1,29,100,30)",
        "Fill(99,1,100,30)",
    ];
    take_log(&dc);
    b.on_paint();
    assert_eq!(take_log(&dc), raised);
    // Pressed push button: sunken (the colours swap).
    b.set_btn_flag(btn_flag::PRESSED, true);
    take_log(&dc);
    b.on_paint();
    let log = take_log(&dc);
    assert_eq!(log[2], "SetColor(0xff888888)");
    assert_eq!(log[5], "SetColor(0xfff8f8f8)");
    b.set_btn_flag(btn_flag::PRESSED, false);
    // Hover: plus DrawRectangleOutline(inset 1, white, 1).
    b.set_btn_flag(btn_flag::HOVER, true);
    take_log(&dc);
    b.on_paint();
    let mut expect = raised.clone();
    expect.extend([
        "PushState",
        "SetLineThickness(1)",
        "SetColor(0xffffffff)",
        "Fill(1,1,99,2)",
        "Fill(1,2,2,29)",
        "Fill(99,2,100,29)",
        "Fill(1,29,100,30)",
        "PopState",
    ]);
    assert_eq!(take_log(&dc), expect);
    // NO_FRAME: nothing at all.
    b.set_btn_flag(btn_flag::NO_FRAME, true);
    take_log(&dc);
    b.on_paint();
    assert!(take_log(&dc).is_empty());
    // A toggle that is on is sunken while not pressed.
    b.set_btn_flag(btn_flag::NO_FRAME, false);
    b.set_btn_flag(btn_flag::HOVER, false);
    b.set_style(style::TOGGLE, None, None);
    b.toggle_on();
    take_log(&dc);
    b.on_paint();
    assert_eq!(take_log(&dc)[2], "SetColor(0xff888888)");
}

#[test]
fn paint_image_frames_and_edges() {
    let e = env();
    let dc = soft(&e.gs);
    let b = add_btn(&e, 10, 10, 20, 18);
    b.set_style(style::PUSH, Some(strip(4, 10, 8)), None);
    let frame = |b: &WinBtn| -> String {
        take_log(&dc);
        b.on_paint();
        take_log(&dc).join(" ")
    };
    // Paints the button bitmap as a single blit of the current frame.
    assert_eq!(frame(&b), "Blt(10,0,20,8 -> 0,0,10,8)");
    b.set_btn_flag(btn_flag::PRESSED, true);
    assert_eq!(frame(&b), "Blt(20,0,30,8 -> 0,0,10,8)");
    b.set_btn_flag(btn_flag::PRESSED, false);
    b.set_btn_flag(btn_flag::HOVER, true);
    assert_eq!(frame(&b), "Blt(30,0,40,8 -> 0,0,10,8)");
    b.set_btn_flag(btn_flag::HOVER, false);
    b.set_flag(ENABLED, false);
    assert_eq!(frame(&b), "Blt(0,0,10,8 -> 0,0,10,8)");
    b.set_flag(ENABLED, true);
    // Wider than a frame and FIT_TO_CONTENT: still a plain Blt.
    b.set_area(10, 10, 40, 34);
    assert_eq!(frame(&b), "Blt(10,0,20,8 -> 0,0,10,8)");
    // Without FIT_TO_CONTENT: the frame as a 3x3 grid (10 / 3, 8 / 3 tiles).
    b.set_btn_flag(btn_flag::FIT_TO_CONTENT, false);
    take_log(&dc);
    b.on_paint();
    assert_eq!(
        take_log(&dc),
        vec![
            "PushState",
            "SetColor(0xffffffff)",
            "Blt(10,0,13,2 -> 0,0,3,2)",
            "BltTiled(13,0,16,2 -> 3,0,27,2)",
            "Blt(16,0,19,2 -> 27,0,30,2)",
            "BltTiled(10,2,13,4 -> 0,2,3,22)",
            "BltTiled(13,2,16,4 -> 3,2,27,22)",
            "BltTiled(16,2,19,4 -> 27,2,30,22)",
            "Blt(10,4,13,6 -> 0,22,3,24)",
            "BltTiled(13,4,16,6 -> 3,22,27,24)",
            "Blt(16,4,19,6 -> 27,22,30,24)",
            "PopState",
        ]
    );
    // Style 4 always blits the frame at the image position.
    b.set_style(style::RADIO_CHECK, Some(strip(8, 6, 6)), None);
    assert_eq!(frame(&b), "Blt(6,0,12,6 -> 0,9,6,15)");
}

#[test]
fn paint_label_colours_and_positions() {
    let e = env();
    let dc = soft(&e.gs);
    let b = add_btn(&e, 10, 10, 110, 40);
    let f = RecFont::new(8, 12);
    b.set_font(Some(f.clone()));
    for (i, c) in [0xA0, 0xA1, 0xB0, 0xB1, 0xC0, 0xC1].into_iter().enumerate() {
        b.set_font_color(i.trunc::<i32>(), c);
    }
    WinInterface::set_caption(&*b, "OK");
    let label = |b: &WinBtn| -> String {
        take_log(&dc);
        f.calls.borrow_mut().clear();
        b.on_paint();
        f.calls.borrow().last().cloned().unwrap_or_default()
    };
    // Label painting draws the text as one line, using the buffer, position, text, foreground and background colours, the label area, and a trailing zero flag.
    assert_eq!(label(&b), "line(42,9,OK,0xa0,0xa1,0,0,100,30)");
    b.set_btn_flag(btn_flag::HOVER, true);
    assert_eq!(label(&b), "line(42,9,OK,0xb0,0xb1,0,0,100,30)");
    // Pressed with SHIFT_LABEL_PRESSED (0x80): one pixel right and down.
    b.set_btn_flag(btn_flag::PRESSED, true);
    assert_eq!(label(&b), "line(43,10,OK,0xb0,0xb1,0,0,100,30)");
    b.set_btn_flag(btn_flag::SHIFT_LABEL_PRESSED, false);
    assert_eq!(label(&b), "line(42,9,OK,0xb0,0xb1,0,0,100,30)");
    b.set_btn_flag(btn_flag::PRESSED, false);
    b.set_btn_flag(btn_flag::HOVER, false);
    b.set_flag(ENABLED, false);
    assert_eq!(label(&b), "line(42,9,OK,0xc0,0xc1,0,0,100,30)");
    b.set_flag(ENABLED, true);
    // Multi-line: CalculateNumberOfLines(avail width), CharHeight × lines,
    // and for more than one line CalculateWidthOfLines(text, height).
    b.set_btn_flag(btn_flag::MULTILINE, true);
    // The caption style value is only written by `set_caption_style` (centre → 1).
    b.set_caption_style(btn::caption_style::CENTER);
    WinInterface::set_caption(&*b, "ABCDEFGHIJKLMNOP");
    assert_eq!(b.text_size(), (24, 24));
    assert!(f.calls.borrow().iter().any(|c| c == "width_of_lines(ABCDEFGHIJKLMNOP,24)"));
    assert_eq!(label(&b), "para(38,3,62,27,ABCDEFGHIJKLMNOP,1,0xa0,0xa1,0,0,100,30)");
}

// ---------------------------------------------------------------------------
// Script properties
// ---------------------------------------------------------------------------

struct Res {
    image: Rc<dyn BufferInterface>,
}

impl ScriptResources for Res {
    fn load_buffer(&self, key: &ResKey) -> Option<Rc<dyn BufferInterface>> {
        (key == &ResKey::new(script_props::RES_TYPE_IMAGE, 0x1234, 0x5678)).then(|| self.image.clone())
    }
    fn load_string(&self, key: &ResKey) -> Option<String> {
        match (key.type_id, key.group, key.instance) {
            (script_props::RES_TYPE_TEXT, 0x11, 0x22) => Some("From resource".into()),
            (script_props::RES_TYPE_TEXT, 0x6A23_1EAA, 0x0A6C_F0D3) => Some("Import".into()),
            _ => None,
        }
    }
    fn bundle_localized_string(&self, key: &str) -> Option<String> {
        (key == "ImportTooltipReplacement").then(|| "Bundle import tip".to_string())
    }
}

fn u(id: u32, v: u32) -> ScriptParam {
    (id, Some(VariantValue::Uint32(v)))
}

fn s(id: u32, v: &str) -> ScriptParam {
    (id, Some(VariantValue::String(v.into())))
}

fn param_bytes(w: &WinRef, id: u32) -> Option<Vec<u8>> {
    match w.get_param(id)?.borrow().clone() {
        VariantValue::ArrayUint8(b) => Some(b),
        _ => None,
    }
}

fn le(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

#[test]
fn interpret_properties_pre_and_post() {
    let e = env();
    let img: Rc<dyn BufferInterface> = strip(8, 12, 12);
    script_props::set_script_resources(Some(Rc::new(Res { image: img.clone() })));
    let b = add_btn(&e, 10, 10, 110, 40);
    let w = as_ref(&b);
    let params = vec![
        u(btn::prop::STATE, 1),
        u(btn::prop::FRAME, 0),
        u(btn::prop::TIP_FLAG_1, 1),
        u(btn::prop::MULTILINE, 1),
        u(btn::prop::STYLE, 2574),
        u(btn::prop::FONT, 0x99),
        s(btn::prop::COLOR_NORMAL, "(1,2,3)"),
        s(btn::prop::COLOR_DISABLED_BG, "(4,5,6)"),
        s(btn::prop::GUTTERS, "(1,2,3,4)"),
        s(btn::prop::IMAGE, "{1234,5678}"),
        u(btn::prop::CAPTION_ALIGN, 61446),
        s(btn::prop::TIP_TEXT, "Hello"),
        s(btn::prop::TIP_TEXT_KEY, "{6a231eaa,0a6cf0d3}"),
        s(btn::prop::TIP_OFFSETS, "(5,-6)"),
        s(btn::prop::SOUND_DOWN, "{aa,bb}"),
    ];
    btn::interpret_properties(&w, &params, true);
    assert!(b.is_on());
    assert!(b.get_btn_flag(btn_flag::NO_FRAME));
    assert!(!b.get_btn_flag(btn_flag::TIP_FLAG_1));
    assert!(b.get_btn_flag(btn_flag::TIP_FLAG_2));
    assert!(b.get_btn_flag(btn_flag::MULTILINE));
    // Font ID: SetFontStyle + SetWinFont param (-89932155).
    assert_eq!(b.get_font_style(), Some(0x99));
    assert!(matches!(
        w.get_param(script_props::PARAM_GZWIN_FONT).unwrap().borrow().clone(),
        VariantValue::Uint32(0x99)
    ));
    assert_eq!(b.get_font_color(0), Some(0x010203));
    assert_eq!(b.get_font_color(5), Some(0x040506));
    assert_eq!(b.get_gutters(), (1, 2, 3, 4));
    // Image: SetStyle(4, buffer, its area) → 8 frames.
    assert_eq!(b.get_style(), style::RADIO_CHECK);
    assert_eq!(b.get_image_area(), Rect::new(0, 0, 12, 12));
    assert_eq!(param_bytes(&w, btn::prop::PARAM_IMAGE_KEY), Some(le(&[0x856D_DBAC, 0x1234, 0x5678])));
    assert_eq!(param_bytes(&w, script_props::PARAM_GZWIN_IMAGE), Some(le(&[0x1234, 0x5678])));
    assert_eq!(b.get_caption_style(), btn::caption_style::LEFT);
    // The Import tooltip key is replaced by the bundle string.
    assert_eq!(b.get_tip_text(), "Bundle import tip");
    assert_eq!(param_bytes(&w, btn::prop::PARAM_TIP_TEXT_KEY), Some(le(&[0x2026_960B, 0x6A23_1EAA, 0x0A6C_F0D3])));
    assert_eq!(b.get_tip_placement_offsets(), (5, -6));
    // If no tip placement is set, the default placement type `0x100_0000` is used.
    assert_eq!(b.get_tip_placement_type(), 0x100_0000);
    // Sounds: slot 0 = the instance, slot 1 reset to 0.
    assert_eq!((b.get_sound_id(0), b.get_sound_id(1)), (0xbb, 0));
    assert_eq!(param_bytes(&w, btn::prop::PARAM_SOUND_DOWN_KEY), Some(le(&[0xaa, 0xbb])));
    // Post pass: only SHOW_CAPTION.
    b.set_btn_flag(btn_flag::CAPTION, true);
    btn::interpret_properties(&w, &[u(btn::prop::SHOW_CAPTION, 0), u(btn::prop::STATE, 0)], false);
    assert!(!b.get_btn_flag(btn_flag::CAPTION));
    assert!(b.is_on());
    // Two-value gutters, a text key and the default font mapping "main9".
    let wcm = services::wcm().unwrap();
    let f: Rc<dyn FontInterface> = RecFont::new(5, 9);
    // Font mapping ID lookup is case-sensitive.
    wcm.set_font_mapping(320, Some("MAIN9"));
    wcm.set_font_mapping(321, Some("main9"));
    wcm.set_system_font(321, Some(f.clone()));
    let b2 = add_btn(&e, 0, 0, 50, 20);
    let w2 = as_ref(&b2);
    btn::interpret_properties(&w2, &[s(btn::prop::GUTTERS, "(7,8)"), s(btn::prop::TIP_TEXT_KEY, "{11,22}")], true);
    assert_eq!(b2.get_gutters(), (7, 8, 7, 8));
    assert_eq!(b2.get_tip_text(), "From resource");
    assert!(b2.font().is_some_and(|x| Rc::ptr_eq(&x, &f)));
    // No image property: SetStyle(style word, null, null) → style 0 refused.
    assert_eq!(b2.get_style(), style::PUSH);
    script_props::set_script_resources(None);
}

/// From the review: the original posts to the raw target pointer, which
/// nothing clears when the target dies; the post is dropped as invalid, not
/// broadcast (only a null target broadcasts).
#[test]
fn notification_to_a_dead_target_is_dropped_not_broadcast() {
    let e = env();
    let b = add_btn(&e, 10, 10, 60, 30);
    let target = Rec::new();
    let tw: WinRef = target.clone();
    let main = e.wm.get_main_window().unwrap();
    assert!(main.child_add(&tw));
    b.set_notification_target(Some(&tw));
    let bystander = e.parent.clone();
    // The target goes away; the button keeps the stale pointer.
    assert!(main.child_remove(&tw));
    drop(tw);
    drop(target);
    bystander.clear();
    b.button_activated();
    e.wm.on_tick(0);
    assert!(bystander.cmds().is_empty(), "no broadcast: {:?}", bystander.cmds());
    // A null target does broadcast.
    b.set_notification_target(None);
    b.button_activated();
    e.wm.on_tick(0);
    assert_eq!(bystander.cmds().len(), 1);
}
