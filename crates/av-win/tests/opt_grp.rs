//! Tests for the option-group control and how its properties are interpreted.

mod common;
mod value_common;

use std::rc::Rc;

use av_win::com;
use av_win::controls::btn::{self, WinBtnInterface};
use av_win::controls::opt_grp::{
    self, WinOptGrp, WinOptGrpInterface, as_opt_grp, fill_type, font_color, opt_flag, props,
};
use av_win::controls::text;
use av_win::controls::value_support as vs;
use av_win::ctrl_mgr::{CtrlCreator, WinCtrlMgr, WinCtrlMgrInterface};
use av_win::draw::{BufferInterface, FontInterface};
use av_win::flags::ENABLED;
use av_win::ids;
use av_win::message::{Message, msg};
use av_win::script_props::{self, ScriptParam};
use av_win::services;
use av_win::testing::MemBuffer;
use av_win::win::{WinInterface, WinRef};
use framework::math::Rect;
use framework::variant::VariantValue;

use common::RecFont;
use value_common::*;

const CHANGED: u32 = opt_grp::NOTIFY_VALUE_CHANGED;

/// Stands in for the two default-control creations the group requests, which this crate does not implement. -1466548661 is a button in radio-check style 4, fixed at 60 x 16 rather than fitted to its content. 1217805875 is a label with empty text.
struct Creator;

impl CtrlCreator for Creator {
    fn create_ctrl(&self, ctrl_type: u32, iid: u32) -> Option<WinRef> {
        let wcm = services::wcm()?;
        if ctrl_type == opt_grp::CTRL_TYPE_BUTTON && iid == ids::IID_IGZWINBTN {
            let b = btn::WinBtn::new();
            WinBtnInterface::set_style(&*b, btn::style::RADIO_CHECK, None, Some(&Rect::new(0, 0, 128, 16)));
            WinBtnInterface::set_btn_flag(&*b, btn::btn_flag::FIT_TO_CONTENT, false);
            b.set_size(60, 16);
            let w: WinRef = b;
            return Some(w);
        }
        if ctrl_type == opt_grp::CTRL_TYPE_LABEL && iid == ids::IID_IGZWINTEXT {
            return wcm.create_label(0, "");
        }
        None
    }
}

/// The environment with a concrete control manager (for `CreateOptGrp`), an
/// 8 x 12 font of colour 0x102030 as system font 1754676300, and the
/// creator.
fn og_env() -> (Env, Rc<WinCtrlMgr>, Rc<RecFont>) {
    let e = env();
    let cm = av_win::ctrl_mgr::install();
    let font = RecFont::new(8, 12);
    font.set_font_color(0x10_2030, 0);
    cm.set_system_font(opt_grp::SYS_FONT_DEFAULT, Some(font.clone()));
    cm.register_ctrl_creator(Rc::new(Creator));
    (e, cm, font)
}

/// A group (ID 31, caption "Opts") added to the parent and moved to (20, 30).
fn group(e: &Env) -> Rc<WinOptGrp> {
    let og = WinOptGrp::new();
    og.set_id(31);
    og.set_caption("Opts");
    let w: WinRef = og.clone();
    let p: WinRef = e.parent.clone();
    assert!(p.child_add(&w));
    w.win_move_to(20, 30);
    og
}

fn button(og: &WinOptGrp, id: u32) -> WinRef {
    og.get_opt_btn(id).expect("button")
}

fn is_on(w: &WinRef) -> bool {
    WinBtnInterface::is_on(btn::as_btn(&**w).expect("button"))
}

/// Clicks the middle of a button through the window manager, then ticks
/// twice (the button's notifications, then the group's).
fn click(e: &Env, w: &WinRef) {
    let a = w.get_area_absolute();
    let (x, y) = ((a.left + a.right) / 2, (a.top + a.bottom) / 2);
    e.mouse(msg::MOUSE_DOWN_L, x, y, 0);
    e.mouse(msg::MOUSE_UP_L, x, y, 0);
    e.tick();
    e.tick();
}

fn changes(e: &Env) -> Vec<(u64, u64)> {
    e.parent.of_type(msg::COMMAND).into_iter().filter(|m| m.0 == u64::from(CHANGED)).map(|m| (m.1, m.2)).collect()
}

#[test]
fn constants_match_the_decompile() {
    // Registers the option-group object factory under class id `-1590465343` with the COM director.
    assert_eq!(opt_grp::CLSID_GZWIN_OPT_GRP, 0xA133_6CC1);
    // The interface lookup: `a2 != -1590465344`.
    assert_eq!(opt_grp::IID_IGZWINOPTGRP, 0xA133_6CC0);
    // GetChildAs(0x2e3a3e5, 0x212cdc1f) (on_layout), ChildExists(48473061).
    assert_eq!(opt_grp::CAPTION_ID, 0x02E3_A3E5);
    // OptBtnAdd: CreateCtrl(0xa8963e4b, 0x8810); create_main_caption: CreateCtrl(1217805875, 556588063).
    assert_eq!(opt_grp::CTRL_TYPE_BUTTON, 0xA896_3E4B);
    assert_eq!(opt_grp::CTRL_TYPE_LABEL, 1217805875);
    // SetValue: `movl $0x88710f1c, %ecx`; OnCommand: `cmpl $0x287259f6, %esi`.
    assert_eq!(CHANGED, (-2005856484i32).cast_unsigned());
    assert_eq!(opt_grp::NOTIFY_BUTTON_ACTIVATED, 0x2872_59F6);
    // check_btn_font: SystemFont(-929678244), else SystemFont(1754676300).
    assert_eq!(opt_grp::SYS_FONT_OPT_GRP, -929678244);
    assert_eq!(opt_grp::SYS_FONT_DEFAULT, 1754676300);
    // CreateOptGrp: DefaultColor(0xa8963fad) / (0x8963faf).
    assert_eq!(opt_grp::COLOR_OUTLINE_DARK.cast_unsigned(), 0xA896_3FAD);
    assert_eq!(opt_grp::COLOR_OUTLINE_LIGHT, 0x0896_3FAF);
    // The ctor's flag word.
    assert_eq!(opt_flag::DEFAULT, opt_flag::CAPTION | opt_flag::BUTTON_CAPTIONS | opt_flag::OUTLINE);
}

#[test]
fn ctor_defaults_and_interfaces() {
    let _e = env();
    let og = WinOptGrp::new();
    // ctor: f158 = 11, f15c = f160 = 0, f164 = 128, f168 = 0x404, the
    // outline words 0, value 0, the five colours -1.
    assert_eq!(og.opt_grp_flags(), 11);
    assert_eq!(og.btn_clsid(), 0);
    assert_eq!(og.get_auto_fill_type(), (fill_type::AUTO, 128));
    assert_eq!(og.get_gutters(), (4, 4));
    assert_eq!(og.outline_colors_raw(), [0; 4]);
    assert_eq!(og.get_value(), 0);
    assert_eq!(og.font_colors_raw(), [u32::MAX; 5]);
    for i in 0..5 {
        assert_eq!(og.get_font_color(i), None);
    }
    assert!(og.get_opt_grp_flag(opt_flag::CAPTION));
    assert!(!og.get_opt_grp_flag(opt_flag::FILL));
    assert_eq!(og.layout_w(5), 0);
    assert_eq!(og.layout_h(5), 0);
    assert!(og.set_btn_clsid(7));
    assert_eq!(og.btn_clsid(), 7);
    // The interface lookup.
    assert!(og.query_interface(opt_grp::IID_IGZWINOPTGRP));
    assert!(og.query_interface(ids::IID_IGZWIN));
    assert!(!og.query_interface(ids::IID_IGZWINBTN));
    let w: WinRef = og.clone();
    assert!(as_opt_grp(&*w).is_some());
    let made = com::create_window(opt_grp::CLSID_GZWIN_OPT_GRP).expect("factory");
    assert!(as_opt_grp(&*made).is_some());
    assert!(script_props::interpreters().contains(&opt_grp::IID_IGZWINOPTGRP));
    // SetAutoFillType keeps the height at least 1.
    og.set_auto_fill_type(fill_type::MANUAL, -3);
    assert_eq!(og.get_auto_fill_type(), (fill_type::MANUAL, 1));
}

#[test]
fn init_needs_the_fonts_and_makes_the_caption() {
    let e = env();
    // No system font: check_btn_font fails, Init fails, ChildAdd undoes the add.
    let og = WinOptGrp::new();
    let w: WinRef = og.clone();
    let p: WinRef = e.parent.clone();
    assert!(!p.child_add(&w));
    assert!(og.get_parent_win().is_none());
    drop(e);
    let (e, _cm, font) = og_env();
    let og = group(&e);
    // Both fonts are the system font; its colour fills the unset colours.
    let (lf, bf) = og.fonts();
    let f: Rc<dyn FontInterface> = font.clone();
    assert!(Rc::ptr_eq(&lf.unwrap(), &f) && Rc::ptr_eq(&bf.unwrap(), &f));
    assert_eq!(og.font_colors_raw(), [0x10_2030; 5]);
    // The colours equal the font's, so no colour flag is set.
    assert_eq!(og.opt_grp_flags(), 11);
    // The caption label: ID 48473061, the group's caption, at the gutters.
    let cap = og.caption_label().expect("caption");
    assert_eq!(cap.get_id(), opt_grp::CAPTION_ID);
    assert_eq!(cap.get_caption(), "Opts");
    assert_eq!((cap.get_l(), cap.get_t()), (4, 4));
    // AutoSize: the caption plus the gutters on both sides.
    assert_eq!(og.get_w(), 4 + cap.get_w() + 4);
    assert_eq!(og.get_h(), 4 + cap.get_h() + 4);
    // SetCaption reaches the label; flag 1 off deletes it, on makes it again.
    og.set_caption("Choice");
    assert_eq!(og.get_caption(), "Choice");
    assert_eq!(cap.get_caption(), "Choice");
    assert!(og.set_opt_grp_flag(opt_flag::CAPTION, false));
    assert!(og.caption_label().is_none());
    og.set_opt_grp_flag(opt_flag::CAPTION, true);
    assert_eq!(og.caption_label().expect("caption").get_caption(), "Choice");
}

#[test]
fn buttons_are_exclusive() {
    let (e, _cm, _font) = og_env();
    let og = group(&e);
    for (id, name) in [(1, "One"), (2, "Two"), (3, "Three")] {
        assert!(og.opt_btn_add(id, name, 0, None, None));
    }
    // ID 0 and an ID in use are refused.
    assert!(!og.opt_btn_add(0, "Zero", 0, None, None));
    assert!(!og.opt_btn_add(2, "Again", 0, None, None));
    og.set_auto_fill_type(fill_type::AUTO, 100);
    og.auto_size();
    let (b1, b2, b3) = (button(&og, 1), button(&og, 2), button(&og, 3));
    // The button got the caption, the button font, and flag 4 from group flag 2.
    assert_eq!(b2.get_caption(), "Two");
    assert!(WinBtnInterface::get_btn_flag(btn::as_btn(&*b2).unwrap(), btn::btn_flag::CAPTION));
    e.parent.clear();
    // A click toggles the button on and posts 678582774 to the group, whose
    // OnCommand selects it; the group posts {3, 0x88710F1C, id, value}.
    click(&e, &b2);
    assert_eq!(og.get_value(), 2);
    assert!(is_on(&b2) && !is_on(&b1) && !is_on(&b3));
    assert_eq!(changes(&e), [(31, 2)]);
    // Another button: the previous one goes off.
    click(&e, &b3);
    assert_eq!(og.get_value(), 3);
    assert!(is_on(&b3) && !is_on(&b2));
    // Clicking the selected button toggles it off, and SetValue turns it on
    // again: still selected, notified again.
    click(&e, &b3);
    assert!(is_on(&b3));
    assert_eq!(changes(&e), [(31, 2), (31, 3), (31, 3)]);
    // SetValue of an unknown ID turns the current button off first, then fails.
    assert!(!og.set_value(99));
    assert_eq!(og.get_value(), 3);
    assert!(!is_on(&b3));
    // OnCommand ignores every other code.
    assert!(!og.on_command(btn::NOTIFY_STATE, 1));
    assert!(og.on_command(btn::NOTIFY_ACTIVATED, 1));
    assert_eq!(og.get_value(), 1);
    // Deleting the selected button resets the value.
    assert!(og.opt_btn_delete(1));
    assert_eq!(og.get_value(), 0);
    assert!(og.get_opt_btn(1).is_none());
    assert!(!og.opt_btn_delete(42));
}

#[test]
fn automatic_layout_in_columns() {
    let (e, _cm, _font) = og_env();
    let og = group(&e);
    for id in 1..=3 {
        og.opt_btn_add(id, "B", 0, None, None);
    }
    let cap = og.caption_label().expect("caption");
    let (cw, ch) = (cap.get_w(), cap.get_h());
    let y0 = 4 + ch + 4;
    // One column when the fill height takes the three buttons.
    og.set_auto_fill_type(fill_type::AUTO, y0 + 48 + 4);
    let mut r = Rect::new(0, 0, 0, 0);
    assert!(og.get_min_max_info(&mut r));
    assert_eq!(r, Rect::new((4 + cw).max(4 + 60) + 4, y0 + 48 + 4, 0xFFFF, 0xFFFF));
    og.auto_size();
    assert_eq!(og.get_h(), y0 + 48 + 4);
    for (id, k) in [(1, 0), (2, 1), (3, 2)] {
        let b = button(&og, id);
        assert_eq!((b.get_l(), b.get_t()), (4, y0 + 16 * k));
    }
    // Two buttons a column: the third starts a column one width and one
    // gutter to the right.
    og.set_auto_fill_type(fill_type::AUTO, y0 + 32 + 4);
    og.get_min_max_info(&mut r);
    assert_eq!(r.left, 4 + 60 + 4 + 60 + 4);
    assert_eq!(r.top, y0 + 32 + 4);
    og.auto_size();
    let b3 = button(&og, 3);
    assert_eq!((b3.get_l(), b3.get_t()), (4 + 60 + 4, y0));
    // A wider third button: on_layout's column x adds the widest so far
    // (60), get_min_max_info_auto's the widest including the new button
    // (90), so the minimum width is larger than what the layout uses.
    assert!(og.opt_btn_size(3, 90, 16));
    og.get_min_max_info(&mut r);
    assert_eq!(r.left, (4 + 90 + 4) + 90 + 4);
    og.on_layout(0, og.get_h());
    assert_eq!(b3.get_l(), 4 + 60 + 4);
    // SetArea: an empty size becomes 1; with fill type 0 that height is the
    // new auto-fill height, so every button starts a column, and the size
    // is clamped up to that minimum.
    og.set_area(20, 30, 21, 31);
    assert_eq!(og.get_auto_fill_type(), (fill_type::AUTO, 1));
    assert_eq!((og.get_w(), og.get_h()), ((((4 + 60 + 4) + 60 + 4) + 90 + 4) + 90 + 4, y0 + 16 + 4));
}

#[test]
fn manual_layout_keeps_the_buttons() {
    let (e, _cm, _font) = og_env();
    let og = group(&e);
    og.set_auto_fill_type(fill_type::MANUAL, 0);
    og.opt_btn_add(1, "B", 0, None, None);
    og.opt_btn_add(2, "B", 0, None, None);
    assert!(og.opt_btn_move_to(1, 30, 40));
    assert!(og.opt_btn_move_to(2, 100, 10));
    assert!(og.opt_btn_size(2, 50, 70));
    assert!(!og.opt_btn_move_to(9, 0, 0));
    assert!(!og.opt_btn_size(9, 0, 0));
    // on_layout only places the caption.
    og.on_layout(0, og.get_h());
    assert_eq!((button(&og, 1).get_l(), button(&og, 1).get_t()), (30, 40));
    // The minimum: the right and bottom edges of every child plus the gutters.
    let mut r = Rect::new(0, 0, 0, 0);
    og.get_min_max_info(&mut r);
    assert_eq!(r, Rect::new(150 + 4, 80 + 4, 65535, 65535));
    og.auto_size();
    assert_eq!((og.get_w(), og.get_h()), (154, 84));
    // SetGutters re-sizes.
    og.set_gutters(10, 2);
    assert_eq!(og.get_gutters(), (10, 2));
    assert_eq!((og.get_w(), og.get_h()), (160, 82));
}

#[test]
fn paint_sequence() {
    let (e, _cm, _font) = og_env();
    let og = group(&e);
    og.set_fill_color_rgb(0x11_2233);
    og.set_opt_grp_flag(opt_flag::FILL, true);
    // The outline colours keep only 16 bits of the packed colour.
    assert!(og.set_outline_colors(0xAA_BBCC, 0x12_3456, 0xFE_DCBA, 0x0F_0F0F));
    assert_eq!(og.outline_colors_raw(), [0xBBCC, 0x3456, 0xDCBA, 0x0F0F]);
    assert_eq!(og.get_outline_colors(), (0xBBCC, 0x3456, 0xDCBA, 0x0F0F));
    let (w, h) = (og.get_w(), og.get_h());
    e.take_log();
    og.on_paint();
    let (r, b) = (w - 1, h - 1);
    assert_eq!(
        e.take_log(),
        [
            "SetColor(0x112233)".to_string(),
            format!("Fill(0,0,{w},{h})"),
            "SetColor(0xbbcc)".into(),
            format!("Line(0,0,0,{b})"),
            "SetColor(0x3456)".into(),
            format!("Line(0,0,{r},0)"),
            "SetColor(0xdcba)".into(),
            format!("Line({r},0,{r},{b})"),
            "SetColor(0xf0f)".into(),
            format!("Line(0,{b},{r},{b})"),
        ]
    );
    // A background image is tiled instead of the fill; without flag 8 no outline.
    let img: Rc<dyn BufferInterface> = MemBuffer::new(5, 7);
    assert!(og.set_back_bmp(Some(img)));
    og.set_opt_grp_flag(opt_flag::OUTLINE, false);
    og.on_paint();
    assert_eq!(e.take_log(), [format!("BltTiled(0,0,5,7 -> 0,0,{w},{h})")]);
    // Nothing at all without image, fill or outline.
    og.set_back_bmp(None);
    og.set_opt_grp_flag(opt_flag::FILL, false);
    og.on_paint();
    assert!(e.take_log().is_empty());
}

#[test]
fn colours_flags_and_enable() {
    let (e, _cm, _font) = og_env();
    let og = group(&e);
    og.opt_btn_add(1, "B", 0, None, None);
    let b = button(&og, 1);
    let bb = btn::as_btn(&*b).unwrap();
    // A button colour that differs from the font's sets the flag and both
    // button colour slots; the others (same as the font) are cleared.
    assert!(og.set_font_color(font_color::BUTTON, 0x77_8899));
    assert!(og.get_opt_grp_flag(opt_flag::BUTTON_COLOR));
    assert!(!og.get_opt_grp_flag(opt_flag::BUTTON_HIGHLIGHT_COLOR));
    assert_eq!(WinBtnInterface::get_font_color(bb, 0), Some(0x77_8899));
    assert_eq!(WinBtnInterface::get_font_color(bb, 1), Some(0x77_8899));
    assert_eq!(WinBtnInterface::get_font_color(bb, 2), None);
    // ClearFontColor: back to the font's colour, the flag goes.
    assert!(og.clear_font_color(font_color::BUTTON));
    assert_eq!(og.get_font_color(font_color::BUTTON), Some(0x10_2030));
    assert!(!og.get_opt_grp_flag(opt_flag::BUTTON_COLOR));
    assert_eq!(WinBtnInterface::get_font_color(bb, 0), None);
    assert!(!og.clear_font_color(7));
    assert!(!og.set_font_color(7, 1));
    // The disabled label colour is used when the group is disabled, which
    // disables the buttons too.
    og.set_font_color(font_color::LABEL_DISABLED, 0x44_5566);
    assert!(og.get_opt_grp_flag(opt_flag::LABEL_DISABLED_COLOR));
    og.set_flag(ENABLED, false);
    assert!(!b.is_enabled());
    let cap = og.caption_label().unwrap();
    let t = text::query_text(&*cap).unwrap();
    assert_eq!(t.get_text_color_native(), Some(0x44_5566));
    og.set_flag(ENABLED, true);
    assert!(b.is_enabled());
    // A new button font reaches every button.
    let other = RecFont::new(6, 10);
    og.set_btn_font(Some(other.clone()));
    let f: Rc<dyn FontInterface> = other;
    assert!(Rc::ptr_eq(&bb.font().unwrap(), &f));
}

#[test]
fn keys_go_to_the_notification_target() {
    let (e, _cm, _font) = og_env();
    let og = group(&e);
    e.parent.clear();
    let mut m = Message::key(msg::KEY_DOWN, 'X' as u32, 3, 1);
    og.do_message(&mut m);
    let mut m = Message::key(msg::KEY_UP, 'X' as u32, 0, 1);
    og.do_message(&mut m);
    assert_eq!(e.parent.of_type(msg::KEY_DOWN), [('X' as u64, 3, 0)]);
    assert_eq!(e.parent.of_type(msg::KEY_UP), [('X' as u64, 0, 0)]);
}

#[test]
fn create_opt_grp_like_the_control_manager() {
    let (_e, cm, _font) = og_env();
    let w = opt_grp::create_opt_grp(&cm, 9, "Group", Some(&Rect::new(10, 20, 110, 220))).expect("group");
    let og = as_opt_grp(&*w).expect("option group");
    assert_eq!(w.get_id(), 9);
    assert_eq!(w.get_caption(), "Group");
    // `set_area(rect.left, rect.right, rect.top, rect.bottom)` takes its arguments in that order. This test uses left 10, top 110, right 20, bottom 220.
    assert_eq!(w.get_area(), Rect::new(10, 110, 20, 220));
    // SetOptGrpFlag(1, true) made the caption, (4, false), (8, true).
    assert!(
        og.get_opt_grp_flag(opt_flag::CAPTION)
            && !og.get_opt_grp_flag(opt_flag::FILL)
            && og.get_opt_grp_flag(opt_flag::OUTLINE)
    );
    assert!(og.caption_label().is_some());
    // DefaultColor(-1466548307) is (64, 64, 64), DefaultColor(144064431)
    // (192, 192, 192): packed, then 16 bits.
    assert_eq!(og.outline_colors_raw(), [0x4040, 0x4040, 0xC0C0, 0x4040]);
    // SetAutoFillType(0, rect height).
    assert_eq!(og.get_auto_fill_type(), (fill_type::AUTO, 200));
    // Without a rect: no SetArea, height 128.
    let w2 = opt_grp::create_opt_grp(&cm, 10, "", None).expect("group");
    assert_eq!(w2.get_area(), Rect::new(0, 0, 0, 0));
    assert_eq!(as_opt_grp(&*w2).unwrap().get_auto_fill_type(), (fill_type::AUTO, 128));
}

fn uint(id: u32, v: u32) -> ScriptParam {
    (id, Some(VariantValue::Uint32(v)))
}

fn string(id: u32, v: &str) -> ScriptParam {
    (id, Some(VariantValue::String(v.to_string())))
}

#[test]
fn interpret_properties_like_a_ui_script() {
    let (e, cm, _font) = og_env();
    let label_font = RecFont::new(7, 9);
    cm.set_system_font(0x55, Some(label_font.clone()));
    script_props::set_string_loader(Some(Rc::new(|g, i| Some(format!("text {g:x} {i:x}")))));
    let image: Rc<dyn BufferInterface> = MemBuffer::new(128, 16);
    let img = image.clone();
    vs::set_buffer_loader(Some(Rc::new(move |g, i| if (g, i) == (0x33, 0x44) { Some(img.clone()) } else { None })));
    let og = group(&e);
    let w: WinRef = og.clone();
    // The pre pass.
    let pre: Vec<ScriptParam> = vec![
        uint(props::BUTTON_CAPTIONS, 0),
        uint(props::FILL, 1),
        uint(props::OUTLINE, 0),
        string(props::GUTTERS, "(6,7)"),
        uint(props::LABEL_FONT, 0x55),
        string(props::BUTTON_FONT, "main9"),
        string(props::COLOR_BUTTON, "(1,2,3)"),
        string(props::CAPTION_KEY, "{11,22}"),
        string(props::BACK_IMAGE, "{33,44}"),
        string(props::OUTLINE_COLORS, "(1,2,3)(4,5,6)(7,8,9)(10,11,12)"),
        uint(props::FILL_TYPE, props::FILL_TYPE_AUTO),
        uint(props::FILL_HEIGHT, 77),
    ];
    assert!(script_props::interpret(opt_grp::IID_IGZWINOPTGRP, &w, &pre, true));
    assert!(!og.get_opt_grp_flag(opt_flag::BUTTON_CAPTIONS));
    assert!(og.get_opt_grp_flag(opt_flag::FILL));
    assert!(!og.get_opt_grp_flag(opt_flag::OUTLINE));
    assert_eq!(og.get_gutters(), (6, 7));
    let lf: Rc<dyn FontInterface> = label_font;
    assert!(Rc::ptr_eq(&og.fonts().0.unwrap(), &lf));
    // SetWinFont(win, id, 0) and SetWinFont(win, name, 1).
    assert_eq!(*w.get_param(script_props::PARAM_GZWIN_FONT).unwrap().borrow(), VariantValue::Uint32(0x55));
    assert_eq!(
        *w.get_param(script_props::PARAM_GZWIN_FONT + 1).unwrap().borrow(),
        VariantValue::String("main9".into())
    );
    assert_eq!(og.get_font_color(font_color::BUTTON), Some(0x01_0203));
    // The caption from LoadStringA; the key in param 1246426284.
    assert_eq!(og.get_caption(), "text 11 22");
    assert_eq!(*w.get_param(props::PARAM_CAPTION_KEY).unwrap().borrow(), script_props::void_bytes(&[0x11, 0x22]));
    // The background image and its key.
    assert!(og.back_bmp().is_some());
    assert_eq!(
        *w.get_param(script_props::PARAM_GZWIN_IMAGE).unwrap().borrow(),
        script_props::void_bytes(&[0x33, 0x44])
    );
    // Four colours, 16 bits kept.
    assert_eq!(og.outline_colors_raw(), [0x0203, 0x0506, 0x0809, 0x0B0C]);
    assert_eq!(og.get_auto_fill_type(), (fill_type::AUTO, 77));
    // Any other fill type value is manual.
    script_props::interpret(opt_grp::IID_IGZWINOPTGRP, &w, &[uint(props::FILL_TYPE, 1)], true);
    assert_eq!(og.get_auto_fill_type(), (fill_type::MANUAL, 1));
    // The post pass: buttons "id:caption:n:{group,instance}:(l,t,r,b)".
    let post: Vec<ScriptParam> = vec![
        string(props::BUTTON, "5:Five:0:{33,44}:(0,0,128,16)"),
        // Splitting on ':' yields an empty string once no ':' remains, so the caption here is empty, there is no image, and the stale image key is still recorded.
        string(props::BUTTON, "6:Six"),
        string(props::BUTTON_POSITION, "5:(40,50)"),
        string(props::BUTTON_SIZE, "6:(70,18)"),
        uint(props::VALUE, 5),
    ];
    script_props::interpret(opt_grp::IID_IGZWINOPTGRP, &w, &post, false);
    let b5 = button(&og, 5);
    let b6 = button(&og, 6);
    assert_eq!(b5.get_caption(), "Five");
    assert!(WinBtnInterface::get_buffer(btn::as_btn(&*b5).unwrap()).is_some());
    assert_eq!(b6.get_caption(), "");
    assert_eq!(
        *b6.get_param(script_props::PARAM_GZWIN_IMAGE).unwrap().borrow(),
        script_props::void_bytes(&[0x33, 0x44])
    );
    assert_eq!((b5.get_l(), b5.get_t()), (40, 50));
    assert_eq!((b6.get_w(), b6.get_h()), (70, 18));
    assert_eq!(og.get_value(), 5);
    assert!(is_on(&b5));
    assert_eq!(*w.get_param(props::PARAM_AUTO_SIZE).unwrap().borrow(), VariantValue::Bool(false));
    // 772: true and AutoSize.
    script_props::interpret(opt_grp::IID_IGZWINOPTGRP, &w, &[(props::AUTO_SIZE, None)], false);
    assert_eq!(*w.get_param(props::PARAM_AUTO_SIZE).unwrap().borrow(), VariantValue::Bool(true));
    script_props::set_string_loader(None);
}
