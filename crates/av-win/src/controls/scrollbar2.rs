//! The newer scrollbar, built directly on the base window.
//! It has five parts: the two arrows, the track on each side of the thumb, and the thumb. Arrows move by the increment delta; the track moves by a page (`visible - overlap`, at least 1).
//! Holding an arrow or the track repeats through a callback timer: first after 300 ms, then every 70 ms. Each tick posts message -1958464927 to the window itself, and the handler moves only while the cursor is still over the pressed part.
//! Orientation 0 is horizontal and 1 is vertical; vertical is the default.
//! The images (arrows, container, thumb) are taken from the control manager's system bitmaps at init when none are set. Without any image the bar is drawn as a flat raised rectangle.
//! Value changes are sent as a notification message of type 1262673095 (not a command): `{1262673095, this, GetID(), value}`.

use std::cell::RefCell;
use std::rc::Rc;

use framework::math::Rect;

use super::value_support as vs;
use crate::com::{self, WinObject};
use crate::draw::{BufferInterface, drawing_op};
use crate::flags::{ACCEPT_FOCUS, ENABLED};
use crate::ids;
use crate::message::Message;
use crate::rz::CallbackTimer;
use crate::services;
use crate::win::{self, WinInterface, WinRef, Window};
use framework::cast::*;

/// Registers the constructor under class id 1262672477.
pub const CLSID_GZWIN_SCROLLBAR2: u32 = ids::CLSID_GZWIN_SCROLLBAR2;
/// Query interface 1262672467 returns the scrollbar2 interface.
pub const IID_IGZWINSCROLLBAR2: u32 = ids::IID_IGZWINSCROLLBAR2;

/// Message type sent to the notification target: `{1262673095, this, GetID(), (int64)value}`.
pub const MSG_VALUE_CHANGED: u32 = 0x4B42_DCC7;
/// The timer callback posts `{-1958464927, 0, 0, 0}` to the window, and `DoMessage` handles it.
pub const MSG_REPEAT: u32 = 0x8B44_3261;
/// `OnMouseDownL`: StartPeriodic(300, `AsWin()`).
pub const REPEAT_DELAY_MS: u32 = 300;
/// `TimerCallback`: SetPeriod(70).
pub const REPEAT_PERIOD_MS: u32 = 70;

/// The system bitmaps Init asks the control manager for (`SystemBMP`),
/// vertical (orientation 1) and horizontal.
pub mod bmp {
    pub const ARROWS_VERTICAL: i32 = 0x0BD7_935F;
    pub const ARROWS_HORIZONTAL: i32 = 0x4BD7_9360;
    // const initialiser: `as` is the only conversion available in a const context
    #[allow(clippy::cast_possible_wrap)]
    pub const CONTAINER_VERTICAL: i32 = 0xCBD7_9361u32 as i32;
    // const initialiser: `as` is the only conversion available in a const context
    #[allow(clippy::cast_possible_wrap)]
    pub const CONTAINER_HORIZONTAL: i32 = 0x8BD7_9361u32 as i32;
    pub const THUMB_VERTICAL: i32 = 0x4BD7_9362;
    pub const THUMB_HORIZONTAL: i32 = 0x0BD7_9363;
}

/// The flat look (no images) of `Paint`.
pub mod flat {
    /// Arrows while disabled.
    pub const DISABLED: u32 = 0xFF80_8080;
    /// Arrows and thumb at rest.
    pub const NORMAL: u32 = 0xFFC8_C8FF;
    /// The part under the cursor.
    pub const HOVER: u32 = 0xFFDC_DCFF;
    /// The pressed part (drawn sunken).
    pub const PRESSED: u32 = 0xFFB4_B4FF;
    /// The arrow triangles.
    pub const ARROW: u32 = 0xFF64_6482;
    /// The track.
    pub const TRACK: u32 = 0xFF96_96BE;
    /// The thumb while disabled.
    pub const THUMB_DISABLED: u32 = 0xFFBE_BEBE;
}

/// `PickPart` results.
pub mod part {
    pub const NONE: u8 = 0;
    /// The arrow at the left / top.
    pub const ARROW_PREVIOUS: u8 = 1;
    /// The track between that arrow and the thumb.
    pub const PAGE_PREVIOUS: u8 = 2;
    /// The track between the thumb and the other arrow.
    pub const PAGE_NEXT: u8 = 3;
    /// The arrow at the right / bottom.
    pub const ARROW_NEXT: u8 = 4;
    pub const THUMB: u8 = 5;
}

/// The orientation values.
pub mod orientation {
    pub const HORIZONTAL: i32 = 0;
    pub const VERTICAL: i32 = 1;
}

const DIRTY_IMAGE_SIZES: u8 = 1;
const DIRTY_POSITIONS: u8 = 2;

/// The WinScrollbar2 data.
pub struct WinScrollbar2 {
    /// Plain-data state, behind one short-lived borrow.
    st: RefCell<SbState>,
    pub win: Window,
    arrows_image: RefCell<Option<Rc<dyn BufferInterface>>>,
    container_image: RefCell<Option<Rc<dyn BufferInterface>>>,
    thumb_image: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Auto-repeat timer.
    repeat_timer: CallbackTimer,
}

/// Plain-data state of [`WinScrollbar2`]: scalar fields kept in one `Send + Sync` value behind a single `RefCell`.
struct SbState {
    value: i32,
    minimum: i32,
    /// Set to 256 by the constructor.
    maximum: i32,
    /// Amount of the scroll range shown at once; set to 16 by the constructor.
    visible_range: i32,
    /// Overlap kept between pages; set to 1 by the constructor.
    page_overlap: i32,
    /// Step applied per increment; set to 1 by the constructor.
    increment_delta: i32,
    /// Arrow length along the axis.
    arrow_size: i32,
    /// End-cap length of the container image.
    container_cap: i32,
    /// Half the container image.
    container_half: i32,
    /// End-cap length of the thumb image.
    thumb_cap: i32,
    /// Half the thumb image.
    thumb_half: i32,
    /// Minimum size, width then height.
    min_width: i32,
    min_height: i32,
    /// Thumb offset after the first arrow.
    thumb_pos: i32,
    /// Thumb length; set to 1 by the constructor.
    thumb_len: i32,
    /// Cursor offset into the thumb while dragging
    /// (not set by the constructor; 0 here)
    drag_offset: i32,
    /// Bit 0: image sizes stale. Bit 1: positions stale.
    dirty: u8,
    /// Orientation; set to 1 by the constructor.
    orientation: u8,
    /// Part under the cursor.
    hover_part: u8,
    /// Part that is pressed.
    pressed_part: u8,
}

impl SbState {
    fn new() -> Self {
        Self {
            value: 0,
            minimum: 0,
            maximum: 256,
            visible_range: 16,
            page_overlap: 1,
            increment_delta: 1,
            arrow_size: 0,
            container_cap: 0,
            container_half: 0,
            thumb_cap: 0,
            thumb_half: 0,
            min_width: 0,
            min_height: 0,
            thumb_pos: 0,
            thumb_len: 1,
            drag_offset: 0,
            dirty: 0,
            orientation: orientation::VERTICAL.trunc::<u8>(),
            hover_part: part::NONE,
            pressed_part: part::NONE,
        }
    }
}

impl WinScrollbar2 {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&SbState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Stores a value computed beforehand, so no call runs while the state is borrowed.
    fn upd_with<T>(&self, v: T, f: impl FnOnce(&mut SbState, T)) {
        f(&mut self.st.borrow_mut(), v);
    }
}

impl WinScrollbar2 {
    /// Sets the fields, leaves keyboard focus off, then sets the area to (0, 0, 32, 96).
    pub fn construct() -> WinScrollbar2 {
        let s = WinScrollbar2 {
            win: Window::new(),
            st: RefCell::new(SbState::new()),
            arrows_image: RefCell::new(None),
            container_image: RefCell::new(None),
            thumb_image: RefCell::new(None),
            repeat_timer: CallbackTimer::new(),
        };
        s.win.set_flags_raw(s.win.flags() & !ACCEPT_FOCUS);
        s.set_area(0, 0, 32, 96);
        s
    }

    /// Creates a new boxed instance.
    pub fn new() -> Rc<WinScrollbar2> {
        win::finish_new(Self::construct())
    }

    /// The part under the cursor (`hover_part`) and the pressed part (`pressed_part`).
    pub fn parts(&self) -> (u8, u8) {
        (self.rd(|s| s.hover_part), self.rd(|s| s.pressed_part))
    }

    /// Thumb offset and length (`thumb_pos`, `thumb_len`), as last computed.
    pub fn thumb(&self) -> (i32, i32) {
        (self.rd(|s| s.thumb_pos), self.rd(|s| s.thumb_len))
    }

    /// Arrow length (`arrow_size`) and end-cap lengths (`container_cap`, `thumb_cap`).
    pub fn image_metrics(&self) -> (i32, i32, i32) {
        (self.rd(|s| s.arrow_size), self.rd(|s| s.container_cap), self.rd(|s| s.thumb_cap))
    }

    /// The auto-repeat timer (`repeat_timer`).
    pub fn repeat_timer(&self) -> &CallbackTimer {
        &self.repeat_timer
    }

    fn page_step(&self) -> i32 {
        let v = self.rd(|s| s.visible_range);
        let o = self.rd(|s| s.page_overlap);
        if v > o { v.wrapping_sub(o) } else { 1 }
    }

    fn any_image(&self) -> bool {
        self.arrows_image.borrow().is_some()
            || self.container_image.borrow().is_some()
            || self.thumb_image.borrow().is_some()
    }

    fn width(&self) -> i32 {
        let a = self.win.area();
        a.right - a.left
    }

    fn height(&self) -> i32 {
        let a = self.win.area();
        a.bottom - a.top
    }

    /// Timer callback: sets the period to 70 ms, then posts the repeat message to this window.
    pub fn timer_callback(&self) {
        self.repeat_timer.set_period(REPEAT_PERIOD_MS);
        let me = self.win.this();
        self.post_msg5(me.as_ref(), MSG_REPEAT, 0, 0, 0);
    }

    /// Computes the arrow, cap and minimum sizes from the images. Arrows: 2 cells along the axis times 4 states. Container: a quarter of each end is a cap. Thumb: 4 states, a quarter of each end is a cap.
    /// Without any image: arrows 18, thumb caps 4, minimum 54 x 18 (horizontal) or 18 x 54 (vertical).
    pub fn calc_image_sizes(&self) {
        self.upd_with(self.rd(|s| s.dirty) & !DIRTY_IMAGE_SIZES, |s, v| s.dirty = v);
        self.upd_with(0, |s, v| s.min_width = v);
        self.upd_with(0, |s, v| s.min_height = v);
        if !self.any_image() {
            self.upd_with(18, |s, v| s.arrow_size = v);
            self.upd_with(4, |s, v| s.thumb_cap = v);
            if self.rd(|s| s.orientation) == 0 {
                self.upd_with(54, |s, v| s.min_width = v);
                self.upd_with(18, |s, v| s.min_height = v);
            } else {
                self.upd_with(18, |s, v| s.min_width = v);
                self.upd_with(54, |s, v| s.min_height = v);
            }
            return;
        }
        let arrows = self.arrows_image.borrow().clone();
        let container = self.container_image.borrow().clone();
        let thumb = self.thumb_image.borrow().clone();
        if self.rd(|s| s.orientation) == 0 {
            if let Some(a) = arrows.as_ref() {
                let q = (a.height() >> 2).cast_signed();
                self.upd_with(self.rd(|s| s.min_height).max(q), |s, v| s.min_height = v);
                self.upd_with((a.width() >> 1).cast_signed(), |s, v| s.arrow_size = v);
            } else {
                self.upd_with(0, |s, v| s.arrow_size = v);
            }
            if let Some(c) = container.as_ref() {
                self.upd_with(self.rd(|s| s.min_height).max(c.height().cast_signed()), |s, v| s.min_height = v);
                self.upd_with((c.width() >> 1).cast_signed(), |s, v| s.container_half = v);
                self.upd_with((c.width() >> 2).cast_signed(), |s, v| s.container_cap = v);
            } else {
                self.upd_with(0, |s, v| s.container_half = v);
                self.upd_with(0, |s, v| s.container_cap = v);
            }
            if let Some(t) = thumb.as_ref() {
                let q = (t.height() >> 2).cast_signed();
                self.upd_with(self.rd(|s| s.min_height).max(q), |s, v| s.min_height = v);
                self.upd_with((t.width() >> 1).cast_signed(), |s, v| s.thumb_half = v);
                self.upd_with((t.width() >> 2).cast_signed(), |s, v| s.thumb_cap = v);
            } else {
                self.upd_with(0, |s, v| s.thumb_half = v);
                self.upd_with(0, |s, v| s.thumb_cap = v);
            }
            let caps = (2 * self.rd(|s| s.container_cap)).max(2 * self.rd(|s| s.thumb_cap));
            self.upd_with(caps + 2 * self.rd(|s| s.arrow_size), |s, v| s.min_width = v);
        } else {
            if let Some(a) = arrows.as_ref() {
                let q = (a.width() >> 2).cast_signed();
                self.upd_with(self.rd(|s| s.min_width).max(q), |s, v| s.min_width = v);
                self.upd_with((a.height() >> 1).cast_signed(), |s, v| s.arrow_size = v);
            } else {
                self.upd_with(0, |s, v| s.arrow_size = v);
            }
            if let Some(c) = container.as_ref() {
                self.upd_with(self.rd(|s| s.min_width).max(c.width().cast_signed()), |s, v| s.min_width = v);
                self.upd_with((c.height() >> 1).cast_signed(), |s, v| s.container_half = v);
                self.upd_with((c.height() >> 2).cast_signed(), |s, v| s.container_cap = v);
            } else {
                self.upd_with(0, |s, v| s.container_half = v);
                self.upd_with(0, |s, v| s.container_cap = v);
            }
            if let Some(t) = thumb.as_ref() {
                let q = (t.width() >> 2).cast_signed();
                self.upd_with(self.rd(|s| s.min_width).max(q), |s, v| s.min_width = v);
                self.upd_with((t.height() >> 1).cast_signed(), |s, v| s.thumb_half = v);
                self.upd_with((t.height() >> 2).cast_signed(), |s, v| s.thumb_cap = v);
            } else {
                self.upd_with(0, |s, v| s.thumb_half = v);
                self.upd_with(0, |s, v| s.thumb_cap = v);
            }
            let caps = (2 * self.rd(|s| s.container_cap)).max(2 * self.rd(|s| s.thumb_cap));
            self.upd_with(caps + 2 * self.rd(|s| s.arrow_size), |s, v| s.min_height = v);
        }
    }

    /// Computes the thumb length (`visible * track / range`, at least two caps) and offset (`((value - min) * (track - length) + slack / 2) / slack`, where slack = range - visible).
    /// A track no longer than two caps + 2 has no thumb. A range not larger than the visible part fills the track.
    pub fn calc_positions(&self) {
        if self.rd(|s| s.dirty) & DIRTY_IMAGE_SIZES != 0 {
            self.calc_image_sizes();
        }
        self.upd_with(self.rd(|s| s.dirty) & !DIRTY_POSITIONS, |s, v| s.dirty = v);
        let len = if self.rd(|s| s.orientation) == 0 { self.width() } else { self.height() };
        let track = len - (self.rd(|s| s.arrow_size) << 1);
        let min = self.rd(|s| s.minimum);
        let range = self.rd(|s| s.maximum).wrapping_sub(min);
        let clamped = if range >= 0 { range } else { 0 };
        let cap = self.rd(|s| s.thumb_cap);
        let pos;
        if track > cap * 2 + 2 {
            let visible = self.rd(|s| s.visible_range);
            if clamped > 0 && clamped > visible {
                if range <= 0 {
                    return;
                }
                let slack = range.wrapping_sub(visible);
                let thumb = (visible.wrapping_mul(track) / range).max(cap * 2);
                self.upd_with(thumb, |s, v| s.thumb_len = v);
                pos = (self.rd(|s| s.value).wrapping_sub(min).wrapping_mul(track - thumb).wrapping_add(slack / 2))
                    / slack;
            } else {
                self.upd_with(track, |s, v| s.thumb_len = v);
                pos = 0;
            }
        } else {
            self.upd_with(0, |s, v| s.thumb_len = v);
            pos = 0;
        }
        self.upd_with(pos, |s, v| s.thumb_pos = v);
    }

    /// Hit-tests window coordinates and returns the part under the point, or 0 outside the bar.
    pub fn pick_part(&self, x: i32, y: i32) -> u8 {
        if self.rd(|s| s.dirty) & DIRTY_POSITIONS != 0 {
            self.calc_positions();
        }
        if x < 0 || y < 0 || self.width() <= x || self.height() <= y {
            return part::NONE;
        }
        let (c, len) = if self.rd(|s| s.orientation) == 0 { (x, self.width()) } else { (y, self.height()) };
        let arrow = self.rd(|s| s.arrow_size);
        if arrow > c {
            return part::ARROW_PREVIOUS;
        }
        let thumb_start = self.rd(|s| s.thumb_pos) + arrow;
        if thumb_start > c {
            return part::PAGE_PREVIOUS;
        }
        if thumb_start + self.rd(|s| s.thumb_len) > c {
            return part::THUMB;
        }
        if len - arrow > c { part::PAGE_NEXT } else { part::ARROW_NEXT }
    }

    fn set_image_slot(
        &self,
        slot: &RefCell<Option<Rc<dyn BufferInterface>>>,
        image: Option<Rc<dyn BufferInterface>>,
    ) -> bool {
        self.upd_with(self.rd(|s| s.dirty) | DIRTY_IMAGE_SIZES | DIRTY_POSITIONS, |s, v| s.dirty = v);
        let same = match (&*slot.borrow(), &image) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = std::mem::replace(&mut *slot.borrow_mut(), image);
            drop(old);
        }
        self.invalidate_self_and_parents();
        true
    }

    fn assign_if_different(slot: &RefCell<Option<Rc<dyn BufferInterface>>>, image: Option<Rc<dyn BufferInterface>>) {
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

    fn paint_flat(&self) {
        let Some(dc) = self.win.draw_context_ref() else { return };
        let w = self.width();
        let h = self.height();
        let a = self.rd(|s| s.arrow_size);
        let pos = self.rd(|s| s.thumb_pos);
        let len = self.rd(|s| s.thumb_len);
        // `prev` is the -0x70 rectangle, `next` the -0x60 one: vertical up
        // and down arrows. In horizontal mode the -0x70 rectangle is the
        // right arrow and the -0x60 one the left arrow, yet the hover and
        // pressed tests and the triangles are the vertical ones (the
        // original's flat horizontal look highlights the opposite arrow and
        // points both arrows up/down).
        let (prev, next, track, thumb) = if self.rd(|s| s.orientation) != 0 {
            (
                Rect::new(0, 0, w, a),
                Rect::new(0, h - a, w, h),
                Rect::new(0, a, w, h - a),
                Rect::new(0, pos + a, w, len + pos + a),
            )
        } else {
            (
                Rect::new(w - a, 0, w, h),
                Rect::new(0, 0, a, h),
                Rect::new(a, 0, w - a, h),
                Rect::new(a + pos, 0, a + pos + len, h),
            )
        };
        let enabled = self.win.flags() & ENABLED != 0;
        let hover = self.rd(|s| s.hover_part);
        let pressed = self.rd(|s| s.pressed_part);
        if !enabled {
            vs::draw_raised_rect(&*dc, &next, flat::DISABLED, true);
            vs::draw_raised_rect(&*dc, &prev, flat::DISABLED, true);
        } else if hover == part::ARROW_PREVIOUS {
            vs::draw_raised_rect(&*dc, &next, flat::NORMAL, true);
            if pressed == part::ARROW_PREVIOUS {
                vs::draw_raised_rect(&*dc, &prev, flat::PRESSED, false);
            } else {
                vs::draw_raised_rect(&*dc, &prev, flat::HOVER, true);
            }
        } else if hover == part::ARROW_NEXT {
            vs::draw_raised_rect(&*dc, &prev, flat::NORMAL, true);
            if pressed == part::ARROW_NEXT {
                vs::draw_raised_rect(&*dc, &next, flat::PRESSED, false);
            } else {
                vs::draw_raised_rect(&*dc, &next, flat::HOVER, true);
            }
        } else {
            vs::draw_raised_rect(&*dc, &next, flat::NORMAL, true);
            vs::draw_raised_rect(&*dc, &prev, flat::NORMAL, true);
        }
        dc.set_color(flat::ARROW);
        let pw = prev.right - prev.left;
        let pq = (prev.bottom - prev.top) / 4;
        let up = [
            (pw / 2 + prev.left).to_f32_lossy(),
            (prev.top + pq).to_f32_lossy(),
            (prev.left + pw / 4).to_f32_lossy(),
            (prev.bottom - pq).to_f32_lossy(),
            (prev.right - pw / 4).to_f32_lossy(),
            (prev.bottom - pq).to_f32_lossy(),
        ];
        dc.draw(drawing_op::FILL_TRI, &up);
        let nw = next.right - next.left;
        let nq = (next.bottom - next.top) / 4;
        let down = [
            (nw / 2 + next.left).to_f32_lossy(),
            (next.bottom - nq).to_f32_lossy(),
            (next.right - nw / 4).to_f32_lossy(),
            (nq + next.top).to_f32_lossy(),
            (nw / 4 + next.left).to_f32_lossy(),
            (nq + next.top).to_f32_lossy(),
        ];
        dc.draw(drawing_op::FILL_TRI, &down);
        dc.set_color(flat::TRACK);
        dc.fill(&track);
        if !enabled {
            dc.set_color(flat::THUMB_DISABLED);
            dc.fill(&thumb);
        } else if pressed == part::THUMB {
            vs::draw_raised_rect(&*dc, &thumb, flat::PRESSED, false);
        } else if hover == part::THUMB {
            vs::draw_raised_rect(&*dc, &thumb, flat::HOVER, true);
        } else {
            vs::draw_raised_rect(&*dc, &thumb, flat::NORMAL, true);
        }
    }

    /// The column (vertical) or row (horizontal) offset of an arrow cell:
    /// 0 disabled, 1 at rest, 2 hovered, 3 hovered and pressed.
    fn arrow_cells(&self, q: i32) -> (i32, i32) {
        if self.win.flags() & ENABLED == 0 {
            return (0, 0);
        }
        match self.rd(|s| s.hover_part) {
            part::ARROW_NEXT => {
                let next = if self.rd(|s| s.pressed_part) == part::ARROW_NEXT { q * 3 } else { q << 1 };
                (q, next)
            }
            part::ARROW_PREVIOUS => {
                let prev = if self.rd(|s| s.pressed_part) == part::ARROW_PREVIOUS { q * 3 } else { q << 1 };
                (prev, q)
            }
            _ => (q, q),
        }
    }

    fn thumb_cell(&self, q: i32) -> i32 {
        if self.win.flags() & ENABLED == 0 {
            0
        } else if self.rd(|s| s.pressed_part) == part::THUMB {
            q * 3
        } else {
            q << u32::from(self.rd(|s| s.hover_part) == part::THUMB)
        }
    }

    fn paint_images_vertical(&self) {
        let Some(dc) = self.win.draw_context_ref() else { return };
        let a = self.rd(|s| s.arrow_size);
        let h = self.height();
        let arrows = self.arrows_image.borrow().clone();
        if let Some(img) = arrows.as_ref() {
            let q = (img.width() >> 2).cast_signed();
            let (prev_col, next_col) = self.arrow_cells(q);
            let mut dst = Rect::new(0, 0, q, a);
            let src = Rect::new(prev_col, 0, prev_col + q, a);
            dc.blt(img, &src, &dst);
            let src = Rect::new(next_col, a, next_col + q, a + a);
            let y = h - a;
            dst = Rect::new(0, y, dst.right - dst.left, dst.bottom + (y - dst.top));
            dc.blt(img, &src, &dst);
        }
        let container = self.container_image.borrow().clone();
        if let Some(img) = container.as_ref() {
            let cw = img.width().cast_signed();
            let ch = img.height().cast_signed();
            let cap = self.rd(|s| s.container_cap);
            dc.blt(img, &Rect::new(0, 0, cw, cap), &Rect::new(0, a, cw, cap + a));
            let end = h - a;
            dc.blt(img, &Rect::new(0, ch - cap, cw, ch), &Rect::new(0, end - cap, cw, end));
            let start = cap + a;
            dc.blt_tiled(img, &Rect::new(0, cap, cw, ch - cap), &Rect::new(0, start, cw, h - start), 0, 0);
        }
        let thumb = self.thumb_image.borrow().clone();
        if let Some(img) = thumb.as_ref() {
            let q = (img.width() >> 2).cast_signed();
            let th = img.height().cast_signed();
            let col = self.thumb_cell(q);
            let cap = self.rd(|s| s.thumb_cap);
            let start = self.rd(|s| s.thumb_pos) + a;
            dc.blt(img, &Rect::new(col, 0, col + q, cap), &Rect::new(0, start, q, cap + start));
            let end = self.rd(|s| s.thumb_pos) + a + self.rd(|s| s.thumb_len);
            dc.blt(img, &Rect::new(col, th - cap, col + q, th), &Rect::new(0, end - cap, q, end));
            let start = self.rd(|s| s.thumb_pos) + a;
            dc.blt_tiled(
                img,
                &Rect::new(col, cap, col + q, th - cap),
                &Rect::new(0, start + cap, q, self.rd(|s| s.thumb_len) - cap + start),
                0,
                0,
            );
        }
    }

    fn paint_images_horizontal(&self) {
        let Some(dc) = self.win.draw_context_ref() else { return };
        let a = self.rd(|s| s.arrow_size);
        let w = self.width();
        let arrows = self.arrows_image.borrow().clone();
        if let Some(img) = arrows.as_ref() {
            let q = (img.height() >> 2).cast_signed();
            let (prev_row, next_row) = self.arrow_cells(q);
            let mut dst = Rect::new(0, 0, a, q);
            let src = Rect::new(0, prev_row, a, prev_row + q);
            dc.blt(img, &src, &dst);
            let src = Rect::new(a, next_row, a + a, next_row + q);
            let x = w - a;
            dst = Rect::new(x, 0, dst.right + (x - dst.left), dst.bottom - dst.top);
            dc.blt(img, &src, &dst);
        }
        let container = self.container_image.borrow().clone();
        if let Some(img) = container.as_ref() {
            let cw = img.width().cast_signed();
            let ch = img.height().cast_signed();
            let cap = self.rd(|s| s.container_cap);
            dc.blt(img, &Rect::new(0, 0, cap, ch), &Rect::new(a, 0, cap + a, ch));
            let end = w - a;
            dc.blt(img, &Rect::new(cw - cap, 0, cw, ch), &Rect::new(end - cap, 0, end, ch));
            let start = cap + a;
            dc.blt_tiled(img, &Rect::new(cap, 0, cw - cap, ch), &Rect::new(start, 0, w - start, ch), 0, 0);
        }
        let thumb = self.thumb_image.borrow().clone();
        if let Some(img) = thumb.as_ref() {
            let tw = img.width().cast_signed();
            let q = (img.height() >> 2).cast_signed();
            let row = self.thumb_cell(q);
            let cap = self.rd(|s| s.thumb_cap);
            let start = a + self.rd(|s| s.thumb_pos);
            dc.blt(img, &Rect::new(0, row, cap, row + q), &Rect::new(start, 0, cap + start, q));
            let end = self.rd(|s| s.thumb_len) + a + self.rd(|s| s.thumb_pos);
            dc.blt(img, &Rect::new(tw - cap, row, tw, row + q), &Rect::new(end - cap, 0, end, q));
            let start = self.rd(|s| s.thumb_pos) + a;
            dc.blt_tiled(
                img,
                &Rect::new(cap, row, tw - cap, row + q),
                &Rect::new(start + cap, 0, self.rd(|s| s.thumb_len) - cap + start, q),
                0,
                0,
            );
        }
    }

    fn start_repeat(&self) {
        // The window handle is the object `start_periodic` keeps alive.
        let keep = self.win.this().map(crate::rz::KeepAlive::Win);
        self.repeat_timer.start_periodic(REPEAT_DELAY_MS, keep);
    }
}

impl WinInterface for WinScrollbar2 {
    // Interfaces are checked in a fixed order, then the base window's interfaces are checked.
    crate::win_interface_ids! { WinScrollbar2 { dyn WinScrollbar2Interface } }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::Scrollbar2(self))
    }
    crate::impl_win_plumbing!(win);

    /// The repeat message moves the bar while the cursor is over the pressed arrow or track part, bypassing the message filters. Anything else goes to the base window's `do_message`.
    fn do_message(&self, m: &mut Message) -> bool {
        let page = self.page_step();
        if m.msg_type != MSG_REPEAT {
            return win::base::do_message(self, m);
        }
        let v = self.rd(|s| s.value);
        let hover = self.rd(|s| s.hover_part);
        match self.rd(|s| s.pressed_part) {
            part::ARROW_PREVIOUS if hover == part::ARROW_PREVIOUS => {
                self.set_value(v.wrapping_sub(self.rd(|s| s.increment_delta)), true);
            }
            part::PAGE_PREVIOUS if hover == part::PAGE_PREVIOUS => {
                self.set_value(v.wrapping_sub(page), true);
            }
            part::PAGE_NEXT if hover == part::PAGE_NEXT => {
                self.set_value(page.wrapping_add(v), true);
            }
            part::ARROW_NEXT if hover == part::ARROW_NEXT => {
                self.set_value(self.rd(|s| s.increment_delta).wrapping_add(v), true);
            }
            _ => {}
        }
        true
    }

    /// Runs once: sets up the timer callback. If neither arrows nor container are set, loads the default system bitmaps (each assigned only when it differs). Then computes the image sizes and runs the base init.
    fn init(&self) -> bool {
        if !vs::get_init_flag(self) {
            let weak = self.win.this().map(|w| Rc::downgrade(&w));
            self.repeat_timer.set_callback_function(Some(Box::new(move || {
                let Some(w) = weak.as_ref().and_then(std::rc::Weak::upgrade) else { return };
                if let Some(sb) = as_scrollbar2(&*w) {
                    sb.timer_callback();
                }
            })));
            // WCM() is used without a null check in the original.
            if let Some(wcm) = services::wcm() {
                let none_set = self.arrows_image.borrow().is_none() && self.container_image.borrow().is_none();
                if none_set {
                    let vertical = self.rd(|s| s.orientation) == 1;
                    let id = if vertical { bmp::ARROWS_VERTICAL } else { bmp::ARROWS_HORIZONTAL };
                    Self::assign_if_different(&self.arrows_image, wcm.system_bmp(id));
                    let id = if vertical { bmp::CONTAINER_VERTICAL } else { bmp::CONTAINER_HORIZONTAL };
                    Self::assign_if_different(&self.container_image, wcm.system_bmp(id));
                    let id = if vertical { bmp::THUMB_VERTICAL } else { bmp::THUMB_HORIZONTAL };
                    Self::assign_if_different(&self.thumb_image, wcm.system_bmp(id));
                }
            }
            self.calc_image_sizes();
        }
        win::base::init(self)
    }

    /// Stops the timer, drops its callback and the images, then runs the base shutdown.
    fn shutdown(&self) -> bool {
        self.repeat_timer.stop();
        self.repeat_timer.set_callback_function(None);
        let a = self.arrows_image.borrow_mut().take();
        drop(a);
        let c = self.container_image.borrow_mut().take();
        drop(c);
        let t = self.thumb_image.borrow_mut().take();
        drop(t);
        win::base::shutdown(self)
    }

    /// The extent across the bar is the minimum size when it is known (height for horizontal, width for vertical).
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        if self.rd(|s| s.dirty) & DIRTY_IMAGE_SIZES != 0 {
            self.calc_image_sizes();
        }
        let (mut r, mut b) = (r, b);
        if self.rd(|s| s.orientation) == 0 {
            if self.rd(|s| s.min_height) != 0 {
                b = self.rd(|s| s.min_height) + t;
            }
        } else if self.rd(|s| s.min_width) != 0 {
            r = self.rd(|s| s.min_width) + l;
        }
        win::base::set_area(self, l, t, r, b);
        self.upd_with(self.rd(|s| s.dirty) | DIRTY_POSITIONS, |s, v| s.dirty = v);
    }

    fn on_paint(&self) -> bool {
        if self.rd(|s| s.dirty) & DIRTY_POSITIONS != 0 {
            self.calc_positions();
        }
        if !self.any_image() {
            self.paint_flat();
        } else if self.rd(|s| s.orientation) != 0 {
            self.paint_images_vertical();
        } else {
            self.paint_images_horizontal();
        }
        true
    }
    /// Only in Avenue (live play): the paint is pure once the part positions are current (while they are stale
    /// the paint recalculates them first). Then hashes everything it reads: the value and range, the page and step
    /// sizes, the part sizes and positions, the orientation, the hovered and pressed parts, the arrow, container
    /// and thumb images and the fill colour.
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use crate::controls::paint_hash;
        use std::hash::Hash;
        if self.rd(|s| s.dirty) & DIRTY_POSITIONS != 0 {
            return false;
        }
        self.rd(|s| {
            (s.value, s.minimum, s.maximum, s.visible_range, s.page_overlap, s.increment_delta).hash(h);
            (s.arrow_size, s.container_cap, s.container_half, s.thumb_cap, s.thumb_half).hash(h);
            (s.min_width, s.min_height, s.thumb_pos, s.thumb_len, s.drag_offset).hash(h);
            (s.dirty, s.orientation, s.hover_part, s.pressed_part).hash(h);
        });
        paint_hash::buffer(self.arrows_image.borrow().as_ref(), h);
        paint_hash::buffer(self.container_image.borrow().as_ref(), h);
        paint_hash::buffer(self.thumb_image.borrow().as_ref(), h);
        self.get_fill_color_rgb().hash(h);
        true
    }

    /// Captures the mouse. Arrows and the track move once and start the 300 ms repeat timer. The thumb records the grab offset.
    /// Returns false.
    fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        let p = self.pick_part(x, y);
        let page = self.page_step();
        if !vs::set_capture(self) {
            return false;
        }
        let v = self.rd(|s| s.value);
        match p {
            part::ARROW_PREVIOUS => {
                self.set_value(v.wrapping_sub(self.rd(|s| s.increment_delta)), true);
                self.start_repeat();
            }
            part::PAGE_PREVIOUS => {
                self.set_value(v.wrapping_sub(page), true);
                self.start_repeat();
            }
            part::PAGE_NEXT => {
                self.set_value(page.wrapping_add(v), true);
                self.start_repeat();
            }
            part::ARROW_NEXT => {
                self.set_value(v.wrapping_add(self.rd(|s| s.increment_delta)), true);
                self.start_repeat();
            }
            part::THUMB => {
                let c = if self.rd(|s| s.orientation) == 0 { x } else { y };
                self.upd_with(c - self.rd(|s| s.thumb_pos), |s, v| s.drag_offset = v);
            }
            _ => {}
        }
        self.upd_with(p, |s, v| s.pressed_part = v);
        self.invalidate_self_and_parents();
        false
    }

    /// Releases capture, clears the press, picks the hovered part, and stops the timer.
    fn on_mouse_up_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        if !vs::am_capturing(self) {
            return false;
        }
        vs::release_capture(self);
        self.upd_with(part::NONE, |s, v| s.pressed_part = v);
        let p = self.pick_part(x, y);
        self.upd_with(p, |s, v| s.hover_part = v);
        self.invalidate_self_and_parents();
        self.repeat_timer.stop();
        false
    }

    /// Tracks the hovered part, including while an arrow or the track is held.
    /// A thumb drag sets the value to `(cursor - grab) * (range - visible) / (track - thumb)`. This is not offset by the minimum.
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        let pressed = self.rd(|s| s.pressed_part);
        if !vs::am_capturing(self) || pressed.wrapping_sub(1) < 4 {
            let p = self.pick_part(x, y);
            if p != self.rd(|s| s.hover_part) {
                self.upd_with(p, |s, v| s.hover_part = v);
                self.invalidate_self_and_parents();
            }
            return false;
        }
        if pressed != part::THUMB || self.rd(|s| s.thumb_len) <= 0 {
            return false;
        }
        let range = self.rd(|s| s.maximum).wrapping_sub(self.rd(|s| s.minimum));
        let range = if range < 0 { 0 } else { range };
        let len = if self.rd(|s| s.orientation) == 0 { self.width() } else { self.height() };
        let track = len - self.rd(|s| s.thumb_len) - (self.rd(|s| s.arrow_size) << 1);
        if track > 0 {
            let slack = range.wrapping_sub(self.rd(|s| s.visible_range));
            let slack = if slack < 0 { 0 } else { slack };
            let c = if self.rd(|s| s.orientation) == 0 { x } else { y };
            let v = (c.wrapping_sub(self.rd(|s| s.drag_offset))).wrapping_mul(slack) / track;
            self.set_value(v, true);
        } else {
            self.set_value(0, true);
        }
        false
    }

    /// Forgets the hovered part when not capturing.
    fn on_mouse_exit(&self, _next: Option<&WinRef>) -> bool {
        if vs::am_capturing(self) || self.rd(|s| s.hover_part) == part::NONE {
            return false;
        }
        self.upd_with(part::NONE, |s, v| s.hover_part = v);
        self.invalidate_self_and_parents();
        false
    }
}

/// The scrollbar interface (IID 1262672467), in the order of its method table.
/// Getters, which always return true, return the value.
pub trait WinScrollbar2Interface: WinInterface {
    /// Returns this scrollbar as its base window interface (`as_igzwin`).
    fn as_igzwin(&self) -> &dyn WinInterface;
    /// Sets the orientation.
    fn set_orientation(&self, o: i32) -> bool;
    /// Gets the orientation.
    fn get_orientation(&self) -> i32;
    /// Sets the value, taking a notify flag.
    fn set_value(&self, value: i32, notify: bool) -> bool;
    /// Gets the value.
    fn get_value(&self) -> i32;
    /// Gets the value, returned through an out-parameter.
    fn value_ref(&self) -> i32;
    /// Sets the minimum value.
    fn set_minimum_value(&self, v: i32) -> bool;
    /// Gets the minimum value, returned through an out-parameter.
    fn get_minimum_value(&self) -> i32;
    /// Sets the maximum value.
    fn set_maximum_value(&self, v: i32) -> bool;
    /// Gets the maximum value, returned through an out-parameter.
    fn get_maximum_value(&self) -> i32;
    /// Sets the visible range.
    fn set_visible_range(&self, v: i32) -> bool;
    /// Gets the visible range, returned through an out-parameter.
    fn get_visible_range(&self) -> i32;
    /// Sets the page overlap range.
    fn set_page_overlap_range(&self, v: i32) -> bool;
    /// Gets the page overlap range, returned through an out-parameter.
    fn get_page_overlap_range(&self) -> i32;
    /// Sets the increment delta.
    fn set_increment_delta(&self, v: i32) -> bool;
    fn get_increment_delta(&self) -> i32;
    fn set_arrows_image(&self, image: Option<Rc<dyn BufferInterface>>) -> bool;
    fn get_arrows_image(&self) -> Option<Rc<dyn BufferInterface>>;
    fn set_container_image(&self, image: Option<Rc<dyn BufferInterface>>) -> bool;
    fn get_container_image(&self) -> Option<Rc<dyn BufferInterface>>;
    fn set_thumb_image(&self, image: Option<Rc<dyn BufferInterface>>) -> bool;
    fn get_thumb_image(&self) -> Option<Rc<dyn BufferInterface>>;
    /// Gets the minimum size, as (width, height).
    fn get_minimum_size(&self) -> (i32, i32);
}
framework::interface_id!(dyn WinScrollbar2Interface = IID_IGZWINSCROLLBAR2);

impl WinScrollbar2Interface for WinScrollbar2 {
    fn as_igzwin(&self) -> &dyn WinInterface {
        self
    }
    /// Does nothing when given 1 or when the orientation is unchanged, so a horizontal bar can never become vertical again.
    /// Otherwise stores the low byte and marks sizes and positions stale.
    fn set_orientation(&self, o: i32) -> bool {
        if o == 1 || i32::from(self.rd(|s| s.orientation)) == o {
            return true;
        }
        self.upd_with(self.rd(|s| s.dirty) | DIRTY_IMAGE_SIZES | DIRTY_POSITIONS, |s, v| s.dirty = v);
        self.upd_with(o.trunc::<u8>(), |s, v| s.orientation = v);
        true
    }
    fn get_orientation(&self) -> i32 {
        i32::from(self.rd(|s| s.orientation))
    }
    /// Clamps the value to `max - visible`, then to the minimum. If it changes, marks positions stale, invalidates self and parents, and stores it.
    /// With `notify` set on an initialised window, sends `{1262673095, this, GetID(), value}` to the notification target.
    fn set_value(&self, value: i32, notify: bool) -> bool {
        let min = self.rd(|s| s.minimum);
        let hi = self.rd(|s| s.maximum).wrapping_sub(self.rd(|s| s.visible_range));
        let mut v = if hi > value { value } else { hi };
        if v < min {
            v = min;
        }
        if v == self.rd(|s| s.value) {
            return true;
        }
        self.upd_with(self.rd(|s| s.dirty) | DIRTY_POSITIONS, |s, v| s.dirty = v);
        self.invalidate_self_and_parents();
        self.upd_with(v, |s, v| s.value = v);
        if !notify || !vs::get_init_flag(self) {
            return true;
        }
        let id = self.get_id();
        vs::send_to_notification_target(
            self,
            MSG_VALUE_CHANGED,
            self.win.handle(),
            u64::from(id),
            i64::from(v).cast_unsigned(),
        );
        true
    }
    fn get_value(&self) -> i32 {
        self.rd(|s| s.value)
    }
    fn value_ref(&self) -> i32 {
        self.rd(|s| s.value)
    }
    /// When the minimum changes, calls `set_value(value, true)` to re-clamp, then marks positions stale and invalidates self and parents.
    fn set_minimum_value(&self, v: i32) -> bool {
        if self.rd(|s| s.minimum) == v {
            return true;
        }
        self.upd_with(v, |s, v| s.minimum = v);
        self.set_value(self.rd(|s| s.value), true);
        self.upd_with(self.rd(|s| s.dirty) | DIRTY_POSITIONS, |s, v| s.dirty = v);
        self.invalidate_self_and_parents();
        true
    }
    fn get_minimum_value(&self) -> i32 {
        self.rd(|s| s.minimum)
    }
    fn set_maximum_value(&self, v: i32) -> bool {
        if self.rd(|s| s.maximum) == v {
            return true;
        }
        self.upd_with(v, |s, v| s.maximum = v);
        self.set_value(self.rd(|s| s.value), true);
        self.upd_with(self.rd(|s| s.dirty) | DIRTY_POSITIONS, |s, v| s.dirty = v);
        self.invalidate_self_and_parents();
        true
    }
    fn get_maximum_value(&self) -> i32 {
        self.rd(|s| s.maximum)
    }
    /// A negative visible range becomes 0. When the range changes, behaves as `set_minimum_value`.
    fn set_visible_range(&self, v: i32) -> bool {
        let v = if v >= 0 { v } else { 0 };
        if self.rd(|s| s.visible_range) == v {
            return true;
        }
        self.upd_with(v, |s, v| s.visible_range = v);
        self.set_value(self.rd(|s| s.value), true);
        self.upd_with(self.rd(|s| s.dirty) | DIRTY_POSITIONS, |s, v| s.dirty = v);
        self.invalidate_self_and_parents();
        true
    }
    fn get_visible_range(&self) -> i32 {
        self.rd(|s| s.visible_range)
    }
    fn set_page_overlap_range(&self, v: i32) -> bool {
        self.upd_with(if v >= 0 { v } else { 0 }, |s, v| s.page_overlap = v);
        true
    }
    fn get_page_overlap_range(&self) -> i32 {
        self.rd(|s| s.page_overlap)
    }
    fn set_increment_delta(&self, v: i32) -> bool {
        self.upd_with(if v >= 0 { v } else { 0 }, |s, v| s.increment_delta = v);
        true
    }
    fn get_increment_delta(&self) -> i32 {
        self.rd(|s| s.increment_delta)
    }
    fn set_arrows_image(&self, image: Option<Rc<dyn BufferInterface>>) -> bool {
        self.set_image_slot(&self.arrows_image, image)
    }
    fn get_arrows_image(&self) -> Option<Rc<dyn BufferInterface>> {
        self.arrows_image.borrow().clone()
    }
    fn set_container_image(&self, image: Option<Rc<dyn BufferInterface>>) -> bool {
        self.set_image_slot(&self.container_image, image)
    }
    fn get_container_image(&self) -> Option<Rc<dyn BufferInterface>> {
        self.container_image.borrow().clone()
    }
    fn set_thumb_image(&self, image: Option<Rc<dyn BufferInterface>>) -> bool {
        self.set_image_slot(&self.thumb_image, image)
    }
    fn get_thumb_image(&self) -> Option<Rc<dyn BufferInterface>> {
        self.thumb_image.borrow().clone()
    }
    fn get_minimum_size(&self) -> (i32, i32) {
        if self.rd(|s| s.dirty) & DIRTY_IMAGE_SIZES != 0 {
            self.calc_image_sizes();
        }
        (self.rd(|s| s.min_width), self.rd(|s| s.min_height))
    }
}

/// The concrete [`WinScrollbar2`] behind a window, when the window is one.
pub fn as_scrollbar2(w: &dyn WinInterface) -> Option<&WinScrollbar2> {
    crate::win_class_as!(w, Scrollbar2)
}

// Registered through `add_cls`, whose function-pointer type returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create() -> Option<WinObject> {
    Some(WinObject::Win(WinScrollbar2::new()))
}

/// Registers the constructor under class id 1262672477.
pub fn register() {
    com::add_cls(CLSID_GZWIN_SCROLLBAR2, create);
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<SbState>();
    }

    #[test]
    fn default_state_matches_constructor() {
        let s = SbState::new();
        assert_eq!((s.value, s.minimum, s.maximum), (0, 0, 256));
        assert_eq!((s.visible_range, s.page_overlap, s.increment_delta), (16, 1, 1));
        assert_eq!(s.thumb_len, 1);
        assert_eq!(s.dirty, 0);
        assert_eq!(s.orientation, orientation::VERTICAL.trunc::<u8>());
        assert_eq!((s.hover_part, s.pressed_part), (part::NONE, part::NONE));
    }

    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let sb = WinScrollbar2::construct();
        sb.upd_with(42, |s, v| s.value = v);
        assert_eq!(sb.rd(|s| s.value), 42);
        sb.upd_with(sb.rd(|s| s.dirty) | DIRTY_POSITIONS, |s, v| s.dirty = v);
        assert_eq!(sb.rd(|s| s.dirty) & DIRTY_POSITIONS, DIRTY_POSITIONS);
    }
}
