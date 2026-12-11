//! A numeric spinner control with an up and a down button. Type 0 is the buttons alone, type 1 a text field with the buttons on the right, type 2 the buttons on the left. With flag 0x1000 the caption shows the value (`%d`, or the language utility's number or money string with 0x2000 or 0x4000).
//! Holding a button repeats: after 400 ms, then 50 ms faster each time down to 50 ms. The repeat is driven from the paint handler. The mouse is captured while it is over a button, not on the press.
//! Value changes are sent as message type 1747482313 (not a command): `{1747482313, GetID(), value, 0}`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::math::Rect;

use super::value_support::{self as vs, Timer, timer_units};
use crate::com::{self, WinObject};
use crate::ctrl_mgr::sys;
use crate::draw::{BufferInterface, FontInterface};
use crate::flags::ENABLED;
use crate::ids;
use crate::message::{msg, vk};
use crate::script_props::{self, ScriptParam};
use crate::services;
use crate::types::Color;
use crate::win::{self, WinInterface, WinRef, Window};
use framework::cast::*;

/// Class ID 1630331076 under which spinners are registered and created.
pub const CLSID_GZWIN_SPINNER: u32 = ids::CLSID_GZWIN_SPINNER;
/// Interface ID 1630331075 answers with the spinner interface.
pub const IID_IGZWINSPINNER: u32 = ids::IID_IGZWINSPINNER;

/// Message type sent to the notification target when the value changes: `{1747482313, GetID(), value as i64, 0}`.
pub const MSG_VALUE_CHANGED: u32 = 0x6828_76C9;
/// A font / outline colour slot that was never set.
pub const COLOR_UNSET: u32 = 0xDEAD_BEEF;
/// WinSpinner ctor: the system font of the text (`SetFontStyle`).
pub const DEFAULT_FONT_STYLE: u32 = sys::FONT_DEFAULT as u32;
/// System bitmap used for the buttons.
pub const BMP_BUTTONS: i32 = 0x6896_3ED6;
/// `Paint` / mouse handlers: the first repeat delay.
pub const REPEAT_START_MS: u32 = 400;
/// `Paint`: each repeat shortens the delay by this much while it is above 50.
pub const REPEAT_STEP_MS: u32 = 50;
/// `DrawTextParagraph` colour and flags the text uses (0x8000000 as colour
/// means "the font's colour").
pub const TEXT_DEFAULT_COLOR: u32 = 0x0800_0000;
pub const TEXT_FLAGS: u32 = 0x0800_0000;

pub mod spinner_type {
    /// Buttons only.
    pub const BUTTONS: u32 = 0;
    /// Text with the buttons on the right.
    pub const BUTTONS_RIGHT: u32 = 1;
    /// Text with the buttons on the left.
    pub const BUTTONS_LEFT: u32 = 2;
}

/// Spinner flag bits.
pub mod flag {
    /// Draw the outline (colours f1e0..f1ec).
    pub const OUTLINE: u32 = 0x1;
    /// Fill the text area with the fill colour.
    pub const FILL: u32 = 0x2;
    /// The caption shows the value (ctor default).
    pub const CAPTION_FROM_VALUE: u32 = 0x1000;
    /// Format the value as a number string using the language utility.
    pub const NUMBER_FORMAT: u32 = 0x2000;
    /// Format the value as a money string using the language utility.
    pub const MONEY_FORMAT: u32 = 0x4000;
    /// The button cells come from the button image area, not the whole image.
    pub const IMAGE_AREA: u32 = 0x8000;
}

pub mod mouse_pos {
    pub const NONE: i32 = 0;
    /// The upper button (increments).
    pub const UP: i32 = 1;
    /// The lower button (decrements).
    pub const DOWN: i32 = 2;
}

pub mod font_color {
    pub const NORMAL: u32 = 0;
    pub const HIGHLIGHT: u32 = 1;
    pub const DISABLED: u32 = 2;
}

/// The WinSpinner data.
pub struct WinSpinner {
    /// Plain-data state, behind one short-lived borrow.
    st: RefCell<SpinnerState>,
    pub win: Window,
    /// Timer in milliseconds that drives the auto-repeat.
    repeat_timer: Timer,
    font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// Button image (4 columns: disabled, normal, pressed, hover;
    /// 2 rows: up, down)
    button_image: RefCell<Option<Rc<dyn BufferInterface>>>,
}

/// Plain-data state of [`WinSpinner`]: scalar fields kept in one `Send + Sync` value behind a single `RefCell`.
struct SpinnerState {
    /// Spinner flag bits. Starts as 0x1000 when the spinner is constructed.
    flags: u32,
    /// Kind of spinner. Starts as 0.
    spinner_type: u32,
    /// Wait before auto-repeat begins. Starts at 400.
    repeat_delay: u32,
    /// Mouse position where the press began.
    down_pos: i32,
    /// Mouse position under the cursor.
    over_pos: i32,
    minimum: i32,
    maximum: i32,
    value: i32,
    /// Starts at 1.
    step: i32,
    /// System font ID. Starts as 1754676300.
    font_style: u32,
    /// Font height.
    font_height: i16,
    /// Text alignment. Starts as 2.
    text_alignment: u8,
    /// Font colours, one per colour slot, packed. Not set when constructed.
    font_colors: [u32; 3],
    /// Button image area (used with flag 0x8000).
    button_image_area: Rect,
    /// Origin of the button cells in the image: x and y.
    image_x: u16,
    image_y: u16,
    /// Button width.
    button_w: i32,
    /// Button height.
    button_h: i32,
    /// Horizontal gutter. Starts at 4.
    gutter_h: u8,
    /// Vertical gutter. Starts at 1.
    gutter_v: u8,
    /// Outline colours for the left, top, right and bottom edges, packed. Starts at 0.
    outline_colors: [u32; 4],
    /// Largest button width. Starts at 16.
    max_button: u16,
    /// Smallest button size. Starts at 8.
    min_button: u16,
    /// Colour of the flat buttons. No code writes it (the original reads uninitialised memory);
    /// 0 here.
    button_color: u32,
}

impl SpinnerState {
    fn new() -> Self {
        Self {
            flags: flag::CAPTION_FROM_VALUE,
            spinner_type: spinner_type::BUTTONS,
            repeat_delay: REPEAT_START_MS,
            down_pos: mouse_pos::NONE,
            over_pos: mouse_pos::NONE,
            minimum: 0,
            maximum: 0,
            value: 0,
            step: 1,
            font_style: DEFAULT_FONT_STYLE,
            font_height: 0,
            text_alignment: 2,
            font_colors: [COLOR_UNSET; 3],
            button_image_area: Rect::new(0, 0, 0, 0),
            image_x: 0,
            image_y: 0,
            button_w: 0,
            button_h: 0,
            gutter_h: 4,
            gutter_v: 1,
            outline_colors: [0; 4],
            max_button: 16,
            min_button: 8,
            button_color: 0,
        }
    }
}

impl WinSpinner {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&SpinnerState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Updates plain state through a short-lived exclusive borrow.
    fn upd<R>(&self, f: impl FnOnce(&mut SpinnerState) -> R) -> R {
        f(&mut self.st.borrow_mut())
    }

    /// Stores a value computed beforehand, so no call runs while the state is borrowed.
    fn upd_with<T>(&self, v: T, f: impl FnOnce(&mut SpinnerState, T)) {
        f(&mut self.st.borrow_mut(), v);
    }
}

impl WinSpinner {
    /// Constructs a spinner with no area set. The font colours end up unset, because the second colour fill overwrites the first.
    pub fn construct() -> WinSpinner {
        WinSpinner {
            win: Window::new(),
            st: RefCell::new(SpinnerState::new()),
            repeat_timer: Timer::new(timer_units::MILLISECONDS),
            font: RefCell::new(None),
            button_image: RefCell::new(None),
        }
    }

    /// Allocates a new spinner and returns it shared.
    pub fn new() -> Rc<WinSpinner> {
        win::finish_new(Self::construct())
    }

    /// The pressed and hovered positions (`down_pos`, `over_pos`).
    pub fn mouse_positions(&self) -> (i32, i32) {
        (self.rd(|s| s.down_pos), self.rd(|s| s.over_pos))
    }

    /// The current auto-repeat delay (`repeat_delay`).
    pub fn repeat_delay(&self) -> u32 {
        self.rd(|s| s.repeat_delay)
    }

    /// Button width and height (`button_w`, `button_h`).
    pub fn button_size(&self) -> (i32, i32) {
        (self.rd(|s| s.button_w), self.rd(|s| s.button_h))
    }

    /// The flat button colour (`button_color`), which the original never sets.
    pub fn set_button_color_raw(&self, c: u32) {
        self.upd_with(c, |s, v| s.button_color = v);
    }

    fn reapply_area(&self) {
        let a = self.get_area();
        self.set_area(a.left, a.top, a.right, a.bottom);
    }

    /// With flag 0x1000 the caption becomes the value: a money string with 0x4000, a number string with 0x2000 when a language utility exists, or `%d` otherwise. Always invalidates self and parents.
    pub fn set_caption_from_value(&self) -> bool {
        let f = self.rd(|s| s.flags);
        if f & flag::CAPTION_FROM_VALUE != 0 {
            let v = self.rd(|s| s.value);
            let mut done = false;
            if f & flag::NUMBER_FORMAT != 0 {
                if let Some(u) = vs::language_utility() {
                    let mut s = self.get_caption();
                    u.make_number_string(i64::from(v), &mut s);
                    self.set_caption(&s);
                    done = true;
                }
            } else if f & flag::MONEY_FORMAT != 0
                && let Some(u) = vs::language_utility()
            {
                let mut s = self.get_caption();
                u.make_money_string(i64::from(v), &mut s, None);
                self.set_caption(&s);
                done = true;
            }
            if !done {
                self.set_caption(&format!("{v}"));
            }
        }
        self.invalidate_self_and_parents();
        true
    }

    /// Sets the image area to a quarter of the image's width and half its height, or of the button image area when flag 0x8000 is set.
    pub fn calc_image_area(&self) {
        let img = self.button_image.borrow().clone();
        let Some(img) = img else { return };
        let r = if (self.rd(|s| s.flags).trunc::<u16>().cast_signed()) < 0 {
            self.rd(|s| s.button_image_area)
        } else {
            img.get_buffer_area()
        };
        self.upd_with((r.right - r.left) / 4, |s, v| s.button_w = v);
        self.upd_with((r.bottom - r.top) / 2, |s, v| s.button_h = v);
        self.upd_with(r.left.trunc::<u16>(), |s, v| s.image_x = v);
        self.upd_with(r.top.trunc::<u16>(), |s, v| s.image_y = v);
    }

    /// Flags 1 and 2 only repaint. 0x8000 recomputes the image area and size. 0x2000 and 0x4000 are mutually exclusive when set and refresh the caption; 0x1000 does not.
    pub fn set_spinner_flag_impl(&self, f: u32, on: bool) -> bool {
        let v = if on { self.rd(|s| s.flags) | f } else { !f & self.rd(|s| s.flags) };
        self.upd_with(v, |s, v| s.flags = v);
        if (f.cast_signed()) <= 0x3FFF {
            if f.wrapping_sub(1) < 2 {
                self.invalidate_self_and_parents();
                return true;
            }
        } else if f == flag::IMAGE_AREA {
            self.calc_image_area();
            self.reapply_area();
        }
        if f == flag::MONEY_FORMAT {
            if on {
                self.upd_with(v & !flag::NUMBER_FORMAT, |s, v| s.flags = v);
            }
        } else if f == flag::NUMBER_FORMAT {
            if on {
                self.upd_with(v & !flag::MONEY_FORMAT, |s, v| s.flags = v);
            }
        } else {
            return true;
        }
        self.set_caption_from_value();
        true
    }

    /// Reports which part is under the point. Returns false outside the control. Over a button, returns the half the window gives up (1) or down (2). The text part of types 1 and 2 reports 0.
    pub fn calc_mouse_pos(&self, out: &Cell<i32>, x: i32, y: i32) -> bool {
        let (inside, pos) = self.mouse_pos_at(x, y);
        out.set(pos);
        inside
    }

    /// The part under the point, and whether the point is inside the window.
    fn mouse_pos_at(&self, x: i32, y: i32) -> (bool, i32) {
        if !self.is_point_in_window_window_coordinates(x, y) {
            return (false, mouse_pos::NONE);
        }
        let half = self.get_h() / 2;
        let by_y = if half > y { mouse_pos::UP } else { mouse_pos::DOWN };
        let t = self.rd(|s| s.spinner_type);
        let v = if t == spinner_type::BUTTONS_RIGHT {
            if self.get_w() - self.rd(|s| s.button_w) > x { mouse_pos::NONE } else { by_y }
        } else if t != spinner_type::BUTTONS && self.rd(|s| s.button_w) < x {
            mouse_pos::NONE
        } else {
            by_y
        };
        (true, v)
    }

    /// Paints both buttons as raised flat rectangles at the x offset, using the button colour (which is never initialised). They are sunken while pressed and hovered.
    fn paint_btns_flat(&self, off: i32) {
        let Some(dc) = self.win.draw_context_ref() else { return };
        let a = self.get_area_to_draw_to();
        let l = off + a.left;
        let mut r = Rect::new(l, a.top, l + self.rd(|s| s.button_w), a.top + self.rd(|s| s.button_h));
        let up_pressed = self.rd(|s| s.down_pos) == mouse_pos::UP && self.rd(|s| s.over_pos) == mouse_pos::UP;
        vs::draw_raised_rect(&*dc, &r, self.rd(|s| s.button_color), !up_pressed);
        r.top += self.rd(|s| s.button_h);
        r.bottom = a.bottom;
        let down_pressed = self.rd(|s| s.down_pos) == mouse_pos::DOWN && self.rd(|s| s.over_pos) == mouse_pos::DOWN;
        vs::draw_raised_rect(&*dc, &r, self.rd(|s| s.button_color), !down_pressed);
    }

    /// Paints each button image centred in its half, at the x offset. Image columns: 0 disabled, 1 normal, 2 pressed under the cursor, 3 hovered.
    fn paint_btns_image(&self, off: i32) {
        let half = self.get_h() / 2;
        let enabled = self.get_flag(ENABLED);
        let Some(dc) = self.win.draw_context_ref() else { return };
        let Some(img) = self.button_image.borrow().clone() else { return };
        let a = self.get_area_to_draw_to();
        let bw = self.rd(|s| s.button_w);
        let bh = self.rd(|s| s.button_h);
        let l = off + a.left;
        let t = (half - bh) / 2 + a.top;
        let mut dst = Rect::new(l, t, l + bw, t + bh);
        let ix = i32::from(self.rd(|s| s.image_x));
        let iy = i32::from(self.rd(|s| s.image_y));
        let mut src = Rect::new(0, iy, 0, bh + iy);
        let col = |pos: i32| -> i32 {
            let down = self.rd(|s| s.down_pos);
            let over = self.rd(|s| s.over_pos);
            if down == mouse_pos::NONE {
                if over == pos { bw * 3 } else { bw }
            } else if down == pos {
                bw << u32::from(over == pos)
            } else {
                bw
            }
        };
        let up_col = if enabled { col(mouse_pos::UP) } else { 0 };
        src.left = ix + up_col;
        src.right = bw + src.left;
        dc.blt(&img, &src, &dst);
        src.top += bh;
        src.bottom += bh;
        dst.top += half;
        dst.bottom += half;
        let down_col = if enabled { col(mouse_pos::DOWN) } else { 0 };
        src.left = ix + down_col;
        src.right = bw + src.left;
        dc.blt(&img, &src, &dst);
    }

    fn text_color(&self) -> u32 {
        let idx = if !self.get_flag(ENABLED) {
            font_color::DISABLED
        } else if self.rd(|s| s.over_pos) != mouse_pos::NONE {
            font_color::HIGHLIGHT
        } else {
            font_color::NORMAL
        };
        self.rd(|s| s.font_colors[idx as usize])
    }
}

impl WinInterface for WinSpinner {
    // Interface lookups are checked in declaration order, then the base window's.
    crate::win_interface_ids! { WinSpinner { dyn WinSpinnerInterface } }
    fn spinner_set_value_face(&self) -> Option<&dyn crate::controls::utils::WinSpinnerSetValue> {
        Some(self)
    }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::Spinner(self))
    }
    crate::impl_win_plumbing!(win);

    /// Returns false for an unknown type. With a control manager: uses the button system bitmap when there is no image, and for types 1 and 2 the font style's system font (falling back to font ID 1754676300). Then ensures at least 1 x 1, sets the caption, and initialises the base window. The init flag is not checked.
    fn init(&self) -> bool {
        if self.rd(|s| s.spinner_type) > 2 {
            return false;
        }
        let wcm = services::wcm();
        if let Some(w) = wcm.as_ref()
            && self.button_image.borrow().is_none()
        {
            WinSpinnerInterface::set_image(self, w.system_bmp(BMP_BUTTONS), None);
        }
        if let Some(w) = wcm.as_ref()
            && self.font.borrow().is_none()
            && self.rd(|s| s.spinner_type) != spinner_type::BUTTONS
        {
            let f = w.system_font(self.rd(|s| s.font_style).cast_signed()).or_else(|| w.system_font(sys::FONT_DEFAULT));
            WinSpinnerInterface::set_font(self, f);
        }
        if self.get_w() <= 0 {
            self.set_w(1);
        }
        if self.get_h() <= 0 {
            self.set_h(1);
        }
        self.set_caption_from_value();
        win::base::init(self)
    }

    /// Hides the window, releases the image and font, then shuts down the base window.
    fn shutdown(&self) -> bool {
        self.hide_window();
        let img = self.button_image.borrow_mut().take();
        drop(img);
        let f = self.font.borrow_mut().take();
        drop(f);
        win::base::shutdown(self)
    }

    /// Grows the area to fit the buttons and the text, and recomputes the button size. Without an image, the button is half the height, clamped between the min and max button sizes for types 1 and 2. Does nothing when the area does not change.
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        let mut w = r - l;
        let mut h = b - t;
        let gh = i32::from(self.rd(|s| s.gutter_h));
        let gv = i32::from(self.rd(|s| s.gutter_v));
        let fh = i32::from(self.rd(|s| s.font_height));
        let has_image = self.button_image.borrow().is_some();
        if has_image {
            let (min_w, min_h) = if self.rd(|s| s.spinner_type) == spinner_type::BUTTONS {
                (self.rd(|s| s.button_w), self.rd(|s| s.button_h) << 1)
            } else {
                let mh = (self.rd(|s| s.button_h) << 1).max(fh + gv * 2);
                (self.rd(|s| s.button_w) + gh * 2, mh)
            };
            if w < min_w {
                w = min_w;
            }
            if h < min_h {
                h = min_h;
            }
        } else if self.rd(|s| s.spinner_type) == spinner_type::BUTTONS {
            let m = i32::from(self.rd(|s| s.min_button));
            if w < m {
                w = m;
            }
            if h < m {
                h = m;
            }
            self.upd_with(((h.cast_unsigned()) >> 1).cast_signed(), |s, v| s.button_h = v);
            self.upd_with(w, |s, v| s.button_w = v);
        } else {
            let th = fh + gv * 2;
            let m = i32::from(self.rd(|s| s.min_button));
            let tw = m + gh * 2;
            if h < th {
                h = th;
            }
            if w < tw {
                w = tw;
            }
            let half = h / 2;
            self.upd_with(half, |s, v| s.button_h = v);
            self.upd_with(half, |s, v| s.button_w = v);
            if half < m {
                self.upd_with(m, |s, v| s.button_w = v);
            } else {
                let mx = i32::from(self.rd(|s| s.max_button));
                if half > mx {
                    self.upd_with(mx, |s, v| s.button_w = v);
                }
            }
        }
        let a = self.get_area();
        let nr = w + l;
        let nb = h + t;
        if a.left == l && a.top == t && a.right == nr && a.bottom == nb {
            return;
        }
        win::base::set_area(self, l, t, nr, nb);
        self.invalidate_self_and_parents();
    }

    /// Paints the frame (outline and fill) and, for types 1 and 2, the text, then the buttons. Then auto-repeats while a button is held under the cursor.
    fn on_paint(&self) -> bool {
        let t = self.rd(|s| s.spinner_type);
        let mut btn_off = 0;
        let mut text_rect = Rect::new(0, 0, 0, 0);
        let mut draw_text = false;
        if t == spinner_type::BUTTONS_RIGHT || t == spinner_type::BUTTONS_LEFT {
            let a = self.get_area_to_draw_to();
            let gh = i32::from(self.rd(|s| s.gutter_h));
            let fh = i32::from(self.rd(|s| s.font_height));
            let mut frame;
            if t == spinner_type::BUTTONS_RIGHT {
                btn_off = self.get_w() - self.rd(|s| s.button_w);
                frame = Rect::new(a.left, a.top, a.left + btn_off - gh, a.bottom);
                let ty = (self.get_h() - fh) / 2 + a.top;
                text_rect = Rect::new(gh + a.left, ty, frame.right - gh, ty + fh);
            } else {
                let l = self.rd(|s| s.button_w) + a.left + gh;
                frame = Rect::new(l, a.top, a.right, a.bottom);
                let ty = (self.get_h() - fh) / 2 + a.top;
                text_rect = Rect::new(gh + l, ty, a.right - gh, ty + fh);
            }
            draw_text = self.font.borrow().is_some();
            let f = self.rd(|s| s.flags);
            let fill = f & flag::FILL != 0;
            if f & flag::OUTLINE != 0
                && let Some(dc) = self.win.draw_context_ref()
            {
                let (l, top) = (frame.left, frame.top);
                let r = frame.right - 1;
                let b = frame.bottom - 1;
                dc.set_color(self.rd(|s| s.outline_colors[0]));
                dc.line(l, top, l, b);
                dc.set_color(self.rd(|s| s.outline_colors[1]));
                dc.line(l, top, r, top);
                dc.set_color(self.rd(|s| s.outline_colors[2]));
                dc.line(r, top, r, b);
                dc.set_color(self.rd(|s| s.outline_colors[3]));
                dc.line(l, b, r, b);
                frame = Rect::new(l + 1, top + 1, r, b);
            }
            if fill && let Some(dc) = self.win.draw_context_ref() {
                dc.set_color(self.get_fill_color_rgb());
                dc.fill(&frame);
            }
        }
        let has_image = self.button_image.borrow().is_some();
        if has_image {
            self.paint_btns_image(btn_off);
        } else {
            self.paint_btns_flat(btn_off);
        }
        if draw_text {
            let color = self.text_color();
            let font = self.font.borrow().clone();
            let buf = self.win.buffer_to_draw_to_ref();
            if let (Some(font), Some(buf)) = (font, buf) {
                let caption = self.win.caption_string();
                let align = i32::from(self.rd(|s| s.text_alignment));
                let c =
                    if color == COLOR_UNSET { TEXT_DEFAULT_COLOR } else { self.convert_packed_rgb_to_native(color) };
                font.draw_text_paragraph(&buf, &text_rect, caption.as_bytes(), align, c, TEXT_FLAGS, None, None);
            }
        }
        let dir = match self.rd(|s| s.down_pos) {
            mouse_pos::UP if self.rd(|s| s.over_pos) == mouse_pos::UP => 1,
            mouse_pos::DOWN if self.rd(|s| s.over_pos) == mouse_pos::DOWN => -1,
            _ => return true,
        };
        let elapsed = self.repeat_timer.get_elapsed_time();
        if elapsed > self.rd(|s| s.repeat_delay) {
            let v = self.rd(|s| s.value);
            let s = self.rd(|s| s.step);
            WinSpinnerInterface::set_value(self, if dir > 0 { s.wrapping_add(v) } else { v.wrapping_sub(s) });
            if self.rd(|s| s.repeat_delay) > REPEAT_STEP_MS {
                self.upd_with(self.rd(|s| s.repeat_delay) - REPEAT_STEP_MS, |s, v| s.repeat_delay = v);
            }
            self.repeat_timer.restart();
        }
        self.invalidate_self_and_parents();
        true
    }
    /// Only in Avenue (live play): the paint is pure except while a button is held under the cursor (the paint
    /// steps the value then, auto-repeating). Otherwise hashes everything it reads: the flags, the type, the
    /// pressed and hovered buttons, the value and range, the font and text layout, the colours, the outline, the
    /// button image and cells, the fill colour and the caption.
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use crate::controls::paint_hash;
        use std::hash::Hash;
        let (down, over) = self.rd(|s| (s.down_pos, s.over_pos));
        if down == over && (down == mouse_pos::UP || down == mouse_pos::DOWN) {
            return false;
        }
        self.rd(|s| {
            (s.flags, s.spinner_type, s.repeat_delay, s.down_pos, s.over_pos, s.minimum, s.maximum).hash(h);
            (s.value, s.step, s.font_style, s.font_height, s.text_alignment, s.font_colors).hash(h);
            paint_hash::rect(&s.button_image_area, h);
            (s.image_x, s.image_y, s.button_w, s.button_h, s.gutter_h, s.gutter_v, s.outline_colors).hash(h);
            (s.max_button, s.min_button, s.button_color).hash(h);
        });
        paint_hash::font(self.font.borrow().as_ref(), h);
        paint_hash::buffer(self.button_image.borrow().as_ref(), h);
        self.get_fill_color_rgb().hash(h);
        self.win.caption_string().hash(h);
        true
    }

    /// End and Home go to the maximum and minimum. Up and Down step. Other keys are sent to the notification target as type 5.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        let v = match key {
            vk::END => self.rd(|s| s.maximum),
            vk::HOME => self.rd(|s| s.minimum),
            vk::UP => self.rd(|s| s.value).wrapping_add(self.rd(|s| s.step)),
            vk::DOWN => self.rd(|s| s.value).wrapping_sub(self.rd(|s| s.step)),
            _ => return vs::send_to_notification_target(self, msg::KEY_DOWN, u64::from(key), u64::from(flags), 0),
        };
        WinSpinnerInterface::set_value(self, v);
        true
    }

    /// Forwards key release to the notification target as message type 6: `SendMsg(target, 6, key, flags, 0)`.
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        vs::send_to_notification_target(self, msg::KEY_UP, u64::from(key), u64::from(flags), 0)
    }

    /// Records the pressed position, resets the repeat delay to 400 ms, restarts the timer, and takes one step.
    fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        let (_, pos) = self.mouse_pos_at(x, y);
        self.upd_with(pos, |s, v| s.down_pos = v);
        self.upd_with(REPEAT_START_MS, |s, v| s.repeat_delay = v);
        self.repeat_timer.restart();
        match self.rd(|s| s.down_pos) {
            mouse_pos::UP => {
                WinSpinnerInterface::set_value(self, self.rd(|s| s.step).wrapping_add(self.rd(|s| s.value)));
            }
            mouse_pos::DOWN => {
                WinSpinnerInterface::set_value(self, self.rd(|s| s.value).wrapping_sub(self.rd(|s| s.step)));
            }
            _ => {}
        }
        self.invalidate_self_and_parents();
        true
    }

    /// Resets the repeat delay to 400 ms. Releases the capture only when the cursor is off the buttons. Ends the press.
    fn on_mouse_up_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        self.upd_with(REPEAT_START_MS, |s, v| s.repeat_delay = v);
        if self.rd(|s| s.over_pos) == mouse_pos::NONE {
            vs::release_capture(self);
        }
        self.upd_with(mouse_pos::NONE, |s, v| s.down_pos = v);
        self.invalidate_self_and_parents();
        true
    }

    /// Tracks the hovered button. Without a press, entering a button captures the mouse and leaving releases it. With a press, a change of hovered button resets the delay to 400 ms.
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        let old = self.rd(|s| s.over_pos);
        let (_, pos) = self.mouse_pos_at(x, y);
        self.upd_with(pos, |s, v| s.over_pos = v);
        let now = self.rd(|s| s.over_pos);
        if old == now {
            return true;
        }
        if self.rd(|s| s.down_pos) == mouse_pos::NONE {
            if now == mouse_pos::NONE {
                vs::release_capture(self);
            } else {
                vs::set_capture(self);
            }
        } else {
            self.upd_with(REPEAT_START_MS, |s, v| s.repeat_delay = v);
        }
        self.invalidate_self_and_parents();
        true
    }

    /// Losing the capture ends the press.
    fn on_capture_changed(&self, _old: Option<&WinRef>, new: Option<&WinRef>) -> bool {
        if new.is_some_and(|n| n.win().handle() == self.win.handle()) {
            return true;
        }
        self.upd_with(mouse_pos::NONE, |s, v| s.down_pos = v);
        self.invalidate_self_and_parents();
        true
    }
}

/// `WinSpinnerInterface` (IID 1630331075), with methods in the original's order.
/// Getters that always return true return the value.
pub trait WinSpinnerInterface: WinInterface {
    /// Returns this spinner as a window (`as_igzwin`).
    fn as_igzwin(&self) -> &dyn WinInterface;
    /// Sets the spinner type (`set_spinner_type`). Returns false for values above 2.
    /// Types 1 and 2 load the font style's font when there is no font.
    /// Then the current area is set again.
    fn set_spinner_type(&self, t: u32) -> bool;
    /// Returns the spinner type (`get_spinner_type`).
    fn get_spinner_type(&self) -> u32;
    /// Sets or clears a spinner flag (`set_spinner_flag`).
    fn set_spinner_flag(&self, f: u32, on: bool) -> bool;
    /// Returns whether a spinner flag is set (`get_spinner_flag`): `(flags & f) != 0`.
    fn get_spinner_flag(&self, f: u32) -> bool;
    /// Returns the value (`get_value`).
    fn get_value(&self) -> i32;
    /// Sets the value (`set_value`).
    fn set_value(&self, v: i32) -> bool;
    /// Sets the minimum and maximum (`set_min_max`). Stored only.
    fn set_min_max(&self, min: i32, max: i32) -> bool;
    /// Returns the minimum and maximum (`get_min_max`).
    fn get_min_max(&self) -> (i32, i32);
    /// Sets the step size (`set_step_size`).
    fn set_step_size(&self, s: i32) -> bool;
    /// Returns the step size (`get_step_size`).
    fn get_step_size(&self) -> i32;
    /// Sets the image and the area within it (`set_image`).
    fn set_image(&self, image: Option<Rc<dyn BufferInterface>>, area: Option<&Rect>) -> bool;
    fn set_button_image(&self, image: Option<Rc<dyn BufferInterface>>) -> bool;
    fn get_button_image(&self) -> Option<Rc<dyn BufferInterface>>;
    /// Sets the button image area. Does not set flag 0x8000.
    fn set_button_image_area(&self, area: &Rect) -> bool;
    fn get_button_image_area(&self) -> Rect;
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool;
    /// Applied immediately once initialised.
    fn set_font_style(&self, style: u32) -> bool;
    fn get_font_style(&self) -> u32;
    fn set_font_color(&self, idx: u32, native: u32) -> bool;
    /// Returns false when the colour is unset.
    fn get_font_color(&self, idx: u32, out: &mut u32) -> bool;
    fn set_font_color_packed(&self, idx: u32, color: Color) -> bool;
    /// `None` when unset.
    fn font_color_packed(&self, idx: u32) -> Option<Color>;
    fn clear_font_color(&self, idx: u32) -> bool;
    /// Returns false above 2.
    fn set_text_alignment(&self, a: u32) -> bool;
    fn text_alignment(&self) -> Option<u32>;
    fn set_gutters(&self, h: u8, v: u8) -> bool;
    fn get_gutters(&self) -> (u8, u8);
    fn set_outline_colors(&self, l: u32, t: u32, r: u32, b: u32) -> bool;
    fn get_outline_colors(&self) -> [u32; 4];
    fn set_outline_color(&self, idx: u32, color: Color) -> bool;
    fn get_outline_color(&self, idx: u32) -> Color;
}
framework::interface_id!(dyn WinSpinnerInterface = IID_IGZWINSPINNER);

impl WinSpinnerInterface for WinSpinner {
    fn as_igzwin(&self) -> &dyn WinInterface {
        self
    }
    fn set_spinner_type(&self, t: u32) -> bool {
        if t.wrapping_sub(1) < 2 {
            if self.font.borrow().is_none() {
                self.set_font_style(self.rd(|s| s.font_style));
            }
        } else if t != spinner_type::BUTTONS {
            return false;
        }
        self.upd_with(t, |s, v| s.spinner_type = v);
        self.reapply_area();
        true
    }
    fn get_spinner_type(&self) -> u32 {
        self.rd(|s| s.spinner_type)
    }
    fn set_spinner_flag(&self, f: u32, on: bool) -> bool {
        self.set_spinner_flag_impl(f, on);
        true
    }
    fn get_spinner_flag(&self, f: u32) -> bool {
        self.rd(|s| s.flags) & f != 0
    }
    fn get_value(&self) -> i32 {
        self.rd(|s| s.value)
    }
    /// Clamps the value to the minimum, then the maximum. When it changes, refreshes the caption and sends `SendMsg(target, 1747482313, GetID(), value, 0)`.
    fn set_value(&self, v: i32) -> bool {
        let min = self.rd(|s| s.minimum);
        let max = self.rd(|s| s.maximum);
        let mut v = if min >= v { min } else { v };
        if v > max {
            v = max;
        }
        if self.rd(|s| s.value) == v {
            self.upd_with(v, |s, v| s.value = v);
            return true;
        }
        self.upd_with(v, |s, v| s.value = v);
        self.set_caption_from_value();
        let id = self.get_id();
        vs::send_to_notification_target(
            self,
            MSG_VALUE_CHANGED,
            u64::from(id),
            i64::from(self.rd(|s| s.value)).cast_unsigned(),
            0,
        );
        true
    }
    fn set_min_max(&self, min: i32, max: i32) -> bool {
        self.upd_with(min, |s, v| s.minimum = v);
        self.upd_with(max, |s, v| s.maximum = v);
        true
    }
    fn get_min_max(&self) -> (i32, i32) {
        (self.rd(|s| s.minimum), self.rd(|s| s.maximum))
    }
    fn set_step_size(&self, s: i32) -> bool {
        self.upd_with(s, |s, v| s.step = v);
        true
    }
    fn get_step_size(&self) -> i32 {
        self.rd(|s| s.step)
    }
    /// An area sets flag 0x8000 and is kept. No area clears the flag. Then recomputes the image area and re-applies the current area via `SetArea(GetArea())`.
    fn set_image(&self, image: Option<Rc<dyn BufferInterface>>, area: Option<&Rect>) -> bool {
        swap_buffer(&self.button_image, image);
        match area {
            Some(r) => {
                self.upd_with(self.rd(|s| s.flags) | flag::IMAGE_AREA, |s, v| s.flags = v);
                self.upd_with(*r, |s, v| s.button_image_area = v);
            }
            None => self.upd_with(self.rd(|s| s.flags) & !flag::IMAGE_AREA, |s, v| s.flags = v),
        }
        self.calc_image_area();
        self.reapply_area();
        true
    }
    fn set_button_image(&self, image: Option<Rc<dyn BufferInterface>>) -> bool {
        swap_buffer(&self.button_image, image);
        self.calc_image_area();
        self.reapply_area();
        true
    }
    fn get_button_image(&self) -> Option<Rc<dyn BufferInterface>> {
        self.button_image.borrow().clone()
    }
    fn set_button_image_area(&self, area: &Rect) -> bool {
        self.upd_with(*area, |s, v| s.button_image_area = v);
        self.calc_image_area();
        self.reapply_area();
        true
    }
    fn get_button_image_area(&self) -> Rect {
        self.rd(|s| s.button_image_area)
    }
    /// Does nothing if the font is unchanged. Otherwise the font height is taken from `CharHeight(null, 0)`, and the current area is re-applied via `SetArea(GetArea())`.
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool {
        let same = match (&*self.font.borrow(), &font) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return true;
        }
        let old = std::mem::replace(&mut *self.font.borrow_mut(), font);
        drop(old);
        let f = self.font.borrow().clone();
        if let Some(f) = f {
            self.upd_with(f.char_height(&[]).trunc::<i16>(), |s, v| s.font_height = v);
        }
        self.reapply_area();
        true
    }
    /// Once initialised, looks up the control manager's system font with that ID and applies it via `SetFont`, if one exists.
    fn set_font_style(&self, style: u32) -> bool {
        self.upd_with(style, |s, v| s.font_style = v);
        if !vs::get_init_flag(self) {
            return true;
        }
        // WCM() is used without a null check in the original.
        let f = services::wcm().and_then(|w| w.system_font(self.rd(|s| s.font_style).cast_signed()));
        if let Some(f) = f {
            WinSpinnerInterface::set_font(self, Some(f));
        }
        true
    }
    fn get_font_style(&self) -> u32 {
        self.rd(|s| s.font_style)
    }
    /// Stores the native colour as packed RGB. Indices from 3 on are ignored, since they would overwrite the following fields.
    fn set_font_color(&self, idx: u32, native: u32) -> bool {
        let packed = self.convert_native_to_packed_rgb(native);
        let Some(old) = self.rd(|s| s.font_colors.get(idx as usize).copied()) else { return true };
        if old == packed {
            return true;
        }
        self.upd_with(packed, |s, v| s.font_colors[idx as usize] = v);
        self.invalidate_self_and_parents();
        true
    }
    fn get_font_color(&self, idx: u32, out: &mut u32) -> bool {
        let Some(c) = self.rd(|s| s.font_colors.get(idx as usize).copied()) else { return false };
        if c == COLOR_UNSET {
            return false;
        }
        *out = self.convert_packed_rgb_to_native(c);
        true
    }
    fn set_font_color_packed(&self, idx: u32, color: Color) -> bool {
        let Some(old) = self.rd(|s| s.font_colors.get(idx as usize).copied()) else { return true };
        if old == color {
            return true;
        }
        self.upd_with(color, |s, v| s.font_colors[idx as usize] = v);
        self.invalidate_self_and_parents();
        true
    }
    fn font_color_packed(&self, idx: u32) -> Option<Color> {
        let c = self.rd(|s| s.font_colors.get(idx as usize).copied())?;
        (c != COLOR_UNSET).then_some(c)
    }
    /// Calls `SetFontColor` with 0xDEADBEEF. That stores the packed RGB of this value, so it does not actually clear the slot.
    fn clear_font_color(&self, idx: u32) -> bool {
        WinSpinnerInterface::set_font_color(self, idx, COLOR_UNSET);
        true
    }
    fn set_text_alignment(&self, a: u32) -> bool {
        if a > 2 {
            return false;
        }
        self.upd_with(a.trunc::<u8>(), |s, v| s.text_alignment = v);
        self.invalidate_self_and_parents();
        true
    }
    fn text_alignment(&self) -> Option<u32> {
        let a = u32::from(self.rd(|s| s.text_alignment));
        (a <= 2).then_some(a)
    }
    fn set_gutters(&self, h: u8, v: u8) -> bool {
        self.upd_with(h, |s, v| s.gutter_h = v);
        self.upd_with(v, |s, v| s.gutter_v = v);
        self.reapply_area();
        true
    }
    fn get_gutters(&self) -> (u8, u8) {
        (self.rd(|s| s.gutter_h), self.rd(|s| s.gutter_v))
    }
    fn set_outline_colors(&self, l: u32, t: u32, r: u32, b: u32) -> bool {
        let c0 = self.convert_native_to_packed_rgb(l);
        self.upd_with(c0, |s, v| s.outline_colors[0] = v);
        let c1 = self.convert_native_to_packed_rgb(t);
        self.upd_with(c1, |s, v| s.outline_colors[1] = v);
        let c2 = self.convert_native_to_packed_rgb(r);
        self.upd_with(c2, |s, v| s.outline_colors[2] = v);
        let c3 = self.convert_native_to_packed_rgb(b);
        self.upd_with(c3, |s, v| s.outline_colors[3] = v);
        self.invalidate_self_and_parents();
        true
    }
    fn get_outline_colors(&self) -> [u32; 4] {
        [
            self.convert_packed_rgb_to_native(self.rd(|s| s.outline_colors[0])),
            self.convert_packed_rgb_to_native(self.rd(|s| s.outline_colors[1])),
            self.convert_packed_rgb_to_native(self.rd(|s| s.outline_colors[2])),
            self.convert_packed_rgb_to_native(self.rd(|s| s.outline_colors[3])),
        ]
    }
    /// Indices from 4 on are ignored.
    fn set_outline_color(&self, idx: u32, color: Color) -> bool {
        self.upd(|s| {
            if let Some(slot) = s.outline_colors.get_mut(idx as usize) {
                *slot = color;
            }
        });
        self.invalidate_self_and_parents();
        true
    }
    fn get_outline_color(&self, idx: u32) -> Color {
        self.rd(|s| s.outline_colors.get(idx as usize).copied().unwrap_or(0))
    }
}

fn swap_buffer(slot: &RefCell<Option<Rc<dyn BufferInterface>>>, image: Option<Rc<dyn BufferInterface>>) {
    let same = match (&*slot.borrow(), &image) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    };
    if !same {
        let old = std::mem::replace(&mut *slot.borrow_mut(), image);
        drop(old);
    }
}

/// The concrete [`WinSpinner`] behind a window, when the window is one.
pub fn as_spinner(w: &dyn WinInterface) -> Option<&WinSpinner> {
    crate::win_class_as!(w, Spinner)
}

// The factory signature handed to `com::add_cls` returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create() -> Option<WinObject> {
    Some(WinObject::Win(WinSpinner::new()))
}

/// Registers the spinner class with ID 1630331076.
pub fn register() {
    com::add_cls(CLSID_GZWIN_SPINNER, create);
    // sInterpretVocab: InterpretPropertiesWin* by the control IID.
    crate::script_props::register_interpreter(IID_IGZWINSPINNER, interpret_properties);
}

/// Script property IDs read by `InterpretPropertiesWinSpinner`.
pub mod props {
    /// Spinner type (uint32): 0 → 0, 61446 → 1, 61447 → 2.
    pub const TYPE: u32 = 4096;
    /// The values of [`TYPE`].
    pub const TYPE_RIGHT: u32 = 61446;
    pub const TYPE_LEFT: u32 = 61447;
    /// `outline` (uint32 bool) → flag 1.
    pub const OUTLINE: u32 = 61465;
    /// `fill` (uint32 bool) → flag 2.
    pub const FILL: u32 = 61453;
    /// (uint32 bool) → flag 0x1000.
    pub const CAPTION_FROM_VALUE: u32 = 4097;
    /// (uint32 bool) → flag 0x2000.
    pub const NUMBER_FORMAT: u32 = 4098;
    /// (uint32 bool) → flag 0x4000.
    pub const MONEY_FORMAT: u32 = 4099;
    /// `minmax` coords, second pass.
    pub const MIN_MAX: u32 = 4100;
    /// step (sint32), second pass.
    pub const STEP: u32 = 4101;
    /// value (sint32), second pass.
    pub const VALUE: u32 = 1034;
    /// `font`: uint32 system font ID, or a font name string.
    pub const FONT: u32 = 61440;
    /// font colours `(r,g,b)` for indices 0, 2 and 1.
    pub const COLOR_NORMAL: u32 = 61455;
    pub const COLOR_DISABLED: u32 = 61456;
    pub const COLOR_HIGHLIGHT: u32 = 61457;
    /// `image` `{group,instance}`.
    pub const IMAGE: u32 = 61462;
    /// `align` (uint32): 61448 → 1, 61447 → 2, 61446 → 0.
    pub const ALIGN: u32 = 61461;
    /// `gutters` coords.
    pub const GUTTERS: u32 = 61444;
    /// Outline colours: all, then left, top, right, bottom.
    pub const OUTLINE_COLOR_ALL: u32 = 4102;
    pub const OUTLINE_COLOR_LEFT: u32 = 4103;
    pub const OUTLINE_COLOR_TOP: u32 = 4104;
    pub const OUTLINE_COLOR_RIGHT: u32 = 4105;
    pub const OUTLINE_COLOR_BOTTOM: u32 = 4106;
    /// The window parameter that keeps the image's resource key.
    pub const PARAM_IMAGE_KEY: u32 = 0x8BD1_333A;
}

fn native_color(params: &[ScriptParam], id: u32) -> Option<u32> {
    let (r, g, b) = script_props::get_property_color(params, id)?;
    // GS() is used without a null check in the original.
    Some(services::gs().map_or(0, |g2| g2.convert_rgb_value_to_native(r, g, b)))
}

/// Applies script properties to the spinner. With `pre` true it sets type, flags, font, colours, image, alignment, gutters and outline colours. With `pre` false it sets min/max, step and value.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(sp) = as_spinner(&**win) else { return };
    let sp: &dyn WinSpinnerInterface = sp;
    if !pre {
        if let Some((a, b)) = script_props::get_property_coords(params, props::MIN_MAX) {
            sp.set_min_max(a, b);
        }
        if let Some(s) = script_props::get_property_i32(params, props::STEP) {
            sp.set_step_size(s);
        }
        if let Some(v) = script_props::get_property_i32(params, props::VALUE) {
            sp.set_value(v);
        }
        return;
    }
    if let Some(t) = script_props::get_property_u32(params, props::TYPE) {
        match t {
            props::TYPE_LEFT => {
                sp.set_spinner_type(spinner_type::BUTTONS_LEFT);
            }
            props::TYPE_RIGHT => {
                sp.set_spinner_type(spinner_type::BUTTONS_RIGHT);
            }
            0 => {
                sp.set_spinner_type(spinner_type::BUTTONS);
            }
            _ => {}
        }
    }
    let flags = [
        (props::OUTLINE, flag::OUTLINE),
        (props::FILL, flag::FILL),
        (props::CAPTION_FROM_VALUE, flag::CAPTION_FROM_VALUE),
        (props::NUMBER_FORMAT, flag::NUMBER_FORMAT),
        (props::MONEY_FORMAT, flag::MONEY_FORMAT),
    ];
    for (id, f) in flags {
        if let Some(v) = script_props::get_property_u32(params, id) {
            sp.set_spinner_flag(f, v != 0);
        }
    }
    if let Some(id) = script_props::get_property_u32(params, props::FONT) {
        sp.set_font(services::wcm().and_then(|w| w.system_font(id.cast_signed())));
        vs::set_gzwin_font_id(&**win, id, 0);
    } else if let Some(name) = script_props::get_property_string(params, props::FONT) {
        vs::set_gzwin_font_name(&**win, name, 0);
    } else {
        let wcm = services::wcm();
        let id = wcm.as_ref().map_or(0, |w| w.get_font_mapping_id(vs::DEFAULT_FONT_MAPPING));
        sp.set_font(wcm.and_then(|w| w.system_font(id)));
    }
    if let Some(c) = native_color(params, props::COLOR_NORMAL) {
        sp.set_font_color(font_color::NORMAL, c);
    }
    if let Some(c) = native_color(params, props::COLOR_DISABLED) {
        sp.set_font_color(font_color::DISABLED, c);
    }
    if let Some(c) = native_color(params, props::COLOR_HIGHLIGHT) {
        sp.set_font_color(font_color::HIGHLIGHT, c);
    }
    if let Some(text) = script_props::get_property_string(params, props::IMAGE) {
        // The sscanf result is not checked: unconverted values stay what
        // the stack held (0 here).
        let (_, group, instance) = vs::scan_hex_pair(text);
        let buf = vs::load_buffer(group, instance);
        if let Some(b) = buf {
            sp.set_image(Some(b), None);
        }
        vs::set_resource_key_param(&**win, props::PARAM_IMAGE_KEY, vs::RESOURCE_TYPE_UI_IMAGE, group, instance);
        vs::set_gzwin_image(&**win, group, instance, 0);
    }
    if let Some(a) = script_props::get_property_u32(params, props::ALIGN) {
        match a {
            61446 => {
                sp.set_text_alignment(0);
            }
            61447 => {
                sp.set_text_alignment(2);
            }
            61448 => {
                sp.set_text_alignment(1);
            }
            _ => {}
        }
    }
    if let Some((h, v)) = script_props::get_property_coords(params, props::GUTTERS) {
        sp.set_gutters(h.trunc::<u8>(), v.trunc::<u8>());
    }
    let all = native_color(params, props::OUTLINE_COLOR_ALL);
    let mut any = all.is_some();
    let def = all.unwrap_or(0);
    let mut edge = |id: u32| -> u32 {
        match native_color(params, id) {
            Some(c) => {
                any = true;
                c
            }
            None => def,
        }
    };
    let l = edge(props::OUTLINE_COLOR_LEFT);
    let t = edge(props::OUTLINE_COLOR_TOP);
    let r = edge(props::OUTLINE_COLOR_RIGHT);
    match native_color(params, props::OUTLINE_COLOR_BOTTOM) {
        Some(b) => {
            sp.set_outline_colors(l, t, r, b);
        }
        None => {
            if any {
                sp.set_outline_colors(l, t, r, def);
            }
        }
    }
}

impl Drop for WinSpinner {
    /// Dropping the spinner runs shutdown: hides the window, releases the image and font, and shuts down the base window.
    fn drop(&mut self) {
        WinInterface::shutdown(self);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<SpinnerState>();
    }

    #[test]
    fn default_state_matches_constructor() {
        let s = SpinnerState::new();
        assert_eq!(s.flags, flag::CAPTION_FROM_VALUE);
        assert_eq!(s.spinner_type, spinner_type::BUTTONS);
        assert_eq!(s.repeat_delay, REPEAT_START_MS);
        assert_eq!((s.down_pos, s.over_pos), (mouse_pos::NONE, mouse_pos::NONE));
        assert_eq!((s.minimum, s.maximum, s.value, s.step), (0, 0, 0, 1));
        assert_eq!(s.font_colors, [COLOR_UNSET; 3]);
        assert_eq!(s.outline_colors, [0; 4]);
        assert_eq!((s.gutter_h, s.gutter_v), (4, 1));
        assert_eq!((s.max_button, s.min_button), (16, 8));
    }

    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let sp = WinSpinner::construct();
        sp.upd_with(5, |s, v| s.value = v);
        sp.upd_with(sp.rd(|s| s.value) + 1, |s, v| s.value = v);
        assert_eq!(sp.rd(|s| s.value), 6);
        sp.upd(|s| s.outline_colors[2] = 9);
        assert_eq!(sp.rd(|s| s.outline_colors[2]), 9);
    }
}
