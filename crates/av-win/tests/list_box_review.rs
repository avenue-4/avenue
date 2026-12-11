//! Regression tests from reviewing the list box and option group: values held across loop iterations, and a bounded string comparison using `strncmp`.

mod common;
mod value_common;

use std::rc::Rc;

use av_win::controls::btn::{self, WinBtnInterface};
use av_win::controls::list_box::{self, WinListBox, WinListBoxInterface};
use av_win::controls::opt_grp::{self, WinOptGrp, WinOptGrpInterface, props};
use av_win::ctrl_mgr::{CtrlCreator, WinCtrlMgr, WinCtrlMgrInterface};
use av_win::ids;
use av_win::script_props::{self, ScriptParam};
use av_win::services;
use av_win::win::{WinInterface, WinRef};
use framework::math::Rect;
use framework::variant::VariantValue;

use common::RecFont;
use value_common::*;

// ---------------------------------------------------------------------------
// 1. InterpretPropertiesWinOptGrp: the button id of 3857/3858 lives in the
//    same stack slot (-0x78(%rbp)) as the id of the 3853 loop.
// ---------------------------------------------------------------------------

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

fn og_env() -> (Env, Rc<WinCtrlMgr>, Rc<RecFont>) {
    let e = env();
    let cm = av_win::ctrl_mgr::install();
    let font = RecFont::new(8, 12);
    cm.set_system_font(opt_grp::SYS_FONT_DEFAULT, Some(font.clone()));
    cm.register_ctrl_creator(Rc::new(Creator));
    (e, cm, font)
}

fn string(id: u32, v: &str) -> ScriptParam {
    (id, Some(VariantValue::String(v.to_string())))
}

#[test]
fn opt_grp_position_entry_without_id_reuses_the_last_button_id() {
    let (e, _cm, _font) = og_env();
    let og = WinOptGrp::new();
    og.set_id(31);
    let w: WinRef = og.clone();
    let p: WinRef = e.parent.clone();
    assert!(p.child_add(&w));
    let post: Vec<ScriptParam> = vec![
        string(props::BUTTON, "5:Five:0::(0,0,1,1)"),
        // No ':' : SplitToken gives "", sscanf("%d") fails, the id slot keeps 5.
        string(props::BUTTON_POSITION, "(40,50)"),
    ];
    script_props::interpret(opt_grp::IID_IGZWINOPTGRP, &w, &post, false);
    let b5 = og.get_opt_btn(5).expect("button 5");
    // Original: OptBtnMoveTo(5, 40, 50). The port uses id 0 (fresh variable).
    println!("button 5 at ({}, {})", b5.get_l(), b5.get_t());
    assert_eq!((b5.get_l(), b5.get_t()), (40, 50), "original moves button 5");
}

// Regression 2: the three `%02x` targets of `sscanf` in the list box paint routine are only written when a conversion succeeds, and their values persist across lines.

fn font_env() -> (Env, Rc<RecFont>) {
    let e = env();
    let font = RecFont::new(8, 12);
    services::wcm().expect("wcm").set_system_font(list_box::SYS_FONT_DEFAULT, Some(font.clone()));
    (e, font)
}

#[test]
fn list_box_colour_prefix_components_persist_across_lines() {
    let (e, font) = font_env();
    let lb = WinListBox::new(false);
    let w: WinRef = lb.clone();
    e.add(&w, 10, 20, 110, 82);
    lb.insert_string("#FF8000A", -2, 0);
    lb.insert_string("#12zzzzB", -2, 1);
    font.take();
    lb.on_paint();
    let draws = font.draws();
    println!("{draws:#?}");
    // Line 2: sscanf converts only "12"; g and b keep 0x80, 0x00 from line 1.
    let want = lb.make_fill_color(0x12, 0x80, 0x00);
    assert!(draws[1].contains(&format!("{want:#x}")), "original colour {want:#x}, got {}", draws[1]);
}

// ---------------------------------------------------------------------------
// 3. GetIndexFromString(int&, const StringInterface&) const: IsEqual(&item, true)
//    is "same length && strncmp(...) == 0".
// ---------------------------------------------------------------------------

#[test]
fn list_box_get_index_from_igzstring_uses_strncmp() {
    let (e, _font) = font_env();
    let lb = WinListBox::new(false);
    let w: WinRef = lb.clone();
    e.add(&w, 10, 20, 110, 82);
    lb.insert_string("a\0b", -2, 0);
    // Same length 3; strncmp stops at the NUL: equal in the original.
    assert_eq!(lb.get_index_from_string("a\0c"), Some(0));
}

#[test]
#[ignore = "reviewer dump tool: reads inputs.txt from a rv_listbox folder in the temp directory"]
fn dump_libcxx_sort_permutations() {
    let dir = std::env::temp_dir().join("rv_listbox");
    let dir = dir.display();
    let input = std::fs::read_to_string(format!("{dir}/inputs.txt")).unwrap();
    let mut out = String::new();
    for line in input.lines() {
        let mut v: Vec<(i64, usize)> =
            line.split_whitespace().enumerate().map(|(k, s)| (s.parse().unwrap(), k)).collect();
        let less = |a: &(i64, usize), b: &(i64, usize)| a.0 < b.0;
        list_box::libcxx_sort(&mut v, &less);
        out.push_str(&v.iter().map(|p| p.1.to_string()).collect::<Vec<_>>().join(" "));
        out.push('\n');
    }
    std::fs::write(format!("{dir}/rust_out.txt"), out).unwrap();
}
