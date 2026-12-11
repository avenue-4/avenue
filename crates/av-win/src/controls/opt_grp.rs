//! An option group: a window holding a caption label and radio-style buttons, of which at most one is on. The group's value is the ID of the selected button.
//! Buttons are created as button controls and the caption as a text control (child ID 48473061), either from the control manager's default creator or from a registered control creator. A clicked button posts `{3, 678582774, id, state}` to its notification target, which is the group. The group's `OnCommand` then calls `set_value(id)`: the previous value's button is turned off, the new one is turned on, and `{3, -2005856484, id, value}` is posted to the group's notification target, even when the value did not change.
//! Layout (automatic fill type 0): the caption is placed at the gutters, then the buttons follow in the order they were added, top to bottom in columns as tall as the auto-fill height. The minimum size needed is reported by the min/max query and applied by `AutoSize`. Fill type 1 leaves the buttons where they were put (`opt_btn_move_to`) and sizes the group around them.
//! Painting: the background image is tiled, or the fill colour is used when flag 4 is set. Flag 8 draws the outline as four lines in four colours. The outline colours are stored in 16-bit fields, so only the low 16 bits of each packed colour survive.
//! The object exposes two interfaces: [`WinOptGrpInterface`] (IID -1590465344) and `WinInterface`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::math::Rect;
use framework::variant::VariantValue;

use super::btn::{self, WinBtnInterface};
use super::list_box::scan_format_ints;
use super::text;
use super::value_support as vs;
use crate::com::{self, WinObject};
use crate::ctrl_mgr::{WinCtrlMgr, WinCtrlMgrInterface};
use crate::draw::{BufferInterface, FontInterface};
use crate::flags::ENABLED;
use crate::ids;
use crate::message::msg;
use crate::script_props::{self, ScriptParam};
use crate::services;
use crate::win::{self, WinInterface, WinRef, Window, base};
use framework::cast::*;

/// The label font and the button font of a group.
type FontPair = (Option<Rc<dyn FontInterface>>, Option<Rc<dyn FontInterface>>);

/// Registers class ID -1590465343 with the object factory, which creates new groups.
pub const CLSID_GZWIN_OPT_GRP: u32 = ids::CLSID_GZWIN_OPT_GRP;
/// Interface lookup answers IID -1590465344 here; any other IID is passed on to the base window's lookup.
pub const IID_IGZWINOPTGRP: u32 = ids::IID_IGZWINOPTGRP;
/// WinBtnInterface (34832, 0x8810): the IID every button lookup uses.
pub const IID_IGZWINBTN: u32 = ids::IID_IGZWINBTN;
/// WinTextInterface (556588063, 0x212CDC1F): the caption lookups.
pub const IID_IGZWINTEXT: u32 = ids::IID_IGZWINTEXT;

/// The caption label's child ID (`create_main_caption`, `on_layout`, …: 0x02E3A3E5).
pub const CAPTION_ID: u32 = 48473061;
/// `OptBtnAdd`: `CreateCtrl(0xA8963E4B, 34832)`.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const CTRL_TYPE_BUTTON: u32 = (-1466548661i32) as u32;
/// `create_main_caption`: `CreateCtrl(1217805875, 556588063)`.
pub const CTRL_TYPE_LABEL: u32 = 1217805875;
/// `SetValue`: PostMsg(target, 3, 0x88710F1C, `GetID()`, value).
pub const NOTIFY_VALUE_CHANGED: u32 = 0x8871_0F1C;
/// `OnCommand`: the button notification that selects (`cmpl $0x287259f6`),
/// WinBtn's `ButtonActivated`.
pub const NOTIFY_BUTTON_ACTIVATED: u32 = btn::NOTIFY_ACTIVATED;
/// `check_btn_font` / `check_label_font`: `SystemFont(-929678244)`, else
/// `SystemFont(1754676300)`.
pub const SYS_FONT_OPT_GRP: i32 = -929678244;
pub const SYS_FONT_DEFAULT: i32 = 1754676300;
/// The unset font colour (ctor: 0xFFFFFFFF in all five).
pub const COLOR_UNSET: u32 = u32::MAX;

/// Option-group flags (`flags`).
pub mod opt_flag {
    /// The caption label (child 48473061) exists.
    pub const CAPTION: u32 = 0x1;
    /// Buttons show their captions: `OptBtnAdd` sets button flag 4 from it.
    pub const BUTTON_CAPTIONS: u32 = 0x2;
    /// `Paint` fills with the fill colour when there is no background image.
    pub const FILL: u32 = 0x4;
    /// `Paint` draws the outline.
    pub const OUTLINE: u32 = 0x8;
    /// `update_font_flags_label`: the label colour (index 0) differs from the
    /// label font's own.
    pub const LABEL_COLOR: u32 = 0x10_0000;
    /// The disabled label colour (index 1) differs.
    pub const LABEL_DISABLED_COLOR: u32 = 0x40_0000;
    /// `update_font_flags_button`: button colours 2 / 3 / 4 differ from the
    /// button font's own.
    pub const BUTTON_COLOR: u32 = 0x100_0000;
    pub const BUTTON_HIGHLIGHT_COLOR: u32 = 0x200_0000;
    pub const BUTTON_DISABLED_COLOR: u32 = 0x400_0000;
    /// ctor: 11 = CAPTION | `BUTTON_CAPTIONS` | OUTLINE.
    pub const DEFAULT: u32 = 11;
}

/// Font colour slot index; each slot is 4 bytes.
pub mod font_color {
    /// The caption label.
    pub const LABEL: u32 = 0;
    /// The caption label of a disabled group.
    pub const LABEL_DISABLED: u32 = 1;
    /// Button font colours 0 and 1.
    pub const BUTTON: u32 = 2;
    /// Button font colours 2 and 3.
    pub const BUTTON_HIGHLIGHT: u32 = 3;
    /// Button font colours 4 and 5.
    pub const BUTTON_DISABLED: u32 = 4;
}

/// Auto-fill types (`SetAutoFillType`).
pub mod fill_type {
    /// Columns as high as the auto-fill height (`on_layout` places the buttons).
    pub const AUTO: i32 = 0;
    /// The buttons stay where they are put.
    pub const MANUAL: i32 = 1;
}

/// The WinOptGrp data (offsets in the comments).
pub struct WinOptGrp {
    pub win: Window,
    /// Option-group flags, initialised to 11 by the constructor.
    flags: Cell<u32>,
    /// The button class ID. It is stored only.
    btn_clsid: Cell<u32>,
    /// Auto-fill type, initialised to 0 by the constructor.
    auto_fill_type: Cell<i32>,
    /// Auto-fill height, initialised to 128 by the constructor.
    auto_fill_height: Cell<i32>,
    /// The x and y gutters, each initialised to 4 by the constructor.
    gutter_x: Cell<u8>,
    gutter_y: Cell<u8>,
    /// Outline colours (left, top,
    /// right, bottom), 16 bits each (initialised to 0 by the constructor).
    outline_colors: [Cell<u16>; 4],
    /// The ID of the button that is on, initialised to 0 by the constructor.
    value: Cell<u32>,
    /// The background image.
    back_bmp: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// The font for labels.
    label_font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The font for buttons.
    btn_font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// Font colours indexed by option-group font colour index, initialised to 0xFFFFFFFF by the
    /// constructor.
    font_colors: [Cell<u32>; 5],
}

impl WinOptGrp {
    /// Sets the field defaults for a new group.
    pub fn construct() -> WinOptGrp {
        WinOptGrp {
            win: Window::new(),
            flags: Cell::new(opt_flag::DEFAULT),
            btn_clsid: Cell::new(0),
            auto_fill_type: Cell::new(fill_type::AUTO),
            auto_fill_height: Cell::new(128),
            gutter_x: Cell::new(4),
            gutter_y: Cell::new(4),
            outline_colors: [Cell::new(0), Cell::new(0), Cell::new(0), Cell::new(0)],
            value: Cell::new(0),
            back_bmp: RefCell::new(None),
            label_font: RefCell::new(None),
            btn_font: RefCell::new(None),
            font_colors: [
                Cell::new(COLOR_UNSET),
                Cell::new(COLOR_UNSET),
                Cell::new(COLOR_UNSET),
                Cell::new(COLOR_UNSET),
                Cell::new(COLOR_UNSET),
            ],
        }
    }

    pub fn new() -> Rc<WinOptGrp> {
        win::finish_new(Self::construct())
    }

    /// The flag word (`flags`).
    pub fn opt_grp_flags(&self) -> u32 {
        self.flags.get()
    }

    /// The button class ID (`btn_clsid`).
    pub fn btn_clsid(&self) -> u32 {
        self.btn_clsid.get()
    }

    /// The outline colours as stored (16 bits each).
    pub fn outline_colors_raw(&self) -> [u16; 4] {
        [
            self.outline_colors[0].get(),
            self.outline_colors[1].get(),
            self.outline_colors[2].get(),
            self.outline_colors[3].get(),
        ]
    }

    /// The font colours as stored (`font_colors`).
    pub fn font_colors_raw(&self) -> [u32; 5] {
        [
            self.font_colors[0].get(),
            self.font_colors[1].get(),
            self.font_colors[2].get(),
            self.font_colors[3].get(),
            self.font_colors[4].get(),
        ]
    }

    /// The background image (`back_bmp`).
    pub fn back_bmp(&self) -> Option<Rc<dyn BufferInterface>> {
        self.back_bmp.borrow().clone()
    }

    /// The label and button fonts (`label_font`, `btn_font`).
    pub fn fonts(&self) -> FontPair {
        (self.label_font.borrow().clone(), self.btn_font.borrow().clone())
    }

    /// The caption label child, as the window.
    pub fn caption_label(&self) -> Option<WinRef> {
        self.get_child_as(CAPTION_ID, IID_IGZWINTEXT)
    }

    /// The system font `check_btn_font` / `check_label_font` fall back to.
    fn system_font() -> Option<Rc<dyn FontInterface>> {
        let wcm = services::wcm()?;
        wcm.system_font(SYS_FONT_OPT_GRP).or_else(|| wcm.system_font(SYS_FONT_DEFAULT))
    }

    /// Without a button font, the system font (ID -929678244, otherwise 1754676300) becomes the button font. Its colour fills the unset button colours 2, 3 and 4 first. Returns false when there is no control manager or no such font.
    pub fn check_btn_font(&self) -> bool {
        if self.btn_font.borrow().is_some() {
            return true;
        }
        let Some(font) = Self::system_font() else { return false };
        let fc = font.get_font_color();
        for i in [2, 3, 4] {
            if self.font_colors[i].get() == COLOR_UNSET {
                self.font_colors[i].set(fc);
            }
        }
        self.set_btn_font(Some(font));
        self.btn_font.borrow().is_some()
    }

    /// Does the same for the label font and colours 0 and 1.
    pub fn check_label_font(&self) -> bool {
        if self.label_font.borrow().is_some() {
            return true;
        }
        let Some(font) = Self::system_font() else { return false };
        let fc = font.get_font_color();
        for i in [0, 1] {
            if self.font_colors[i].get() == COLOR_UNSET {
                self.font_colors[i].set(fc);
            }
        }
        self.set_label_font(Some(font));
        self.label_font.borrow().is_some()
    }

    /// Does nothing if the caption already exists, and requires the label font. Otherwise creates a text control (ID 48473061) as the group's caption, with the label font, text flag 2 off, a transparent background, and fitted to its text with both flags false, then adds it as a child and returns the result of that add.
    /// The label flags and colour are then updated, even if the control could not be created.
    pub fn create_main_caption(&self) -> bool {
        if self.child_exists_id(CAPTION_ID) {
            return true;
        }
        if !self.check_label_font() {
            return false;
        }
        let Some(wcm) = services::wcm() else { return false };
        let mut ok = false;
        if let Some(w) = wcm.create_ctrl(CTRL_TYPE_LABEL, IID_IGZWINTEXT)
            && let Some(t) = text::query_text(&*w)
        {
            t.as_igz_win().set_id(CAPTION_ID);
            // Sets the window caption to its current caption.
            w.set_caption(&self.get_caption());
            t.set_font(self.label_font.borrow().clone());
            t.set_win_text_flag(2, false);
            t.set_background_opaque(false);
            t.fit_window_to_text(false, false);
            ok = self.child_add(&w);
        }
        self.update_font_flags_label();
        self.update_label_color();
        ok
    }

    /// Fits the caption to its text and places it at the gutters. The buttons start one gutter below it.
    /// With fill type 1 that is all. Otherwise the buttons, oldest child first, go top to bottom. A button that would pass `h - gutterY` starts a new column `width + gutterX` to the right, where width is the widest button so far (not reset per column).
    pub fn on_layout(&self, _w: i32, h: i32) -> bool {
        let gx = i32::from(self.gutter_x.get());
        let gy = i32::from(self.gutter_y.get());
        let mut y0 = gy;
        if self.flags.get() & opt_flag::CAPTION != 0
            && let Some(c) = self.get_child_as(CAPTION_ID, IID_IGZWINTEXT)
            && let Some(t) = text::query_text(&*c)
        {
            t.fit_window_to_text(false, false);
            let tw = t.as_igz_win();
            tw.win_move_to(i32::from(self.gutter_x.get()), i32::from(self.gutter_y.get()));
            y0 = tw.get_h().wrapping_add(y0).wrapping_add(i32::from(self.gutter_y.get()));
        }
        if self.auto_fill_type.get() == fill_type::MANUAL {
            return true;
        }
        let mut x = gx;
        let max_h = h.wrapping_sub(gy);
        let mut col_w = 0;
        let mut y = y0;
        let kids = self.win.children();
        for c in kids.iter().rev() {
            let Some(b) = btn::as_btn(&**c) else { continue };
            let Some(bw) = WinBtnInterface::as_igz_win(b) else { continue };
            if bw.get_h().wrapping_add(y) > max_h {
                x = x.wrapping_add(col_w).wrapping_add(i32::from(self.gutter_x.get()));
                y = y0;
            }
            let w = bw.get_w();
            if w >= col_w {
                col_w = w;
            }
            bw.win_move_to(x, y);
            y = y.wrapping_add(bw.get_h());
        }
        true
    }

    /// With a caption, `LABEL_COLOR` and `LABEL_DISABLED_COLOR` are set when colours 0 and 1 differ from the label font's colour. Returns false without a label font.
    pub fn update_font_flags_label(&self) -> bool {
        if self.flags.get() & opt_flag::CAPTION == 0 {
            return true;
        }
        let font = self.label_font.borrow().clone();
        let Some(font) = font else { return false };
        let fc = font.get_font_color();
        let v = self.flags.get();
        let v = if self.font_colors[0].get() == fc { v & !opt_flag::LABEL_COLOR } else { v | opt_flag::LABEL_COLOR };
        self.flags.set(v);
        let v = if self.font_colors[1].get() == fc {
            v & !opt_flag::LABEL_DISABLED_COLOR
        } else {
            v | opt_flag::LABEL_DISABLED_COLOR
        };
        self.flags.set(v);
        true
    }

    /// With a caption, the label gets colour 1 when the group is disabled (if `LABEL_DISABLED_COLOR` is set), otherwise colour 0 (if `LABEL_COLOR` is set). Then invalidates the group and its parents. Returns false without the label.
    pub fn update_label_color(&self) -> bool {
        if self.flags.get() & opt_flag::CAPTION == 0 {
            return true;
        }
        let Some(c) = self.get_child_as(CAPTION_ID, IID_IGZWINTEXT) else { return false };
        if let Some(t) = text::query_text(&*c) {
            let enabled = self.get_flag(ENABLED);
            let f = self.flags.get();
            if !enabled {
                if f & opt_flag::LABEL_DISABLED_COLOR != 0 {
                    t.set_text_color_native(self.font_colors[1].get());
                }
            } else if f & opt_flag::LABEL_COLOR != 0 {
                t.set_text_color_native(self.font_colors[0].get());
            }
        }
        self.invalidate_self_and_parents();
        true
    }

    /// `BUTTON_COLOR`, `BUTTON_HIGHLIGHT_COLOR` and `BUTTON_DISABLED_COLOR` are set when colours 2, 3 and 4 differ from the button font's colour. Returns false without a button font.
    pub fn update_font_flags_button(&self) -> bool {
        let font = self.btn_font.borrow().clone();
        let Some(font) = font else { return false };
        let fc = font.get_font_color();
        let flags = self.flags.get();
        let flags_c = if self.font_colors[2].get() == fc {
            flags & !opt_flag::BUTTON_COLOR
        } else {
            flags | opt_flag::BUTTON_COLOR
        };
        let flags_ch = if self.font_colors[3].get() == fc {
            flags_c & !opt_flag::BUTTON_HIGHLIGHT_COLOR
        } else {
            flags_c | opt_flag::BUTTON_HIGHLIGHT_COLOR
        };
        let v = if self.font_colors[4].get() == fc {
            flags_ch & !opt_flag::BUTTON_DISABLED_COLOR
        } else {
            flags_ch | opt_flag::BUTTON_DISABLED_COLOR
        };
        self.flags.set(v);
        true
    }

    /// Sets or clears the given bits. Flag 1 removes the caption child or creates it; flags 4 and 8 trigger a repaint.
    pub fn set_opt_grp_flag_impl(&self, mask: u32, on: bool) -> bool {
        if on {
            self.flags.set(self.flags.get() | mask);
        } else {
            self.flags.set(self.flags.get() & !mask);
        }
        match mask {
            opt_flag::CAPTION => {
                if !on {
                    // ChildDelete(GetChildWindowFromID(48473061)), also for null.
                    if let Some(c) = self.get_child_window_from_id(CAPTION_ID) {
                        self.child_delete(&c);
                    }
                    return true;
                }
                self.create_main_caption();
                true
            }
            opt_flag::OUTLINE | opt_flag::FILL => {
                self.invalidate_self_and_parents();
                true
            }
            _ => true,
        }
    }

    /// The minimum size of the automatic layout for the current auto-fill height. The maximum is 0xFFFF x 0xFFFF.
    /// Columns are laid out as in `on_layout`, except that a new column's x adds the widest button, including the one that starts it, and the width restarts from that button.
    pub fn get_min_max_info_auto(&self, rect: &mut Rect) -> bool {
        let fill_h = self.auto_fill_height.get();
        let gy = i32::from(self.gutter_y.get());
        *rect = Rect::new(i32::from(self.gutter_x.get()), gy, 0xFFFF, 0xFFFF);
        let mut y0 = gy;
        if self.flags.get() & opt_flag::CAPTION != 0
            && let Some(c) = self.get_child_as(CAPTION_ID, IID_IGZWINTEXT)
            && let Some(t) = text::query_text(&*c)
        {
            t.fit_window_to_text(false, false);
            let tw = t.as_igz_win();
            let w = (i32::from(self.gutter_x.get())).wrapping_add(tw.get_w());
            if w > rect.left {
                rect.left = w;
            }
            rect.top = rect.top.wrapping_add(tw.get_h());
            y0 = gy.wrapping_add(tw.get_h()).wrapping_add(i32::from(self.gutter_y.get()));
        }
        let mut x = i32::from(self.gutter_x.get());
        let max_y = fill_h.wrapping_sub(gy);
        let mut y = y0;
        let mut col_w = 0;
        let kids = self.win.children();
        for c in kids.iter().rev() {
            let Some(b) = btn::as_btn(&**c) else { continue };
            let Some(bw) = WinBtnInterface::as_igz_win(b) else { continue };
            let w = bw.get_w();
            if w > col_w {
                col_w = w;
            }
            if bw.get_h().wrapping_add(y) > max_y {
                x = col_w.wrapping_add(x).wrapping_add(i32::from(self.gutter_x.get()));
                y = y0;
                col_w = w;
            }
            y = bw.get_h().wrapping_add(y);
            let right = x.wrapping_add(col_w);
            if right > rect.left {
                rect.left = right;
            }
            if y > rect.top {
                rect.top = y;
            }
        }
        rect.left = rect.left.wrapping_add(i32::from(self.gutter_x.get()));
        rect.top = rect.top.wrapping_add(i32::from(self.gutter_y.get()));
        true
    }

    /// The right and bottom edges of all children (the caption included) plus the gutters. The maximum is 65535 x 65535.
    pub fn get_min_max_info_manual(&self, rect: &mut Rect) -> bool {
        *rect = Rect::new(0, 0, 65535, 65535);
        for c in self.win.children().iter() {
            if c.get_r() > rect.left {
                rect.left = c.get_r();
            }
            if c.get_b() > rect.top {
                rect.top = c.get_b();
            }
        }
        rect.left = rect.left.wrapping_add(i32::from(self.gutter_x.get()));
        rect.top = (i32::from(self.gutter_y.get())).wrapping_add(rect.top);
        true
    }

    /// Hides the window, releases the background image, clears the label and button fonts, then runs the base window shutdown. Called from the destructor.
    fn shutdown_impl(&self) -> bool {
        self.hide_window();
        let b = self.back_bmp.borrow_mut().take();
        drop(b);
        self.set_label_font(None);
        self.set_btn_font(None);
        base::shutdown(self);
        true
    }
}

/// Called for each child. The parent is queried for the group interface, which decides for each pair of button colour slots whether the colour is set or cleared:
/// `BUTTON_COLOR` sets slots 0 and 1 from colour 2, `BUTTON_HIGHLIGHT_COLOR` sets slots 2 and 3 from colour 3, and `BUTTON_DISABLED_COLOR` sets slots 4 and 5 from colour 4.
fn enumfunc_btncolors(parent: &dyn WinInterface, child: &WinRef, colors: &[Cell<u32>; 5]) -> bool {
    let Some(og) = as_opt_grp(parent) else { return false };
    let og: &dyn WinOptGrpInterface = og;
    let Some(b) = btn::as_btn(&**child) else { return true };
    let pairs = [
        (opt_flag::BUTTON_COLOR, 0, 2usize),
        (opt_flag::BUTTON_HIGHLIGHT_COLOR, 2, 3),
        (opt_flag::BUTTON_DISABLED_COLOR, 4, 4),
    ];
    for (flag, slot, idx) in pairs {
        if og.get_opt_grp_flag(flag) {
            let c = colors[idx].get();
            WinBtnInterface::set_font_color(b, slot, c);
            WinBtnInterface::set_font_color(b, slot + 1, c);
        } else {
            WinBtnInterface::clear_font_color(b, slot);
            WinBtnInterface::clear_font_color(b, slot + 1);
        }
    }
    true
}

impl WinInterface for WinOptGrp {
    // Interface lookup checks IID -1590465344 first, then falls back to the base window's interfaces.
    crate::win_interface_ids! { WinOptGrp { dyn WinOptGrpInterface } }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::OptGrp(self))
    }
    crate::impl_win_plumbing!(win);

    /// Requires the button and label fonts to be found. Creates the caption when flag 1 is set; if that fails, init fails and the parent add is undone.
    /// Then sizes the group: `AutoSize` for fill type 0, otherwise layout at width 0 with the current height. Then runs the base window init.
    fn init(&self) -> bool {
        if vs::get_init_flag(self) {
            return true;
        }
        if !self.check_btn_font() {
            return false;
        }
        if !self.check_label_font() {
            return false;
        }
        if self.flags.get() & opt_flag::CAPTION != 0 && !self.create_main_caption() {
            return false;
        }
        if self.auto_fill_type.get() == fill_type::AUTO {
            self.auto_size();
        } else {
            self.get_w();
            let h = self.get_h();
            self.on_layout(0, h);
        }
        base::init(self)
    }

    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }

    /// Empty sizes become 1. If the size is unchanged, only the base set-area runs (moving the window) and the layout runs.
    /// Otherwise, with fill type 0 the height becomes the auto-fill height and the size is clamped to the min/max info. Then the base set-area runs, followed by the layout at width 0 and that height.
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        let mut w = if r <= l { 1 } else { r.wrapping_sub(l) };
        let mut h = if b <= t { 1 } else { b.wrapping_sub(t) };
        if w == self.get_w() && h == self.get_h() {
            base::set_area(self, l, t, w.wrapping_add(l), h.wrapping_add(t));
            self.on_layout(0, h);
            return;
        }
        if self.auto_fill_type.get() == fill_type::AUTO {
            self.auto_fill_height.set(h);
        }
        let mut mm = Rect::new(0, 0, 0, 0);
        if self.get_min_max_info(&mut mm) {
            let clamped_w = if w < mm.left { mm.left } else { w };
            w = if clamped_w > mm.right { mm.right } else { clamped_w };
            let clamped_h = if h < mm.top { mm.top } else { h };
            h = if clamped_h > mm.bottom { mm.bottom } else { clamped_h };
        }
        base::set_area(self, l, t, w.wrapping_add(l), h.wrapping_add(t));
        self.on_layout(0, h);
    }

    /// Sets the flag on the base window. For the enabled flag, every button's flag 2 is set to match, and the label colour is updated.
    fn set_flag(&self, mask: u32, on: bool) -> u32 {
        let r = base::set_flag(self, mask, on);
        if mask != ENABLED {
            return r;
        }
        self.enum_children(IID_IGZWINBTN, &mut |_, _, c| {
            if let Some(b) = btn::as_btn(&**c)
                && let Some(w) = WinBtnInterface::as_igz_win(b)
            {
                w.set_flag(ENABLED, on);
            }
            true
        });
        self.update_font_flags_label();
        self.update_label_color();
        r
    }

    /// The caption label is given the same text, then the base window caption is set.
    fn set_caption(&self, caption: &str) {
        if let Some(c) = self.get_child_as(CAPTION_ID, IID_IGZWINTEXT) {
            c.set_caption(caption);
        }
        base::set_caption(self, caption);
    }

    /// Draws the background image tiled over the paint area, or the fill colour when flag 4 is set.
    /// With flag 8 it draws the outline as four lines (left, top, right, bottom), each in its 16-bit colour.
    fn on_paint(&self) -> bool {
        let Some(dc) = self.win.draw_context_ref() else { return true };
        let a = self.win.area_to_draw_to();
        let bmp = self.back_bmp.borrow().clone();
        match bmp {
            Some(b) => {
                let src = b.get_buffer_area();
                dc.blt_tiled(&b, &src, &a, 0, 0);
            }
            None => {
                if self.flags.get() & opt_flag::FILL != 0 {
                    dc.set_color(self.get_fill_color_rgb());
                    dc.fill(&a);
                }
            }
        }
        if self.flags.get() & opt_flag::OUTLINE == 0 {
            return true;
        }
        let (l, t, r, b) = (a.left, a.top, a.right - 1, a.bottom - 1);
        dc.set_color(u32::from(self.outline_colors[0].get()));
        dc.line(l, t, l, b);
        dc.set_color(u32::from(self.outline_colors[1].get()));
        dc.line(l, t, r, t);
        dc.set_color(u32::from(self.outline_colors[2].get()));
        dc.line(r, t, r, b);
        dc.set_color(u32::from(self.outline_colors[3].get()));
        dc.line(l, b, r, b);
        true
    }
    /// Only in Avenue (live play): the paint is pure. Hashes everything it reads: the flags (fill, outline), the
    /// background image, the fill colour and the four edge colours (and the value, kept with them; the buttons
    /// are child windows of their own).
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use crate::controls::paint_hash;
        use std::hash::Hash;
        (self.flags.get(), self.value.get()).hash(h);
        self.outline_colors.each_ref().map(Cell::get).hash(h);
        paint_hash::buffer(self.back_bmp.borrow().as_ref(), h);
        self.get_fill_color_rgb().hash(h);
        true
    }

    /// Forwards key-down to the notification target as message 5, with the key and flags.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        vs::send_to_notification_target(self, msg::KEY_DOWN, u64::from(key), u64::from(flags), 0)
    }

    /// Forwards key-up to the notification target as message 6, with the key and flags.
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        vs::send_to_notification_target(self, msg::KEY_UP, u64::from(key), u64::from(flags), 0)
    }

    /// Code 678582774 (a button was activated) sets the value to `param` via `SetValue` and returns true. Any other code returns false.
    fn on_command(&self, code: u32, value: u64) -> bool {
        if code != NOTIFY_BUTTON_ACTIVATED {
            return false;
        }
        self.set_value(value.trunc::<u32>());
        true
    }
}

impl Drop for WinOptGrp {
    /// Shuts the group down, then drops the base window.
    fn drop(&mut self) {
        self.shutdown_impl();
    }
}

// ---------------------------------------------------------------------------
// WinOptGrpInterface
// ---------------------------------------------------------------------------

/// The option-group interface (IID -1590465344), listed in the order of its methods.
pub trait WinOptGrpInterface: WinInterface {
    /// Returns the base window interface (`as_igzwin`).
    fn as_igzwin(&self) -> &dyn WinInterface;
    /// Returns whether the flags in the mask are set: `(flags & mask) != 0`.
    fn get_opt_grp_flag(&self, mask: u32) -> bool;
    /// Sets an option-group flag by calling `set_opt_grp_flag` with true.
    fn set_opt_grp_flag(&self, mask: u32, on: bool) -> bool;
    /// Sets the gutters from two 8-bit values.
    fn set_gutters(&self, x: u8, y: u8) -> bool;
    /// Gets the gutters as a pair of signed integers.
    fn get_gutters(&self) -> (i32, i32);
    /// Sets the label font (`set_label_font`).
    fn set_label_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool;
    /// Sets the button font (`set_btn_font`).
    fn set_btn_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool;
    /// Sets the font colour at an index (`set_font_color`), taking an index and an unsigned colour.
    fn set_font_color(&self, index: u32, color: u32) -> bool;
    /// Gets the font colour for an index (`get_font_color`).
    fn get_font_color(&self, index: u32) -> Option<u32>;
    /// Clears the font colour for an index (`clear_font_color`).
    fn clear_font_color(&self, index: u32) -> bool;
    /// Gets the value (`get_value`).
    fn get_value(&self) -> u32;
    /// Sets the value (`set_value`).
    fn set_value(&self, id: u32) -> bool;
    /// Adds an option button (`opt_btn_add`): an ID, a string, an unused unsigned value,
    /// an image buffer, and a rectangle.
    fn opt_btn_add(
        &self,
        id: u32,
        caption: &str,
        unused: u32,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
    ) -> bool;
    /// Deletes an option button by ID (`opt_btn_delete`).
    fn opt_btn_delete(&self, id: u32) -> bool;
    /// Moves an option button to a position (`opt_btn_move_to`).
    fn opt_btn_move_to(&self, id: u32, x: i32, y: i32) -> bool;
    /// Resizes an option button (`opt_btn_size`).
    fn opt_btn_size(&self, id: u32, w: i32, h: i32) -> bool;
    /// Gets the option button with this ID (`get_opt_btn`), looked up as a child window
    /// of the button type.
    fn get_opt_btn(&self, id: u32) -> Option<WinRef>;
    /// Sets the background image (`set_back_bmp`).
    fn set_back_bmp(&self, image: Option<Rc<dyn BufferInterface>>) -> bool;
    /// Sets the outline colours for the left, top, right and bottom edges (`set_outline_colors`),
    /// as native values.
    fn set_outline_colors(&self, left: u32, top: u32, right: u32, bottom: u32) -> bool;
    /// Gets the outline colours for the left, top, right and bottom edges (`get_outline_colors`),
    /// as four unsigned values.
    fn get_outline_colors(&self) -> (u32, u32, u32, u32);
    /// Sets the button CLSID.
    fn set_btn_clsid(&self, clsid: u32) -> bool;
    /// Returns whether the group sizes itself automatically.
    fn auto_size(&self) -> bool;
    /// Lays out the width. Returns 0.
    fn layout_w(&self, w: i32) -> i32;
    /// Lays out the height. Returns 0.
    fn layout_h(&self, h: i32) -> i32;
    /// Fills the rectangle with the minimum and maximum sizes,
    /// as `{minW, minH, maxW, maxH}`.
    fn get_min_max_info(&self, rect: &mut Rect) -> bool;
    /// Sets the auto-fill type and height.
    fn set_auto_fill_type(&self, fill: i32, height: i32);
    /// Returns the auto-fill type and height.
    fn get_auto_fill_type(&self) -> (i32, i32);
}
framework::interface_id!(dyn WinOptGrpInterface = IID_IGZWINOPTGRP);

impl WinOptGrpInterface for WinOptGrp {
    /// Returns the group as an `WinInterface` interface.
    fn as_igzwin(&self) -> &dyn WinInterface {
        self
    }

    fn get_opt_grp_flag(&self, mask: u32) -> bool {
        self.flags.get() & mask != 0
    }

    fn set_opt_grp_flag(&self, mask: u32, on: bool) -> bool {
        self.set_opt_grp_flag_impl(mask, on);
        true
    }

    /// Stores the gutters, then auto-sizes the group.
    fn set_gutters(&self, x: u8, y: u8) -> bool {
        self.gutter_x.set(x);
        self.gutter_y.set(y);
        self.auto_size();
        true
    }

    fn get_gutters(&self) -> (i32, i32) {
        (i32::from(self.gutter_x.get()), i32::from(self.gutter_y.get()))
    }

    /// Takes a reference to the new font and releases the old one. With a caption, the label gets the font and is fitted to its text (both flags false). Then the label flags and colour are updated.
    fn set_label_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool {
        let old = std::mem::replace(&mut *self.label_font.borrow_mut(), font.clone());
        drop(old);
        if self.flags.get() & opt_flag::CAPTION != 0
            && let Some(c) = self.get_child_as(CAPTION_ID, IID_IGZWINTEXT)
            && let Some(t) = text::query_text(&*c)
        {
            t.set_font(font);
            t.fit_window_to_text(false, false);
        }
        self.update_font_flags_label();
        self.update_label_color();
        true
    }

    /// Takes a reference to the new font and releases the old one. Every button gets the font, then the button flags are updated.
    /// Then the group and its parents are invalidated, and the button colours are reapplied.
    fn set_btn_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool {
        let old = std::mem::replace(&mut *self.btn_font.borrow_mut(), font.clone());
        drop(old);
        self.enum_children(IID_IGZWINBTN, &mut |_, _, c| {
            if let Some(b) = btn::as_btn(&**c) {
                WinBtnInterface::set_font(b, font.clone());
            }
            true
        });
        self.update_font_flags_button();
        self.invalidate_self_and_parents();
        let colors = &self.font_colors;
        self.enum_children(IID_IGZWINBTN, &mut |p, _, c| enumfunc_btncolors(p, c, colors));
        true
    }

    /// Stores the colour first. Indices above 4 are not stored.
    /// For indices 2 to 4, the button flags are updated, the group is repainted, the button colours are reapplied, and it returns true. For indices 0 and 1, the label flags and colour are updated and it returns true. Otherwise it returns false.
    fn set_font_color(&self, index: u32, color: u32) -> bool {
        if let Some(c) = self.font_colors.get(index as usize) {
            c.set(color);
        }
        if index.wrapping_sub(2) < 3 {
            self.update_font_flags_button();
            self.invalidate_self_and_parents();
            let colors = &self.font_colors;
            self.enum_children(IID_IGZWINBTN, &mut |p, _, c| enumfunc_btncolors(p, c, colors));
            return true;
        }
        if index <= 1 {
            self.update_font_flags_label();
            self.update_label_color();
            return true;
        }
        false
    }

    fn get_font_color(&self, index: u32) -> Option<u32> {
        if index > 4 {
            return None;
        }
        let c = self.font_colors[index as usize].get();
        if c == COLOR_UNSET { None } else { Some(c) }
    }

    /// Resets the colour to the font's own colour: the button font for indices 2 to 4, the label font for indices 0 and 1, applied via `set_font_color`. Returns false if that font is missing or the index is not one of these.
    fn clear_font_color(&self, index: u32) -> bool {
        let font = if index.wrapping_sub(2) < 3 {
            self.btn_font.borrow().clone()
        } else if index <= 1 {
            self.label_font.borrow().clone()
        } else {
            return false;
        };
        let Some(font) = font else { return false };
        let fc = font.get_font_color();
        self.set_font_color(index, fc);
        true
    }

    fn get_value(&self) -> u32 {
        self.value.get()
    }

    /// Turns off the current value's button. Returns false if `id` is not a button.
    /// Otherwise sets the value to `id`, turns its button on, and posts `{3, 0x88710F1C, group ID, value}` to the notification target.
    fn set_value(&self, id: u32) -> bool {
        if let Some(w) = self.get_child_as(self.value.get(), IID_IGZWINBTN)
            && let Some(b) = btn::as_btn(&*w)
        {
            WinBtnInterface::set_btn_flag(b, btn::btn_flag::ON, false);
        }
        let Some(w) = self.get_child_as(id, IID_IGZWINBTN) else { return false };
        self.value.set(id);
        if let Some(b) = btn::as_btn(&*w) {
            WinBtnInterface::set_btn_flag(b, btn::btn_flag::ON, true);
        }
        let gid = u64::from(self.get_id());
        self.post_msg_to_notification_target(
            msg::COMMAND,
            u64::from(NOTIFY_VALUE_CHANGED),
            gid,
            u64::from(self.value.get()),
        );
        true
    }

    /// Returns false for ID 0, an ID already in use, or when there is no button font, no control manager, or no button.
    /// The new button is created as a control with ID -1466548661. When there is an image it gets a style with the image and rect, and it gets its ID, caption, the button font, and button flag 4 taken from group flag 2. It is then added as a child, the button colours are applied and the layout runs. The third argument is not used.
    fn opt_btn_add(
        &self,
        id: u32,
        caption: &str,
        _unused: u32,
        image: Option<Rc<dyn BufferInterface>>,
        image_rect: Option<&Rect>,
    ) -> bool {
        if id == 0 {
            return false;
        }
        if self.get_child_window_from_id(id).is_some() {
            return false;
        }
        if !self.check_btn_font() {
            return false;
        }
        let Some(wcm) = services::wcm() else { return false };
        let Some(w) = wcm.create_ctrl(CTRL_TYPE_BUTTON, IID_IGZWINBTN) else { return false };
        let Some(b) = btn::as_btn(&*w) else { return false };
        if image.is_some() {
            WinBtnInterface::set_style(b, btn::style::RADIO_CHECK, image, image_rect);
        }
        WinBtnInterface::iface_set_id(b, id);
        WinBtnInterface::iface_set_caption(b, caption);
        WinBtnInterface::set_font(b, self.btn_font.borrow().clone());
        WinBtnInterface::set_btn_flag(
            b,
            btn::btn_flag::CAPTION,
            (self.flags.get() & opt_flag::BUTTON_CAPTIONS) >> 1 != 0,
        );
        let ok = self.child_add(&w);
        self.invalidate_self_and_parents();
        let colors = &self.font_colors;
        self.enum_children(IID_IGZWINBTN, &mut |p, _, c| enumfunc_btncolors(p, c, colors));
        self.get_w();
        let h = self.get_h();
        self.on_layout(0, h);
        self.invalidate_self_and_parents();
        ok
    }

    /// Returns false unless the child is a valid window. Removes the child. If it was the current value, the value is reset to 0. Then invalidates all parent windows.
    fn opt_btn_delete(&self, id: u32) -> bool {
        let w = self.get_child_window_from_id(id);
        let valid = self.win.wm().is_some_and(|m| m.is_window_valid(w.as_ref()));
        let Some(w) = w.filter(|_| valid) else { return false };
        self.child_delete(&w);
        if self.value.get() == id {
            self.value.set(0);
        }
        base::invalidate_all_parents(self);
        true
    }

    /// Moves the button with this ID to the given position, if it is a valid child.
    fn opt_btn_move_to(&self, id: u32, x: i32, y: i32) -> bool {
        let w = self.get_child_window_from_id(id);
        let valid = self.win.wm().is_some_and(|m| m.is_window_valid(w.as_ref()));
        let Some(w) = w.filter(|_| valid) else { return false };
        w.win_move_to(x, y);
        true
    }

    /// Resizes the button with this ID to the given width and height, if it is a valid child.
    fn opt_btn_size(&self, id: u32, w: i32, h: i32) -> bool {
        let c = self.get_child_window_from_id(id);
        let valid = self.win.wm().is_some_and(|m| m.is_window_valid(c.as_ref()));
        let Some(c) = c.filter(|_| valid) else { return false };
        c.set_size(w, h);
        true
    }

    fn get_opt_btn(&self, id: u32) -> Option<WinRef> {
        self.get_child_as(id, IID_IGZWINBTN)
    }

    /// Swaps the background image: takes a reference to the new image and releases the old one. Does not repaint.
    fn set_back_bmp(&self, image: Option<Rc<dyn BufferInterface>>) -> bool {
        let old = std::mem::replace(&mut *self.back_bmp.borrow_mut(), image);
        drop(old);
        true
    }

    /// Stores each colour as packed 16-bit RGB, converted from native format, then invalidates this control and its parents.
    fn set_outline_colors(&self, left: u32, top: u32, right: u32, bottom: u32) -> bool {
        for (cell, c) in self.outline_colors.iter().zip([left, top, right, bottom]) {
            let packed = self.convert_native_to_packed_rgb(c);
            cell.set(packed.trunc::<u16>());
        }
        self.invalidate_self_and_parents();
        true
    }

    /// Returns the outline colours, converting the stored 16-bit packed RGB values back to native format.
    fn get_outline_colors(&self) -> (u32, u32, u32, u32) {
        let c = |i: usize| self.convert_packed_rgb_to_native(u32::from(self.outline_colors[i].get()));
        (c(0), c(1), c(2), c(3))
    }

    fn set_btn_clsid(&self, clsid: u32) -> bool {
        self.btn_clsid.set(clsid);
        true
    }

    /// Sets the group's size to its minimum width and height from the min/max info.
    fn auto_size(&self) -> bool {
        let mut r = Rect::new(0, 0, 0, 0);
        if !self.get_min_max_info(&mut r) {
            return true;
        }
        self.set_size(r.left, r.top);
        true
    }

    fn layout_w(&self, _w: i32) -> i32 {
        0
    }

    fn layout_h(&self, _h: i32) -> i32 {
        0
    }

    /// Returns the auto-fill min/max bounds for fill type 0, and the manual bounds for any other type. Always returns true.
    fn get_min_max_info(&self, rect: &mut Rect) -> bool {
        if self.auto_fill_type.get() == fill_type::AUTO {
            self.get_min_max_info_auto(rect);
            return true;
        }
        self.get_min_max_info_manual(rect);
        true
    }

    /// Stores the fill type and the height, with the height clamped to at least 1.
    fn set_auto_fill_type(&self, fill: i32, height: i32) {
        self.auto_fill_type.set(fill);
        self.auto_fill_height.set(if height > 0 { height } else { 1 });
    }

    fn get_auto_fill_type(&self) -> (i32, i32) {
        (self.auto_fill_type.get(), self.auto_fill_height.get())
    }
}

/// The concrete [`WinOptGrp`] behind a window, when the window is one.
pub fn as_opt_grp(w: &dyn WinInterface) -> Option<&WinOptGrp> {
    crate::win_class_as!(w, OptGrp)
}

// Registered through `add_cls`, whose function-pointer type returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create() -> Option<WinObject> {
    Some(WinObject::Win(WinOptGrp::new()))
}

/// Registers the option group class, with its class ID and creation function, for the script interpreter.
pub fn register() {
    com::add_cls(CLSID_GZWIN_OPT_GRP, create);
    script_props::register_interpreter(IID_IGZWINOPTGRP, interpret_properties);
}

/// Creates an option group. Reuses the registered class object if one exists, otherwise constructs a new group.
/// Sets the ID and caption. If a rect is given, sets the area using its left, right, top and bottom values in that argument order.
/// Sets flag 1 on, flag 4 off and flag 8 on.
/// Sets the outline colours from default colours; the first default colour is used for two of the sides.
/// Sets the auto-fill type to 0 and the height to the rect's height, or 128 when there is no rect.
pub fn create_opt_grp(mgr: &WinCtrlMgr, id: u32, caption: &str, rect: Option<&Rect>) -> Option<WinRef> {
    let w =
        com::get_class_object(CLSID_GZWIN_OPT_GRP, IID_IGZWINOPTGRP).and_then(|o| o.as_win()).unwrap_or_else(|| {
            let n: WinRef = WinOptGrp::new();
            n
        });
    let og = as_opt_grp(&*w)?;
    let og: &dyn WinOptGrpInterface = og;
    let iw = og.as_igzwin();
    iw.set_id(id);
    iw.set_caption(caption);
    if let Some(r) = rect {
        iw.set_area(r.left, r.right, r.top, r.bottom);
    }
    og.set_opt_grp_flag(opt_flag::CAPTION, true);
    og.set_opt_grp_flag(opt_flag::FILL, false);
    og.set_opt_grp_flag(opt_flag::OUTLINE, true);
    let dark = mgr.default_color(COLOR_OUTLINE_DARK);
    let dark2 = mgr.default_color(COLOR_OUTLINE_DARK);
    let light = mgr.default_color(COLOR_OUTLINE_LIGHT);
    let dark3 = mgr.default_color(COLOR_OUTLINE_DARK);
    og.set_outline_colors(dark, dark2, light, dark3);
    og.set_auto_fill_type(fill_type::AUTO, rect.map_or(128, |r| r.bottom - r.top));
    Some(w)
}

/// `CreateOptGrp`: `DefaultColor(0xA8963FAD)` (left, top, bottom outline).
pub const COLOR_OUTLINE_DARK: i32 = -1466548307;
/// `CreateOptGrp`: `DefaultColor(0x08963FAF)` (right outline).
pub const COLOR_OUTLINE_LIGHT: i32 = 144064431;

/// Script property IDs `InterpretPropertiesWinOptGrp` reads.
pub mod props {
    /// 3853 (string, repeatable, post pass):
    /// `"id:caption:n:{group,instance}:(l,t,r,b)"`, `OptBtnAdd`.
    pub const BUTTON: u32 = 3853;
    /// 3857 (string, post pass): `"id:(x,y)"`, `OptBtnMoveTo`.
    pub const BUTTON_POSITION: u32 = 3857;
    /// 3858 (string, post pass): `"id:(w,h)"`, `OptBtnSize`.
    pub const BUTTON_SIZE: u32 = 3858;
    /// 1281 (uint32, post pass): `SetValue`.
    pub const VALUE: u32 = 1281;
    /// 772 (any, post pass): auto size ([`PARAM_AUTO_SIZE`] = true, `AutoSize`).
    pub const AUTO_SIZE: u32 = 772;
    /// 3840 / 3841 / 3842 / 61465 (uint32 1 = on): option-group flags 1 / 2 / 4 / 8.
    pub const SHOW_CAPTION: u32 = 3840;
    pub const BUTTON_CAPTIONS: u32 = 3841;
    pub const FILL: u32 = 3842;
    pub const OUTLINE: u32 = 61465;
    /// 61444 (coords): `SetGutters` (low bytes).
    pub const GUTTERS: u32 = 61444;
    /// 3843 / 3844: label / button font, a system font ID or a name.
    pub const LABEL_FONT: u32 = 3843;
    pub const BUTTON_FONT: u32 = 3844;
    /// 3845 .. 3849 (colour "(r,g,b)"): `SetFontColor` 0 .. 4.
    pub const COLOR_LABEL: u32 = 3845;
    pub const COLOR_LABEL_DISABLED: u32 = 3846;
    pub const COLOR_BUTTON: u32 = 3847;
    pub const COLOR_BUTTON_HIGHLIGHT: u32 = 3848;
    pub const COLOR_BUTTON_DISABLED: u32 = 3849;
    /// 3850 (string "{group,instance}"): the caption from an `LText` resource;
    /// the key is kept in [`PARAM_CAPTION_KEY`].
    pub const CAPTION_KEY: u32 = 3850;
    /// 3851 (string "{group,instance}"): `SetBackBMP`.
    pub const BACK_IMAGE: u32 = 3851;
    /// 1035 (string, four "(r,g,b)"): `SetOutlineColors`.
    pub const OUTLINE_COLORS: u32 = 1035;
    /// 3852 (uint32): 3854 = automatic fill with the height of 3856, any
    /// other value manual.
    pub const FILL_TYPE: u32 = 3852;
    pub const FILL_TYPE_AUTO: u32 = 3854;
    pub const FILL_HEIGHT: u32 = 3856;
    /// SetParam(1246426284, VariantValue(&{group, instance}, 8, 0x8000)).
    pub const PARAM_CAPTION_KEY: u32 = 1246426284;
    /// SetParam(-623931492, VariantValue(bool)): whether 772 was given.
    // const initialiser: `as` is the only conversion available in a const context
    #[allow(clippy::cast_sign_loss)]
    pub const PARAM_AUTO_SIZE: u32 = (-623931492i32) as u32;
}

/// Converts an RGB colour to the native value using the graphics system.
fn gs_native(r: u8, g: u8, b: u8) -> u32 {
    services::gs().map_or(0, |gs| gs.convert_rgb_value_to_native(r, g, b))
}

/// Splits off the text before the first delimiter and removes it from `s`, together with the delimiter.
/// If there is no delimiter, returns an empty token and leaves `s` unchanged.
fn split_token(s: &mut String, delim: &str) -> String {
    match s.find(delim) {
        Some(pos) => {
            let token = s[..pos].to_string();
            s.replace_range(..pos + delim.len(), "");
            token
        }
        None => String::new(),
    }
}

/// `sscanf(s, "%d", &v)`: `v` is only written when the conversion succeeds.
fn scan_d(s: &str, v: &mut i32) {
    if let Some(&x) = scan_format_ints(s, "%d").first() {
        *v = x;
    }
}

/// Applies script properties to an option group in two passes.
/// The pre pass sets flags, gutters, fonts, colours, caption, background image, outline colours and fill type.
/// The post pass adds the buttons, moves and sizes them, sets the value, and records or applies the auto size.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(og) = as_opt_grp(&**win) else { return };
    let og: &dyn WinOptGrpInterface = og;
    if !pre {
        // The id, the unused number and the image key survive from one
        // 3853 entry to the next when a conversion fails (stack slots; the
        // first two start uninitialised, 0 here; the key starts at 0).
        let mut id: i32 = 0;
        let mut number: i32 = 0;
        let (mut group, mut instance): (u32, u32) = (0, 0);
        for (pid, v) in params {
            if *pid != props::BUTTON {
                continue;
            }
            let Some(VariantValue::String(value)) = v else { continue };
            let mut s = value.clone();
            let tok = split_token(&mut s, ":");
            scan_d(&tok, &mut id);
            let caption = split_token(&mut s, ":");
            let tok = split_token(&mut s, ":");
            scan_d(&tok, &mut number);
            let tok = split_token(&mut s, ":");
            let (n, g, i) = vs::scan_hex_pair(&tok);
            if n >= 1 {
                group = g;
            }
            if n >= 2 {
                instance = i;
            }
            let image = if n == 2 { vs::load_buffer(group, instance) } else { None };
            let mut rect = Rect::new(0, 0, 1, 1);
            let r = scan_format_ints(&s, "(%d,%d,%d,%d)");
            if r.len() == 4 {
                rect = Rect::new(r[0], r[1], r[2], r[3]);
            }
            og.opt_btn_add(id.cast_unsigned(), &caption, number.cast_unsigned(), image, Some(&rect));
            if let Some(b) = og.get_opt_btn(id.cast_unsigned()) {
                script_props::set_gzwin_image(&b, group, instance, 0);
            }
        }
        for (pid, v) in params {
            let Some(VariantValue::String(value)) = v else { continue };
            if *pid == props::BUTTON_POSITION || *pid == props::BUTTON_SIZE {
                let mut s = value.clone();
                let tok = split_token(&mut s, ":");
                scan_d(&tok, &mut id);
                let p = scan_format_ints(&s, "(%d,%d)");
                if p.len() >= 2 {
                    if *pid == props::BUTTON_POSITION {
                        og.opt_btn_move_to(id.cast_unsigned(), p[0], p[1]);
                    } else {
                        og.opt_btn_size(id.cast_unsigned(), p[0], p[1]);
                    }
                }
            }
        }
        if let Some(v) = script_props::get_property_u32(params, props::VALUE) {
            og.set_value(v);
        }
        if params.iter().any(|(pid, _)| *pid == props::AUTO_SIZE) {
            win.set_param(props::PARAM_AUTO_SIZE, Some(crate::rz::variant(VariantValue::Bool(true))));
            og.auto_size();
            return;
        }
        win.set_param(props::PARAM_AUTO_SIZE, Some(crate::rz::variant(VariantValue::Bool(false))));
        return;
    }
    for (prop, flag) in [
        (props::SHOW_CAPTION, opt_flag::CAPTION),
        (props::BUTTON_CAPTIONS, opt_flag::BUTTON_CAPTIONS),
        (props::FILL, opt_flag::FILL),
        (props::OUTLINE, opt_flag::OUTLINE),
    ] {
        if let Some(v) = script_props::get_property_u32(params, prop) {
            og.set_opt_grp_flag(flag, v == 1);
        }
    }
    if let Some((x, y)) = script_props::get_property_coords(params, props::GUTTERS) {
        og.set_gutters(x.trunc::<u8>(), y.trunc::<u8>());
    }
    for (prop, which) in [(props::LABEL_FONT, 0u32), (props::BUTTON_FONT, 1)] {
        match script_props::get_property_u32(params, prop) {
            Some(fid) => {
                let font = services::wcm().and_then(|m| m.system_font(fid.cast_signed()));
                if which == 0 {
                    og.set_label_font(font);
                } else {
                    og.set_btn_font(font);
                }
                script_props::set_gzwin_font_id(win, fid, which);
            }
            None => {
                if let Some(name) = script_props::get_property_string(params, prop) {
                    script_props::set_gzwin_font_name(win, name, which);
                }
            }
        }
    }
    let colors = [
        props::COLOR_LABEL,
        props::COLOR_LABEL_DISABLED,
        props::COLOR_BUTTON,
        props::COLOR_BUTTON_HIGHLIGHT,
        props::COLOR_BUTTON_DISABLED,
    ];
    for (idx, prop) in colors.into_iter().enumerate() {
        if let Some((r, g, b)) = script_props::get_property_color(params, prop) {
            og.set_font_color(idx.trunc::<u32>(), gs_native(r, g, b));
        }
    }
    if let Some(s) = script_props::get_property_string(params, props::CAPTION_KEY) {
        // The sscanf count is not checked; unconverted values are
        // uninitialised in the original (0 here).
        let (_, g, i) = vs::scan_hex_pair(s);
        if let Some(text) = script_props::load_string_a(g, i) {
            og.as_igzwin().set_caption(&text);
        }
        win.set_param(props::PARAM_CAPTION_KEY, Some(crate::rz::variant(script_props::void_bytes(&[g, i]))));
    }
    if let Some(s) = script_props::get_property_string(params, props::BACK_IMAGE) {
        let (n, g, i) = vs::scan_hex_pair(s);
        if n == 2 {
            if let Some(b) = vs::load_buffer(g, i) {
                og.set_back_bmp(Some(b));
            }
            script_props::set_gzwin_image(win, g, i, 0);
        }
    }
    if let Some(s) = script_props::get_property_string(params, props::OUTLINE_COLORS) {
        let v = scan_format_ints(s, "(%d,%d,%d)(%d,%d,%d)(%d,%d,%d)(%d,%d,%d)");
        if v.len() == 12 {
            let c = |k: usize| gs_native(v[k].trunc::<u8>(), v[k + 1].trunc::<u8>(), v[k + 2].trunc::<u8>());
            let (c1, c2, c3, c4) = (c(0), c(3), c(6), c(9));
            og.set_outline_colors(c1, c2, c3, c4);
        }
    }
    if let Some(t) = script_props::get_property_u32(params, props::FILL_TYPE) {
        if t == props::FILL_TYPE_AUTO {
            if let Some(h) = script_props::get_property_u32(params, props::FILL_HEIGHT) {
                og.set_auto_fill_type(fill_type::AUTO, h.cast_signed());
            }
        } else {
            og.set_auto_fill_type(fill_type::MANUAL, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_token_like_cr_string() {
        let mut s = "12:Caption:0:{1,2}:(0,0,10,10)".to_string();
        assert_eq!(split_token(&mut s, ":"), "12");
        assert_eq!(split_token(&mut s, ":"), "Caption");
        assert_eq!(split_token(&mut s, ":"), "0");
        assert_eq!(split_token(&mut s, ":"), "{1,2}");
        assert_eq!(s, "(0,0,10,10)");
        // No delimiter left: an empty token, the string unchanged.
        assert_eq!(split_token(&mut s, ":"), "");
        assert_eq!(s, "(0,0,10,10)");
    }
}
