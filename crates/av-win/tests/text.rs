//! Tests for the text window: constructor defaults, colour slots, text rect per alignment, resizing the window to fit its text, paint call sequences, message forwarding and UI script properties.

mod common;

use std::rc::Rc;

use av_win::com;
use av_win::controls::text::{self, WinText, WinTextData, WinTextInterface, align, color_idx, prop, text_flag};
use av_win::ctrl_mgr::WinCtrlMgrInterface;
use av_win::draw::{FontInterface, Rect};
use av_win::flags::*;
use av_win::ids;
use av_win::message::{Message, msg};
use av_win::mgr::WindowManager;
use av_win::script_props::ScriptParam;
use av_win::services;
use av_win::testing::{self, MonoFont};
use av_win::win::{WinInterface, WinRef, Window, finish_new};
use common::*;
use framework::VariantValue;

fn setup() -> (Rc<WindowManager>, WinRef) {
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    (wm, main)
}

fn wcm() -> Rc<dyn WinCtrlMgrInterface> {
    services::wcm().unwrap()
}

/// A text window at (l, t, r, b) under `parent`, with `font` as the
/// default system font.
fn add_text(parent: &WinRef, font: Option<Rc<dyn FontInterface>>, l: i32, t: i32, r: i32, b: i32) -> Rc<WinText> {
    wcm().set_system_font(text::FONT_DEFAULT, font);
    let t_ = text::new_text();
    t_.set_area(l, t, r, b);
    assert!(parent.child_add(&as_ref(&t_)));
    t_
}

#[test]
fn ctor_defaults_match_the_original_constructor() {
    let _ = setup();
    let t = text::new_text();
    // The constructor clears the accept-focus flag (0x8000) from the default flags, so the text window does not accept focus.
    assert_eq!(t.win.flags(), DEFAULT_FLAGS & !ACCEPT_FOCUS);
    assert_eq!(t.win.flags(), 2307);
    let d = &t.text;
    assert!(d.font().is_none());
    assert_eq!(d.font_style_raw(), 0);
    // movw $0x202, 0x164
    assert_eq!(d.get_gutters(), (2, 2));
    assert_eq!(d.get_text_offsets(), (0, 0));
    // The default values {8, 8, 6, 0} initialise the text rect.
    assert_eq!(d.text_rect(), Rect::new(0, 0, 8, 8));
    assert_eq!(d.win_text_flags(), 6);
    assert_eq!(d.get_outline_use(), (false, 0));
    assert_eq!(d.get_alignment(), 0);
    // memset_pattern16 of 0xDEADBEEF
    assert_eq!(d.text_colors(), [0xDEAD_BEEF, 0xDEAD_BEEF]);
    assert_eq!(d.paragraph_align(), 0);
    assert_eq!(t.get_font_style(), None);
    assert!(t.is_background_opaque());
    assert!(t.get_win_text_flag(text_flag::WRAP));
}

#[test]
fn query_interface_and_registration() {
    let _ = setup();
    let t = text::new_text();
    // Querying the text interface ID (WINTEXT) succeeds, followed by the base window's three interface IDs.
    assert_eq!(text::IID_IGZWINTEXT, 556588063);
    for iid in [556588063u32, ids::IID_IGZWIN, ids::IID_IGZUNKNOWN, ids::IID_GZWIN_BASE] {
        assert!(t.query_interface(iid), "{iid}");
    }
    assert!(!t.query_interface(ids::IID_IGZWINBTN));
    assert!(text::as_text(t.as_win()).is_some());
    assert!(text::query_text(t.as_win()).is_some());
    // AddCls(1426, CreateWinText)
    assert_eq!(text::CLSID_GZWIN_TEXT, 1426);
    let w = com::create_window(1426).expect("registered");
    assert!(text::as_text(&*w).is_some());
    assert!(com::get_class_object(1426, 556588063).is_some());
}

#[test]
fn init_takes_the_default_system_font_and_its_colours() {
    let (_wm, main) = setup();
    let font = MonoFont::new(7, 12);
    font.set_font_color(0x00_11_22_33, 0x00_44_55_66);
    let f: Rc<dyn FontInterface> = font.clone();
    let t = add_text(&main, Some(f.clone()), 0, 0, 100, 40);
    assert!(Rc::ptr_eq(&t.text.font().unwrap(), &f));
    // SetFont: unset colours take the font's (through ConvertNativeToPackedRGB,
    // which adds 0xFF000000), and both now match the font.
    assert_eq!(t.text.text_colors(), [0xFF11_2233, 0xFF44_5566]);
    assert!(t.get_win_text_flag(text_flag::FONT_COLORS));
    // Shutdown drops the font.
    t.shutdown();
    assert!(t.text.font().is_none());
}

#[test]
fn init_uses_the_font_style_then_falls_back() {
    let (_wm, main) = setup();
    let a: Rc<dyn FontInterface> = MonoFont::new(5, 9);
    let b: Rc<dyn FontInterface> = MonoFont::new(6, 10);
    wcm().set_system_font(777, Some(b.clone()));
    let t = text::new_text();
    t.set_font_style(777);
    wcm().set_system_font(text::FONT_DEFAULT, Some(a.clone()));
    assert!(main.child_add(&as_ref(&t)));
    assert!(Rc::ptr_eq(&t.text.font().unwrap(), &b));
    assert_eq!(t.get_font_style(), Some(777));
    // Style without a system font: Init falls back to 1754676300.
    let t2 = text::new_text();
    t2.set_font_style(778);
    assert!(main.child_add(&as_ref(&t2)));
    assert!(Rc::ptr_eq(&t2.text.font().unwrap(), &a));
    // Once initialised, SetFontStyle swaps fonts only when the style exists.
    t2.set_font_style(777);
    assert!(Rc::ptr_eq(&t2.text.font().unwrap(), &b));
    t2.set_font_style(779);
    assert!(Rc::ptr_eq(&t2.text.font().unwrap(), &b));
}

#[test]
fn text_colour_index_semantics() {
    let (_wm, main) = setup();
    let t = add_text(&main, None, 0, 0, 100, 40);
    assert!(t.text.font().is_none());
    // Unset colours and indices above 1 fail.
    assert_eq!(t.get_text_color_idx(0), None);
    assert_eq!(t.get_text_color_idx_native(1), None);
    assert_eq!(t.get_text_color_idx(2), None);
    assert!(!t.set_text_color_idx(2, 0xFF00_0000));
    assert!(!t.clear_text_color_idx(5));
    // Without a font there is nothing to clear to (the original would crash).
    assert!(!t.clear_text_color_idx(0));
    // Color slots store as is; native ones go through the packing.
    assert!(t.set_text_color_idx(color_idx::BACKGROUND, 0x8000_FF00));
    assert_eq!(t.get_text_color_idx(1), Some(0x8000_FF00));
    assert_eq!(t.get_text_color_idx_native(1), Some(0x00_FF00));
    assert!(t.set_text_color_native(0x12_3456));
    assert_eq!(t.get_text_color_idx(0), Some(0xFF12_3456));
    assert_eq!(t.get_text_color_native(), Some(0x12_3456));
    // No font: FONT_COLORS stays clear.
    assert!(!t.get_win_text_flag(text_flag::FONT_COLORS));

    // With a font the colours set before are kept (only unset ones are taken).
    let font = MonoFont::new(7, 12);
    font.set_font_color(0x12_3456, 0x00_FF00);
    t.set_font(Some(font.clone() as Rc<dyn FontInterface>));
    assert_eq!(t.text.text_colors(), [0xFF12_3456, 0x8000_FF00]);
    // 0x8000FF00 != ConvertNativeToPackedRGB(0x00FF00) = 0xFF00FF00
    assert!(!t.get_win_text_flag(text_flag::FONT_COLORS));
    // ClearTextColor(1) takes the font's background: now both match.
    assert!(t.clear_text_color_idx(1));
    assert_eq!(t.get_text_color_idx(1), Some(0xFF00_FF00));
    assert!(t.get_win_text_flag(text_flag::FONT_COLORS));
    t.set_text_color_idx(0, 0xFF00_0001);
    assert!(!t.get_win_text_flag(text_flag::FONT_COLORS));
    assert!(t.clear_text_color());
    assert_eq!(t.get_text_color_idx(0), Some(0xFF12_3456));
    assert!(t.get_win_text_flag(text_flag::FONT_COLORS));
}

#[test]
fn opaque_flag_drives_the_private_buffer_flags() {
    let (_wm, main) = setup();
    let t = add_text(&main, None, 0, 0, 10, 10);
    assert!(!t.get_flag(PRIVATE_BUFFER_TRANSPARENT));
    assert!(t.set_background_opaque(false));
    assert!(t.get_flag(PRIVATE_BUFFER_TRANSPARENT));
    assert!(t.get_flag(PRIVATE_BUFFER_ERASE));
    assert!(!t.is_background_opaque());
    t.set_background_opaque(true);
    assert!(!t.get_flag(PRIVATE_BUFFER_TRANSPARENT));
    assert!(!t.get_flag(PRIVATE_BUFFER_ERASE));
    // Other bits only change the word.
    assert!(t.set_win_text_flag(0x100, true));
    assert_eq!(t.text.win_text_flags() & 0x100, 0x100);
    t.set_outline_use(true, 0xABCDEF);
    assert_eq!(t.get_outline_use(), (true, 0xABCDEF));
    t.set_outline_use(false, 7);
    assert_eq!(t.get_outline_use(), (false, 7));
}

#[test]
fn text_rect_per_alignment() {
    let (_wm, main) = setup();
    let t = add_text(&main, Some(MonoFont::new(7, 12)), 0, 0, 100, 40);
    t.set_win_text_flag(text_flag::WRAP, false);
    // Without a caption calc_text_pos does nothing.
    assert_eq!(t.text.text_rect(), Rect::new(0, 0, 8, 8));
    t.set_caption("Hi");
    // lefttop: the whole area inside the gutters.
    assert_eq!(t.text.text_rect(), Rect::new(2, 2, 98, 38));
    // leftcenter: TextArea is (0, 0, 14, 12), top = (40 - 12) / 2.
    assert!(t.set_alignment(align::LEFT_CENTER));
    assert_eq!(t.text.text_rect(), Rect::new(2, 14, 98, 26));
    // leftbottom: 40 - 12 - 2.
    assert!(t.set_alignment(align::LEFT_BOTTOM));
    assert_eq!(t.text.text_rect(), Rect::new(2, 26, 98, 38));
    // Odd heights truncate: (41 - 12) / 2 = 14.
    t.set_size(100, 41);
    t.set_alignment(align::CENTER);
    assert_eq!(t.text.text_rect(), Rect::new(2, 14, 98, 26));
    // d_100a1bd30: the paragraph alignment per index.
    for (a, p) in [(0, 0), (1, 0), (2, 0), (3, 1), (4, 1), (5, 1), (6, 2), (7, 2), (8, 2)] {
        assert!(t.set_alignment(a));
        assert_eq!(t.text.paragraph_align(), p, "alignment {a}");
        assert_eq!(t.get_alignment(), a);
    }
    assert!(t.set_alignment(8));
    assert!(!t.set_alignment(9));
    assert_eq!(t.get_alignment(), 8);
    // Gutters move the rect.
    t.set_alignment(align::RIGHT_TOP);
    t.set_gutters(5, -3);
    assert_eq!(t.text.text_rect(), Rect::new(5, -3, 95, 44));
}

#[test]
fn set_area_recalculates_only_on_size_change() {
    let (_wm, main) = setup();
    let t = add_text(&main, Some(MonoFont::new(7, 12)), 0, 0, 100, 40);
    t.set_alignment(align::LEFT_CENTER);
    t.set_caption("x");
    // Wrap: 96 px wide, one line of 12 → top (40 - 12) / 2.
    assert_eq!(t.text.text_rect(), Rect::new(2, 14, 98, 26));
    // Setting the caption on the base window alone does not recompute the text layout.
    av_win::win::base::set_caption(t.as_win(), &"x".repeat(30));
    assert_eq!(t.text.text_rect(), Rect::new(2, 14, 98, 26));
    // A move keeps the size: no recalculation.
    t.win_move_to(30, 30);
    assert_eq!(t.text.text_rect(), Rect::new(2, 14, 98, 26));
    // A new size recalculates: 3 lines of 12 → top (41 - 36) / 2 = 2.
    t.set_size(100, 41);
    assert_eq!(t.text.text_rect(), Rect::new(2, 2, 98, 38));
}

#[test]
fn fit_window_to_text_sizes_with_mono_font() {
    let (_wm, main) = setup();
    let t = add_text(&main, Some(MonoFont::new(7, 12)), 0, 0, 100, 40);
    t.set_caption("Hello World");
    // Wrap (default), a = false: width = W - 2 gutters = 96 (13 chars per
    // line, 1 line).
    assert!(t.fit_window_to_text(false, false));
    assert_eq!((t.get_w(), t.get_h()), (100, 16));
    // Narrower: 36 px = 5 chars per line, 3 lines.
    t.set_size(40, 10);
    t.fit_window_to_text(false, false);
    assert_eq!((t.get_w(), t.get_h()), (40, 40));
    // Wrap, a, !b: the cap is 60 line heights (720 px): one line, width =
    // GetStringWidth.
    t.fit_window_to_text(true, false);
    assert_eq!((t.get_w(), t.get_h()), (77 + 4, 12 + 4));
    // More than one line at the cap: width = the cap.
    t.set_caption(&"x".repeat(150));
    t.fit_window_to_text(true, false);
    assert_eq!((t.get_w(), t.get_h()), (720 + 4, 24 + 4));
    // Wrap, a, b: the widest line; lines after the first include their '\n'.
    t.set_caption("ab\ncdef\ng");
    t.fit_window_to_text(true, true);
    // widths 14, 35 ("\ncdef"), 14; 9 bytes at 35 px = 2 lines
    assert_eq!((t.get_w(), t.get_h()), (35 + 4, 24 + 4));
    // ... and without '\n' the whole caption.
    t.set_caption("abc");
    t.fit_window_to_text(true, true);
    assert_eq!((t.get_w(), t.get_h()), (21 + 4, 12 + 4));
    // No wrap: TextArea.
    t.set_win_text_flag(text_flag::WRAP, false);
    t.set_gutters(3, 1);
    t.set_caption("Hello");
    t.fit_window_to_text(false, false);
    assert_eq!((t.get_w(), t.get_h()), (35 + 6, 12 + 2));
    // No font: (0, 0, 1, 1).
    t.set_font(None);
    t.fit_window_to_text(true, true);
    assert_eq!((t.get_w(), t.get_h()), (1 + 6, 1 + 2));
}

#[test]
fn paint_sequence_opaque_text_and_outline() {
    let (_wm, main) = setup();
    let font = RecFont::new(7, 12);
    let t = add_text(&main, Some(font.clone() as Rc<dyn FontInterface>), 10, 20, 110, 60);
    t.set_fill_color_rgb(0x12_3456);
    t.set_caption("Hi");
    let _ = take_dc_log(t.as_win());
    font.take();
    // Opaque: SetColor(GetFillColorRGB()), Fill(area to draw to) (0-based:
    // a draw system is installed); the colours match the font, so 0x8000000.
    assert!(t.on_paint());
    assert_eq!(take_dc_log(t.as_win()), vec!["SetColor(0x123456)", "Fill(0,0,100,40)"]);
    assert_eq!(font.draws(), vec!["DrawTextParagraph(2,2,98,38,\"Hi\",0,0x8000000,0x8000000,false)"]);
    font.take();
    // Own colours: ConvertPackedRGBToNative of each.
    t.set_text_color_idx(color_idx::FOREGROUND, 0xFFFF_0000);
    t.set_alignment(align::CENTER);
    t.on_paint();
    // Centre: wrap is on, so the minimal area is 96 x 12: top 14.
    assert_eq!(font.draws(), vec!["DrawTextParagraph(2,14,98,26,\"Hi\",1,0xff0000,0x0,false)"]);
    font.take();
    // Transparent background, outline on: DrawRectangleOutline(dc, area,
    // colour, 1).
    t.set_background_opaque(false);
    t.set_outline_use(true, 0xABCDEF);
    let _ = take_dc_log(t.as_win());
    t.on_paint();
    assert_eq!(
        take_dc_log(t.as_win()),
        vec![
            "PushState",
            "SetLineThickness(1)",
            "SetColor(0xabcdef)",
            "Fill(0,0,100,1)",
            "Fill(0,1,1,40)",
            "Fill(100,1,101,40)",
            "Fill(0,40,101,41)",
            "PopState",
        ]
    );
    // No caption: nothing drawn with the font.
    font.take();
    t.set_caption("");
    t.on_paint();
    assert!(font.draws().is_empty());
}

#[test]
fn rectangle_outline_helper_thickness() {
    let (_wm, main) = setup();
    let t = add_text(&main, None, 0, 0, 10, 10);
    let dc = soft_dc(t.as_win());
    let _ = take_dc_log(t.as_win());
    text::draw_rectangle_outline(dc.as_ref(), &Rect::new(5, 6, 20, 30), 0x1, 3);
    assert_eq!(
        take_dc_log(t.as_win()),
        vec![
            "PushState",
            "SetLineThickness(3)",
            "SetColor(0x1)",
            "Fill(5,6,22,9)",
            "Fill(5,9,8,28)",
            "Fill(22,9,21,28)",
            "Fill(5,28,21,31)",
            "PopState",
        ]
    );
}

#[test]
fn plot_paints_through_the_window_draw_context() {
    let (wm, main) = setup();
    let font = RecFont::new(7, 12);
    let t = add_text(&main, Some(font.clone() as Rc<dyn FontInterface>), 10, 20, 110, 60);
    t.set_caption("Plot");
    font.take();
    wm.plot();
    // PlotComposite offsets the context to the draw area; Paint draws in
    // area-to-draw-to coordinates.
    assert_eq!(font.draws(), vec!["DrawTextParagraph(2,2,98,38,\"Plot\",0,0x8000000,0x8000000,false)"]);
}

#[test]
fn messages_go_to_the_parent_only_with_notify() {
    let (wm, main) = setup();
    let log = log();
    let parent = Rec::new("p", &log);
    parent.set_area(100, 100, 300, 300);
    assert!(main.child_add(&as_ref(&parent)));
    let t = add_text(&as_ref(&parent), None, 10, 20, 110, 60);
    // Without NOTIFY_PARENT the text swallows the click (returns false).
    let mut m = mouse(msg::MOUSE_DOWN_L, 115, 125);
    wm.process_mouse_message(&mut m);
    assert!(log.borrow().is_empty());
    // With it, the parent gets parent coordinates (window + (10, 20)).
    t.set_win_text_flag(text_flag::NOTIFY_PARENT, true);
    let mut m = mouse(msg::MOUSE_DOWN_L, 115, 125);
    assert!(wm.process_mouse_message(&mut m));
    assert_eq!(log.borrow().as_slice(), ["p:downL(15,25,0x0)"]);
    // Non-mouse messages go through unchanged.
    log.borrow_mut().clear();
    let mut c = Message::new(msg::COMMAND, 0x1234, 99, 7);
    assert!(t.do_message(&mut c));
    assert_eq!(c, Message::new(msg::COMMAND, 0x1234, 99, 7));
    assert_eq!(log.borrow().as_slice(), ["p:cmd(4660,99)"]);
    // The 32-bit sum replaces the whole 64-bit field.
    log.borrow_mut().clear();
    let mut mv = Message::new(msg::MOUSE_MOVE, 0xFFFF_FFFF_FFFF_FFFE, 3, 0);
    t.do_message(&mut mv);
    assert_eq!((mv.p1, mv.p2), (8, 23));
    // Without a parent nothing happens.
    let lone = text::new_text();
    lone.set_win_text_flag(text_flag::NOTIFY_PARENT, true);
    assert!(!lone.do_message(&mut Message::new(msg::COMMAND, 1, 2, 3)));
}

#[test]
fn keys_go_to_the_notification_target() {
    let (_wm, main) = setup();
    let log = log();
    let parent = Rec::new("p", &log);
    parent.set_area(0, 0, 200, 200);
    assert!(main.child_add(&as_ref(&parent)));
    let t = add_text(&as_ref(&parent), None, 0, 0, 50, 20);
    // Key messages are forwarded to the notification target as message 5 with the key and flags, even without NOTIFY_PARENT.
    let mut k = Message::key(msg::KEY_DOWN, 65, 0x3, 1);
    assert!(t.do_message(&mut k));
    let mut k = Message::key(msg::KEY_UP, 65, 0x1, 1);
    assert!(t.do_message(&mut k));
    assert_eq!(log.borrow().as_slice(), ["p:keydown(65,0x3)", "p:keyup(65,0x1)"]);
    parent.key_result.set(false);
    assert!(!t.on_key_down(66, 0));
    // No notification target: false.
    let lone = text::new_text();
    assert!(!lone.on_key_down(65, 0));
}

fn p(id: u32, v: VariantValue) -> ScriptParam {
    (id, Some(v))
}

#[test]
fn interpret_properties_pre_and_post() {
    let (_wm, main) = setup();
    let base_font: Rc<dyn FontInterface> = MonoFont::new(7, 12);
    let t = add_text(&main, Some(base_font), 0, 0, 100, 40);
    let named: Rc<dyn FontInterface> = MonoFont::new(5, 10);
    wcm().set_system_font(1234, Some(named.clone()));
    t.set_caption("Hello");
    let w: WinRef = t.clone();
    let params = vec![
        p(prop::NOTIFY, VariantValue::Uint32(1)),
        p(prop::WRAPPED, VariantValue::Uint32(0)),
        p(prop::OPAQUE, VariantValue::Uint32(0)),
        p(prop::FONT, VariantValue::Uint32(1234)),
        p(prop::FORE_COLOR, VariantValue::String("(255,0,0)".into())),
        p(prop::BKG_COLOR, VariantValue::String("(0,0,255)".into())),
        p(prop::GUTTERS, VariantValue::String("(3,4)".into())),
        p(prop::TEXT_OFFSETS, VariantValue::String("(5,6)".into())),
        (prop::AUTOFIT, None),
        p(prop::ALIGN, VariantValue::Uint32(prop::CENTER)),
    ];
    text::interpret_properties(&w, &params, true);
    assert!(t.get_win_text_flag(text_flag::NOTIFY_PARENT));
    assert!(!t.get_win_text_flag(text_flag::WRAP));
    assert!(!t.is_background_opaque());
    assert!(t.get_flag(PRIVATE_BUFFER_TRANSPARENT));
    assert!(Rc::ptr_eq(&t.text.font().unwrap(), &named));
    assert_eq!(t.get_font_style(), Some(1234));
    assert!(matches!(*t.get_param(text::PARAM_SCRIPT_FONT).unwrap().borrow(), VariantValue::Uint32(1234)));
    assert_eq!(t.text.text_colors(), [0xFFFF_0000, 0xFF00_00FF]);
    assert_eq!(t.get_gutters(), (3, 4));
    assert_eq!(t.get_text_offsets(), (5, 6));
    // autofit: SetParam(-623931492, true) and FitWindowToText(false, false):
    // no wrap → TextArea (5 chars of the 5 px font) + 2 gutters.
    assert!(matches!(*t.get_param(text::PARAM_SCRIPT_AUTOFIT).unwrap().borrow(), VariantValue::Bool(true)));
    assert_eq!((t.get_w(), t.get_h()), (25 + 6, 10 + 8));
    // align is read in the post pass only.
    assert_eq!(t.get_alignment(), 0);
    text::interpret_properties(&w, &params[9..], false);
    assert_eq!(t.get_alignment(), align::CENTER);
    // Other values go through as is: 61446 (`left`) is out of range.
    text::interpret_properties(&w, &[p(prop::ALIGN, VariantValue::Uint32(61446))], false);
    assert_eq!(t.get_alignment(), align::CENTER);
    text::interpret_properties(&w, &[p(prop::ALIGN, VariantValue::Uint32(7))], false);
    assert_eq!(t.get_alignment(), 7);
    assert!(matches!(*t.get_param(text::PARAM_SCRIPT_AUTOFIT).unwrap().borrow(), VariantValue::Bool(false)));
    // A pre pass without gutters resets them; a font name only lands in the param.
    text::interpret_properties(&w, &[p(prop::FONT, VariantValue::String("Arial".into()))], true);
    assert_eq!(t.get_gutters(), (0, 0));
    assert!(
        matches!(&*t.get_param(text::PARAM_SCRIPT_FONT).unwrap().borrow(), VariantValue::String(s) if s == "Arial")
    );
    assert!(Rc::ptr_eq(&t.text.font().unwrap(), &named));
    // A window that is not a text is left alone.
    let other: WinRef = Rec::new("x", &log());
    text::interpret_properties(&other, &params, true);
    assert!(other.get_param(text::PARAM_SCRIPT_AUTOFIT).is_none());
}

/// A class derived from WinText (like WinText): it embeds the data,
/// forwards the overridden Window slots and overrides `SetFont`.
struct DerivedText {
    win: Window,
    text: WinTextData,
    set_fonts: std::cell::Cell<u32>,
}

impl WinInterface for DerivedText {
    av_win::win_interface_ids! { DerivedText { dyn av_win::controls::text::WinTextInterface } }
    fn as_text_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn av_win::controls::text::WinTextInterface>> {
        Some(self)
    }
    av_win::impl_win_plumbing!(win);
    fn init(&self) -> bool {
        self.text.init(self)
    }
    fn set_caption(&self, caption: &str) {
        self.text.set_caption(self, caption);
    }
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        self.text.set_area(self, l, t, r, b);
    }
}

impl WinTextInterface for DerivedText {
    av_win::impl_text_plumbing!(text);
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool {
        self.set_fonts.set(self.set_fonts.get() + 1);
        self.text.set_font(self, font)
    }
}

#[test]
fn derived_classes_reach_their_overrides_through_query_text() {
    let (_wm, main) = setup();
    let win = Window::new();
    let data = WinTextData::new(&win);
    let d = finish_new(DerivedText { win, text: data, set_fonts: std::cell::Cell::new(0) });
    d.set_area(0, 0, 50, 20);
    let f: Rc<dyn FontInterface> = MonoFont::new(7, 12);
    wcm().set_system_font(text::FONT_DEFAULT, Some(f.clone()));
    let w: WinRef = d.clone();
    assert!(main.child_add(&w));
    // Init calls SetFont virtually, so the text window's override runs.
    assert_eq!(d.set_fonts.get(), 1);
    assert!(text::query_text(w.as_win()).is_some());
    assert!(text::as_text(w.as_win()).is_none());
    wcm().set_system_font(55, Some(MonoFont::new(3, 3) as Rc<dyn FontInterface>));
    text::interpret_properties(&w, &[p(prop::FONT, VariantValue::Uint32(55))], true);
    assert_eq!(d.set_fonts.get(), 2);
}

/// The font's paragraph drawing overwrites "2003 Electronic Arts" in the buffer it is given. Paint passes it the caption's own storage, so after a paint the caption reads 2014.
#[test]
fn paint_rewrites_the_ea_notice_in_the_caption() {
    let mut s = String::from("(c) 2003 Electronic Arts. 2003 Electronic Arts");
    assert!(av_win::draw::draw_text_paragraph_patch(&mut s));
    assert_eq!(s, "(c) 2014 Electronic Arts. 2003 Electronic Arts", "first hit only");
    let mut none = String::from("Maxis");
    assert!(!av_win::draw::draw_text_paragraph_patch(&mut none));
}
