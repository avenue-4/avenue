//! A thumb that moves along a track, horizontally (direction 1) or vertically (direction 2).
//! The value is kept as a fraction of the range (`percentage`). Dragging sends -2005855325 while the value changes and -2005855324 when the button is released. This is the base of the scrollbar.
//! Object model: the window slots this class overrides are in its `WinInterface` impl. The slots it adds are split into two traits: [`WinSliderInterface`] (the slider interface, IID 556945927) and [`SliderClass`] (the class-only slots).
//! The bodies are free functions in [`base`] that take `this: &dyn SliderClass` (the most derived object), the same way [`win::base`] works for the window. The scrollbar embeds [`WinSlider`], reuses these functions, and overrides the slots its own vtable overrides (`GetValue`, `SetValue`, `SetImage`, `CalculateAllMetrics`). Calls the slider makes through the vtable therefore reach the scrollbar's versions.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::math::Rect;

use super::value_support as vs;
use crate::com::{self, WinObject};
use crate::draw::BufferInterface;
use crate::flags::ACCEPT_FOCUS;
use crate::ids;
use crate::message::msg;
use crate::script_props::{self, ScriptParam};
use crate::win::{self, WinInterface, WinRef, Window};
use framework::cast::*;

/// Registered as class 556945928 when the COM director is constructed.
pub const CLSID_GZWIN_SLIDER: u32 = ids::CLSID_GZWIN_SLIDER;
/// Querying interface ID 556945927 returns the `WinSliderInterface` interface.
pub const IID_IGZWINSLIDER: u32 = ids::IID_IGZWINSLIDER;

/// `SetValue` and `SetPercentage` send `SendMsg(target, 3, -2005855325, GetID(), 0)` after every change.
pub const NOTIFY_VALUE_CHANGED: u32 = 0x8871_13A3;
/// Sends `SendMsg(target, 3, -2005855324, GetID(), 0)` when a drag ends.
pub const NOTIFY_VALUE_FINAL: u32 = 0x8871_13A4;

/// Orientation of the slider track: 1 is horizontal, 2 is vertical.
pub mod direction {
    /// The thumb moves along x (GetThumbWidth/Height default to `GetH()`).
    pub const HORIZONTAL: i32 = 1;
    /// The thumb moves along y; the ctor default.
    pub const VERTICAL: i32 = 2;
}

/// With a null image, the cell rect is reset to `{0, 0, 16, 16}`.
pub const DEFAULT_IMAGE_RECT: Rect = Rect { left: 0, top: 0, right: 16, bottom: 16 };

/// The WinSlider data (0x1A8 bytes; offsets in the comments).
pub struct WinSlider {
    pub win: Window,
    /// The slider orientation, set to 2 by the constructor.
    pub(crate) direction: Cell<i32>,
    pub(crate) minimum: Cell<i32>,
    /// The upper end of the range, set to 32 by the constructor.
    pub(crate) maximum: Cell<i32>,
    /// The value as a fraction of the range.
    pub(crate) percentage: Cell<f32>,
    /// The thumb origin at 0 %.
    pub(crate) track_start: Cell<i32>,
    /// The thumb origin along the track.
    pub(crate) thumb_pos: Cell<i32>,
    /// The thumb origin at 100 %.
    pub(crate) track_end: Cell<i32>,
    /// The inset of both track ends, set to 0 by the constructor.
    pub(crate) track_inset: Cell<i32>,
    /// The thumb rectangle in window coordinates.
    pub(crate) thumb_rect: Cell<Rect>,
    /// Re-entrancy guard for `SetValue` / `SetPercentage`.
    pub(crate) in_set_value: Cell<bool>,
    /// The cells of the image: start cap, track, end cap, thumb.
    pub(crate) image: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// The first image cell; not set by the constructor, so 0 here.
    pub(crate) image_rect: Cell<Rect>,
}

impl WinSlider {
    /// Constructed with the slider's own dispatch in place, including when it is embedded as the base of a scrollbar. Its `SetArea(0, 0, 32, 96)` therefore runs the slider's `CalculateAllMetrics`.
    pub fn construct() -> WinSlider {
        let s = WinSlider {
            win: Window::new(),
            direction: Cell::new(direction::VERTICAL),
            minimum: Cell::new(0),
            maximum: Cell::new(32),
            percentage: Cell::new(0.0),
            track_start: Cell::new(0),
            thumb_pos: Cell::new(0),
            track_end: Cell::new(0),
            track_inset: Cell::new(0),
            thumb_rect: Cell::new(Rect::new(0, 0, 0, 0)),
            in_set_value: Cell::new(false),
            image: RefCell::new(None),
            image_rect: Cell::new(Rect::new(0, 0, 0, 0)),
        };
        // `f141 &= 0x7f`: no keyboard focus.
        s.win.set_flags_raw(s.win.flags() & !ACCEPT_FOCUS);
        // The constructor calls the slider's `set_area` directly, not through dynamic dispatch.
        base::set_area(&s, 0, 0, 32, 96);
        s
    }

    /// Constructs a new slider wrapped in `Rc`.
    pub fn new() -> Rc<WinSlider> {
        win::finish_new(Self::construct())
    }

    /// The cell rectangle of the image.
    pub fn image_rect(&self) -> Rect {
        self.image_rect.get()
    }

    /// The thumb rectangle.
    pub fn thumb_rect(&self) -> Rect {
        self.thumb_rect.get()
    }

    /// Track start / thumb origin / track end.
    pub fn track(&self) -> (i32, i32, i32) {
        (self.track_start.get(), self.thumb_pos.get(), self.track_end.get())
    }

    /// The value fraction.
    pub fn percentage(&self) -> f32 {
        self.percentage.get()
    }
}

/// WinSliderInterface (IID 556945927), in the order of its vtable (offsets of
/// the interface vtable; the class slot is in parentheses).
pub trait WinSliderInterface: WinInterface {
    /// The WinSlider data of the object.
    fn slider(&self) -> &WinSlider;
    /// The object as the slider class (for [`base`] calls).
    fn as_slider_class(&self) -> &dyn SliderClass;

    /// Returns this window as an `WinInterface`.
    fn as_igzwin(&self) -> &dyn WinInterface {
        self.as_win()
    }
    /// Returns the current value.
    fn get_value(&self) -> i32 {
        base::get_value(self.as_slider_class())
    }
    /// Sets the value.
    fn set_value(&self, value: i32) -> bool {
        base::set_value(self.as_slider_class(), value)
    }
    /// Sets the minimum value.
    fn set_minimum_value(&self, value: i32) {
        base::set_minimum_value(self.as_slider_class(), value);
    }
    /// Returns the minimum value.
    fn get_minimum_value(&self) -> i32 {
        self.slider().minimum.get()
    }
    /// Sets the maximum value.
    fn set_maximum_value(&self, value: i32) {
        base::set_maximum_value(self.as_slider_class(), value);
    }
    /// Returns the maximum value.
    fn get_maximum_value(&self) -> i32 {
        self.slider().maximum.get()
    }
    /// Sets the direction. It is stored only.
    fn set_direction(&self, d: i32) {
        self.slider().direction.set(d);
    }
    /// Returns the direction.
    fn get_direction(&self) -> i32 {
        self.slider().direction.get()
    }
    /// Sets the image and, optionally, its rectangle.
    fn set_image(&self, image: Option<Rc<dyn BufferInterface>>, rect: Option<&Rect>) -> bool {
        base::set_image(self.as_slider_class(), image, rect)
    }
    /// Returns the image and its rectangle; always reports success.
    fn get_image(&self) -> (Option<Rc<dyn BufferInterface>>, Rect) {
        let s = self.slider();
        (s.image.borrow().clone(), s.image_rect.get())
    }
}
framework::interface_id!(dyn WinSliderInterface = IID_IGZWINSLIDER);

/// The class slots WinSlider adds after the interface ones.
pub trait SliderClass: WinSliderInterface {
    /// The cursor position as a fraction of the track.
    fn cursor_position_to_percentage(&self, x: i32, y: i32) -> f32 {
        base::cursor_position_to_percentage(self.as_slider_class(), x, y)
    }
    /// Recalculates the thumb position.
    fn calculate_thumb_position(&self) {
        base::calculate_thumb_position(self.as_slider_class());
    }
    /// Recalculates all metrics.
    fn calculate_all_metrics(&self) {
        base::calculate_all_metrics(self.as_slider_class());
    }
    /// Returns the thumb width.
    fn get_thumb_width(&self) -> i32 {
        base::get_thumb_width(self.as_slider_class())
    }
    /// Returns the thumb height.
    fn get_thumb_height(&self) -> i32 {
        base::get_thumb_height(self.as_slider_class())
    }
    /// Sets the value fraction.
    fn set_percentage(&self, p: f32) -> bool {
        base::set_percentage(self.as_slider_class(), p)
    }
}

/// The WinSlider implementations. `this` is the most derived object;
/// calls the original makes through the vtable are trait calls on it.
pub mod base {
    use super::*;

    /// Answers interface ID 556945927 here and passes other IDs on to the base window.
    /// The class's IID table is the [`win_interface_ids!`](crate::win_interface_ids) list. Derived classes whose query-interface chains to this one use it.
    pub fn query_interface(iid: u32) -> bool {
        <WinSlider as crate::win::WinInterface>::class_interface_ids().contains(&iid)
    }

    /// Calls `CalculateAllMetrics` the first time, then the window's `init`.
    pub fn init(this: &dyn SliderClass) -> bool {
        if !vs::get_init_flag(this.as_win()) {
            this.calculate_all_metrics();
        }
        win::base::init(this.as_win())
    }

    /// Releases the image, then calls the window's `shutdown`.
    pub fn shutdown(this: &dyn SliderClass) -> bool {
        let old = this.slider().image.borrow_mut().take();
        drop(old);
        win::base::shutdown(this.as_win())
    }

    /// With an image, the extent across the track comes from the image cell: direction 2 fixes the width and direction 1 fixes the height. Any other direction skips the base window's `set_area`.
    /// Then `CalculateAllMetrics` is called through the vtable.
    pub fn set_area(this: &dyn SliderClass, l: i32, t: i32, r: i32, b: i32) {
        let s = this.slider();
        let has_image = s.image.borrow().is_some();
        if has_image {
            let ir = s.image_rect.get();
            match s.direction.get() {
                direction::VERTICAL => win::base::set_area(this.as_win(), l, t, ir.right + l - ir.left, b),
                direction::HORIZONTAL => win::base::set_area(this.as_win(), l, t, r, ir.bottom + t - ir.top),
                _ => {}
            }
        } else {
            win::base::set_area(this.as_win(), l, t, r, b);
        }
        this.calculate_all_metrics();
    }

    /// Flat paint: fills the area with the fill colour, draws a line along the track in the inverted colour, and draws the thumb in the inverted colour.
    pub fn slider_paint_flat(this: &dyn SliderClass) -> bool {
        let Some(dc) = this.win().draw_context_ref() else { return true };
        let s = this.slider();
        dc.set_color(this.get_fill_color_rgb());
        let a = this.get_area_to_draw_to();
        dc.fill(&a);
        dc.set_color(!this.get_fill_color_rgb());
        let inset = s.track_inset.get();
        if s.direction.get() == direction::HORIZONTAL {
            let x1 = a.left + inset;
            let y1 = this.get_h() / 2 + a.top;
            let x2 = a.right - inset;
            let y2 = this.get_h() / 2 + a.top;
            dc.line(x1, y1, x2, y2);
        } else {
            let x1 = this.get_w() / 2 + a.left;
            let y1 = inset + a.top;
            let x2 = a.right - this.get_w() / 2;
            let y2 = a.bottom - 1 - inset;
            dc.line(x1, y1, x2, y2);
        }
        let tr = s.thumb_rect.get();
        let l = a.left + tr.left;
        let t = a.top + tr.top;
        let r = this.get_thumb_width() + l;
        let b = this.get_thumb_height() + t;
        dc.fill(&Rect::new(l, t, r, b));
        true
    }

    /// Bitmap paint: draws the start cap, a tiled track, the end cap and the thumb, using consecutive cells of the image laid out along the direction.
    /// A direction other than 1 or 2 draws only the start cap.
    pub fn slider_paint_bmp(this: &dyn SliderClass) -> bool {
        let Some(dc) = this.win().draw_context_ref() else { return true };
        let s = this.slider();
        let Some(img) = s.image.borrow().clone() else { return true };
        let ir = s.image_rect.get();
        let a = this.get_area_to_draw_to();
        let mut src = ir;
        let mut dst = Rect::new(ir.left + a.left, ir.top + a.top, ir.right + a.left, ir.bottom + a.top);
        dc.blt(&img, &src, &dst);
        match s.direction.get() {
            direction::VERTICAL => {
                let h = ir.bottom - ir.top;
                src.top += h;
                src.bottom += h;
                dst.top = dst.bottom;
                dst.bottom = a.bottom - h;
                dc.blt_tiled(&img, &src, &dst, 0, 0);
                src.top += h;
                src.bottom += h;
                dst.top = dst.bottom;
                dst.bottom = a.bottom;
                dc.blt(&img, &src, &dst);
                src.top += h;
                src.bottom += h;
            }
            direction::HORIZONTAL => {
                let w = ir.right - ir.left;
                src.left += w;
                src.right += w;
                dst.left += w;
                dst.right = a.right - w;
                dc.blt_tiled(&img, &src, &dst, 0, 0);
                src.left += w;
                src.right += w;
                dst.left = dst.right;
                dst.right = a.right;
                dc.blt(&img, &src, &dst);
                src.left += w;
                src.right += w;
            }
            _ => return true,
        }
        let tr = s.thumb_rect.get();
        let thumb = Rect::new(
            ir.left + a.left + tr.left,
            ir.top + a.top + tr.top,
            ir.right + a.left + tr.left,
            ir.bottom + a.top + tr.top,
        );
        dc.blt(&img, &src, &thumb);
        true
    }

    pub fn on_paint(this: &dyn SliderClass) -> bool {
        let has_image = this.slider().image.borrow().is_some();
        if has_image {
            slider_paint_bmp(this);
        } else {
            slider_paint_flat(this);
        }
        true
    }

    /// Only in Avenue (live play): [`on_paint`] is pure. Hashes everything it reads: the direction, the range,
    /// the value as a fraction, the track ends and inset, the thumb rectangle and size, the image strip with its
    /// first cell and the fill colour.
    pub fn paint_state(this: &dyn SliderClass, h: &mut std::hash::DefaultHasher) -> bool {
        use crate::controls::paint_hash;
        use std::hash::Hash;
        let s = this.slider();
        (s.direction.get(), s.minimum.get(), s.maximum.get(), s.in_set_value.get()).hash(h);
        paint_hash::f32_bits(s.percentage.get(), h);
        (s.track_start.get(), s.thumb_pos.get(), s.track_end.get(), s.track_inset.get()).hash(h);
        paint_hash::rect(&s.thumb_rect.get(), h);
        (this.get_thumb_width(), this.get_thumb_height()).hash(h);
        paint_hash::rect(&s.image_rect.get(), h);
        paint_hash::buffer(s.image.borrow().as_ref(), h);
        this.get_fill_color_rgb().hash(h);
        true
    }

    /// Captures the mouse, then sets the percentage from the cursor position.
    pub fn on_mouse_down_l(this: &dyn SliderClass, x: i32, y: i32, _flags: u32) -> bool {
        if !vs::set_capture(this.as_win()) {
            return false;
        }
        let p = this.cursor_position_to_percentage(x, y);
        this.set_percentage(p);
        true
    }

    /// Releases the mouse, sets the percentage from the cursor position, then sends the final notification -2005855324.
    pub fn on_mouse_up_l(this: &dyn SliderClass, x: i32, y: i32, _flags: u32) -> bool {
        if !vs::am_capturing(this.as_win()) {
            return false;
        }
        vs::release_capture(this.as_win());
        let p = this.cursor_position_to_percentage(x, y);
        this.set_percentage(p);
        vs::send_command(this.as_win(), NOTIFY_VALUE_FINAL);
        true
    }

    /// While the mouse is captured, sets the percentage from the cursor position.
    pub fn on_mouse_move(this: &dyn SliderClass, x: i32, y: i32, _flags: u32) -> bool {
        if !vs::am_capturing(this.as_win()) {
            return false;
        }
        let p = this.cursor_position_to_percentage(x, y);
        this.set_percentage(p);
        true
    }

    /// Forwards key-down to the target: `SendMsg(target, 5, key, flags, 0)`.
    pub fn on_key_down(this: &dyn SliderClass, key: u32, flags: u32) -> bool {
        vs::send_to_notification_target(this.as_win(), msg::KEY_DOWN, u64::from(key), u64::from(flags), 0)
    }

    /// Forwards key-up to the target: `SendMsg(target, 6, key, flags, 0)`.
    pub fn on_key_up(this: &dyn SliderClass, key: u32, flags: u32) -> bool {
        vs::send_to_notification_target(this.as_win(), msg::KEY_UP, u64::from(key), u64::from(flags), 0)
    }

    /// Takes the cursor position minus half a thumb, clamps it to the track, and converts it to a fraction of `track_end - track_start - 2 * inset`.
    pub fn cursor_position_to_percentage(this: &dyn SliderClass, x: i32, y: i32) -> f32 {
        let s = this.slider();
        let end = s.track_end.get();
        let start = s.track_start.get();
        let (thumb, pos) = if s.direction.get() == direction::HORIZONTAL {
            (this.get_thumb_width(), x)
        } else {
            (this.get_thumb_height(), y)
        };
        let mut pos = pos.wrapping_sub(thumb / 2);
        let (lo, hi) = if end < start { (end, start) } else { (start, end) };
        if lo >= pos {
            pos = lo;
        }
        if hi <= pos {
            pos = hi;
        }
        let start = s.track_start.get();
        let end = s.track_end.get();
        let inset = s.track_inset.get();
        let span = end.wrapping_sub(start).wrapping_sub(inset.wrapping_add(inset));
        pos.wrapping_sub(start).to_f32_lossy() / span.to_f32_lossy()
    }

    /// Sets the track ends. Horizontal: from the inset to `W - thumb - inset`. Vertical: from `H - thumb - inset` down to the inset, so 0% is at the bottom.
    /// Then recalculates the thumb position and invalidates self and parents.
    pub fn calculate_all_metrics(this: &dyn SliderClass) {
        let s = this.slider();
        if s.direction.get() == direction::HORIZONTAL {
            s.track_start.set(s.track_inset.get());
            let end = this.get_w().wrapping_sub(this.get_thumb_width()).wrapping_sub(s.track_inset.get());
            s.track_end.set(end);
        } else {
            let h = this.get_h().wrapping_sub(this.get_thumb_height());
            let inset = s.track_inset.get();
            s.track_start.set(h.wrapping_sub(inset));
            s.track_end.set(inset);
        }
        this.calculate_thumb_position();
        this.invalidate_self_and_parents();
    }

    /// Places the thumb origin from the fraction (truncated), centred across the track.
    pub fn calculate_thumb_position(this: &dyn SliderClass) {
        let s = this.slider();

        let horizontal = if s.maximum.get() == s.minimum.get() {
            s.thumb_pos.set(s.track_start.get());
            s.direction.get() == direction::HORIZONTAL
        } else if s.direction.get() == direction::HORIZONTAL {
            let start = s.track_start.get();
            let span = s.track_end.get().wrapping_sub(start);
            s.thumb_pos.set(vs::cvttss2si(span.to_f32_lossy() * s.percentage.get()).wrapping_add(start));
            true
        } else {
            let start = s.track_start.get();
            let span = start.wrapping_sub(s.track_end.get());
            s.thumb_pos.set(start.wrapping_sub(vs::cvttss2si(span.to_f32_lossy() * s.percentage.get())));
            false
        };
        let (l, t, r, b);
        if horizontal {
            let pos = s.thumb_pos.get();
            l = pos;
            r = this.get_thumb_width() + pos;
            t = this.get_h() / 2 - this.get_thumb_height() / 2;
            b = this.get_thumb_height() + t;
        } else {
            l = this.get_w() / 2 - this.get_thumb_width() / 2;
            r = this.get_thumb_width() + l;
            let pos = s.thumb_pos.get();
            t = pos;
            b = this.get_thumb_height() + pos;
        }
        s.thumb_rect.set(Rect::new(l, t, r, b));
    }

    /// Returns `((max - min) * percentage + 0.5) as i32 + min`, which rounds the scaled fraction to the nearest value and offsets it by the minimum.
    pub fn get_value(this: &dyn SliderClass) -> i32 {
        let s = this.slider();
        let min = s.minimum.get();
        let range = s.maximum.get().wrapping_sub(min);
        vs::cvttss2si(range.to_f32_lossy() * s.percentage.get() + 0.5).wrapping_add(min)
    }

    /// Refused while a set is already running, or when `GetValue` (through the vtable) already returns `value`.
    /// The value is clamped to the maximum, then to the minimum, and stored as a fraction. Then the thumb position is recalculated, the value-changed notification -2005855325 is sent, and self and parents are invalidated.
    pub fn set_value(this: &dyn SliderClass, value: i32) -> bool {
        let s = this.slider();
        if s.in_set_value.get() {
            return false;
        }
        s.in_set_value.set(true);
        if this.get_value() == value {
            s.in_set_value.set(false);
            return false;
        }
        let max = s.maximum.get();
        let mut v = if max <= value { max } else { value };
        let min = s.minimum.get();
        if v < min {
            v = min;
        }
        s.percentage.set(v.wrapping_sub(min).to_f32_lossy() / max.wrapping_sub(min).to_f32_lossy());
        this.calculate_thumb_position();
        vs::send_command(this.as_win(), NOTIFY_VALUE_CHANGED);
        s.in_set_value.set(false);
        this.invalidate_self_and_parents();
        true
    }

    /// Refused while a set is already running, or when the fraction is unchanged.
    /// The fraction is clamped with min/max operations (a NaN passes through), then handled as in `SetValue`.
    pub fn set_percentage(this: &dyn SliderClass, p: f32) -> bool {
        let s = this.slider();
        if s.in_set_value.get() {
            return false;
        }
        s.in_set_value.set(true);
        if s.percentage.get() == p {
            s.in_set_value.set(false);
            return false;
        }
        let lo = if 0.0 > p { 0.0 } else { p };
        let v = if 1.0 < lo { 1.0 } else { lo };
        s.percentage.set(v);
        this.calculate_thumb_position();
        vs::send_command(this.as_win(), NOTIFY_VALUE_CHANGED);
        s.in_set_value.set(false);
        this.invalidate_self_and_parents();
        true
    }

    /// Recalculates all metrics and invalidates self and parents. No notification is sent, and the fraction is kept.
    pub fn set_minimum_value(this: &dyn SliderClass, value: i32) {
        this.slider().minimum.set(value);
        this.calculate_all_metrics();
        this.invalidate_self_and_parents();
    }

    pub fn set_maximum_value(this: &dyn SliderClass, value: i32) {
        this.slider().maximum.set(value);
        this.calculate_all_metrics();
        this.invalidate_self_and_parents();
    }

    /// The image's area (or `rect`) gives the first cell: a quarter of the width for direction 1, or a quarter of the height for direction 2. Then `SetH` and `SetW` are set to the cell's extent.
    /// The cell keeps the area's origin, but its extent subtracts that origin again (`SetH(height - top)`, `SetW(width - left)`).
    /// A null image resets the cell to `{0, 0, 16, 16}`. Any other direction returns false.
    // The trait method `set_image` hands the image over by value.
    #[allow(clippy::needless_pass_by_value, reason = "public API shared with other crates; signature kept")]
    pub fn set_image(this: &dyn SliderClass, image: Option<Rc<dyn BufferInterface>>, rect: Option<&Rect>) -> bool {
        let s = this.slider();
        let old = std::mem::replace(&mut *s.image.borrow_mut(), image.clone());
        drop(old);
        let mut area = Rect::new(0, 0, 0, 0);
        match image.as_ref() {
            None => s.image_rect.set(DEFAULT_IMAGE_RECT),
            Some(img) => area = img.get_buffer_area(),
        }
        if let Some(r) = rect {
            area = *r;
        }
        let has_image = image.is_some();
        match s.direction.get() {
            direction::HORIZONTAL => {
                if has_image {
                    s.image_rect.set(Rect::new(
                        area.left,
                        area.top,
                        (area.right - area.left) / 4,
                        area.bottom - area.top,
                    ));
                }
                let ir = s.image_rect.get();
                this.set_h(ir.bottom - ir.top);
                true
            }
            direction::VERTICAL => {
                if has_image {
                    s.image_rect.set(Rect::new(
                        area.left,
                        area.top,
                        area.right - area.left,
                        (area.bottom - area.top) / 4,
                    ));
                }
                let ir = s.image_rect.get();
                this.set_w(ir.right - ir.left);
                true
            }
            _ => false,
        }
    }

    /// Returns the image cell's width. Without an image, returns `GetH()` for direction 1 or `GetW()` otherwise.
    pub fn get_thumb_width(this: &dyn SliderClass) -> i32 {
        let s = this.slider();
        let has_image = s.image.borrow().is_some();
        if has_image {
            let r = s.image_rect.get();
            return r.right - r.left;
        }
        if s.direction.get() == direction::HORIZONTAL { this.get_h() } else { this.get_w() }
    }

    /// Returns the image cell's height. Without an image, returns `GetH()` for direction 1 or `GetW()` otherwise.
    pub fn get_thumb_height(this: &dyn SliderClass) -> i32 {
        let s = this.slider();
        let has_image = s.image.borrow().is_some();
        if has_image {
            let r = s.image_rect.get();
            return r.bottom - r.top;
        }
        if s.direction.get() == direction::HORIZONTAL { this.get_h() } else { this.get_w() }
    }
}

impl WinInterface for WinSlider {
    // The interface lookup in its compare order (tools/sc4skel.py WinSlider --faces), then Window's.
    crate::win_interface_ids! { WinSlider { dyn WinSliderInterface } }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::Slider(self))
    }
    crate::impl_win_plumbing!(win);

    fn init(&self) -> bool {
        base::init(self)
    }
    fn shutdown(&self) -> bool {
        base::shutdown(self)
    }
    // This overrides the rectangle form of the area setter with the same body as the
    // default window version, which calls the four-coordinate form.
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        base::set_area(self, l, t, r, b);
    }
    fn on_paint(&self) -> bool {
        base::on_paint(self)
    }
    /// Only in Avenue (live play): see [`base::paint_state`].
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        base::paint_state(self, h)
    }
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        base::on_key_down(self, key, flags)
    }
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        base::on_key_up(self, key, flags)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        base::on_mouse_down_l(self, x, y, flags)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, flags: u32) -> bool {
        base::on_mouse_up_l(self, x, y, flags)
    }
    fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool {
        base::on_mouse_move(self, x, y, flags)
    }
}

impl WinSliderInterface for WinSlider {
    fn slider(&self) -> &WinSlider {
        self
    }
    fn as_slider_class(&self) -> &dyn SliderClass {
        self
    }
}

impl SliderClass for WinSlider {}

/// The slider interface of a window: a slider, or a scrollbar (whose slider interface carries
/// the scrollbar's overrides).
pub fn as_slider(w: &dyn WinInterface) -> Option<&dyn WinSliderInterface> {
    match w.win_class()? {
        crate::win::WinClass::Slider(s) => Some(s),
        crate::win::WinClass::Scrollbar(s) => Some(s),
        _ => None,
    }
}

// The class factory table requires this `Option`-returning signature.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create() -> Option<WinObject> {
    Some(WinObject::Win(WinSlider::new()))
}

/// Registers the slider class under ID 556945928.
pub fn register() {
    com::add_cls(CLSID_GZWIN_SLIDER, create);
    // sInterpretVocab: InterpretPropertiesWin* by the control IID.
    crate::script_props::register_interpreter(IID_IGZWINSLIDER, interpret_properties);
}

/// Script property IDs read by `InterpretPropertiesWinSlider` (and the
/// scrollbar's).
pub mod props {
    /// `value` (sint32), applied in the second pass.
    pub const VALUE: u32 = 1034;
    /// `range` coords `(a,b)`: SetMaximumValue(max), SetMinimumValue(min).
    pub const RANGE: u32 = 3072;
    /// orientation (uint32): 3075 → direction 2, anything else → 1.
    pub const ORIENTATION: u32 = 3073;
    /// The orientation value meaning "vertical".
    pub const ORIENTATION_VERTICAL: u32 = 3075;
    /// `image` string `{group,instance}` (hex).
    pub const IMAGE: u32 = 61462;
    /// `imagerect` rect `(l,t,r,b)`.
    pub const IMAGE_RECT: u32 = 61464;
    /// The window parameter that keeps the image's resource key.
    pub const PARAM_IMAGE_KEY: u32 = 0x6B4B_CBD4;
}

/// Applies the slider's script properties to a window. When `pre` is true, it applies range, orientation and image. When false, it applies the value.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(s) = as_slider(&**win) else { return };
    if !pre {
        if let Some(v) = script_props::get_property_i32(params, props::VALUE) {
            s.set_value(v);
        }
        return;
    }
    if let Some((a, b)) = script_props::get_property_coords(params, props::RANGE) {
        let (lo, hi) = if a > b { (b, a) } else { (a, b) };
        s.set_maximum_value(hi);
        s.set_minimum_value(lo);
    }
    if let Some(o) = script_props::get_property_u32(params, props::ORIENTATION) {
        s.set_direction(if o == props::ORIENTATION_VERTICAL { direction::VERTICAL } else { direction::HORIZONTAL });
    }
    if let Some(text) = script_props::get_property_string(params, props::IMAGE) {
        let (n, group, instance) = vs::scan_hex_pair(text);
        if n == 2 {
            let buf = vs::load_buffer(group, instance);
            if let Some(b) = buf.as_ref() {
                match script_props::get_property_rect(params, props::IMAGE_RECT) {
                    Some(r) => s.set_image(Some(b.clone()), Some(&r)),
                    None => s.set_image(Some(b.clone()), None),
                };
            }
            vs::set_resource_key_param(&**win, props::PARAM_IMAGE_KEY, vs::RESOURCE_TYPE_UI_IMAGE, group, instance);
            vs::set_gzwin_image(&**win, group, instance, 0);
        }
    }
}
