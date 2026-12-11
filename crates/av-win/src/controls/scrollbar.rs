//! A [`WinSlider`] with a button at each end. Pressing a button moves one line, pressing the track moves one page. Holding repeats every 201 ms while the window repaints; the repeat is driven from [`on_paint`], not by a timer callback. Orientation 1 is horizontal, 2 is vertical, and any other value is stored as 0.
//! The object answers three interfaces in the interface lookup: [`WinScrollbarInterface`] for IID 1630689837, [`WinSliderInterface`] for IID 556945927 (whose `GetValue`, `SetValue` and `SetImage` are the scrollbar's), and `WinInterface`. The slider part reuses the slider's code. This class overrides `GetValue`, `SetValue`, `SetImage` and `CalculateAllMetrics` from the slider, plus `gz_paint` and the three left-button mouse handlers.
//! Notifications are the slider's (type 3, `-2005855325` with the ID, after every value change). No final notification is sent on mouse up.

use std::cell::Cell;
use std::rc::Rc;

use framework::math::Rect;

use super::slider::{self, SliderClass, WinSlider, WinSliderInterface, direction};
use super::value_support::{self as vs, Timer, timer_units};
use crate::com::{self, WinObject};
use crate::draw::BufferInterface;
use crate::flags::ACCEPT_FOCUS;
use crate::ids;
use crate::script_props::{self, ScriptParam};
use crate::win::{self, WinInterface, WinRef};
use framework::cast::*;

/// Class ID 1630689838 is registered with the creation function.
pub const CLSID_GZWIN_SCROLLBAR: u32 = ids::CLSID_GZWIN_SCROLLBAR;
/// Answers IID 1630689837 with the [`WinScrollbarInterface`] interface; other IIDs are delegated to the slider's query.
pub const IID_IGZWINSCROLLBAR: u32 = ids::IID_IGZWINSCROLLBAR;

/// A held button or track repeats once at least this many milliseconds have passed.
pub const REPEAT_MS: u32 = 201;

/// The image strip holds 12 cells: 6 for the horizontal look, then 6 for the vertical one.
pub const IMAGE_CELLS: i32 = 12;

/// Result of hit-testing the cursor position on the scrollbar.
pub mod hit {
    /// Outside the window.
    pub const NONE: i32 = 0;
    /// The previous button (left / top).
    pub const LINE_PREVIOUS: i32 = 1;
    /// The next button (right / bottom).
    pub const LINE_NEXT: i32 = 2;
    /// The track before the thumb.
    pub const PAGE_PREVIOUS: i32 = 3;
    /// The track after the thumb.
    pub const PAGE_NEXT: i32 = 4;
    /// The thumb.
    pub const THUMB: i32 = 5;
}

/// Orientation values accepted by the set and get orientation accessors.
pub mod orientation {
    pub const NONE: i32 = 0;
    pub const HORIZONTAL: i32 = 1;
    pub const VERTICAL: i32 = 2;
}

/// The WinScrollbar data.
pub struct WinScrollbar {
    pub slider: WinSlider,
    /// Number of line steps across the range (constructor: max - min)
    line_count: Cell<u32>,
    /// Number of page steps across the range (constructor: max - min)
    page_count: Cell<u32>,
    /// Timer, in milliseconds, for the auto-repeat
    repeat_timer: Timer,
    /// Part hit by the press (0 when released)
    pressed_part: Cell<i32>,
    /// Whether the cursor is still over the pressed part (constructor: 1)
    over_pressed_part: Cell<bool>,
}

impl WinScrollbar {
    /// Builds the slider part first, using the slider's vtable, so that setting its area runs the slider's metric calculation. The scrollbar fields are set afterwards. Metrics are not recalculated here.
    pub fn construct() -> WinScrollbar {
        let slider = WinSlider::construct();
        let sb = WinScrollbar {
            slider,
            line_count: Cell::new(0),
            page_count: Cell::new(0),
            repeat_timer: Timer::new(timer_units::MILLISECONDS),
            pressed_part: Cell::new(hit::NONE),
            over_pressed_part: Cell::new(true),
        };
        let w = &sb.slider.win;
        w.set_flags_raw(w.flags() & !ACCEPT_FOCUS);
        let range = sb.slider.maximum.get().wrapping_sub(sb.slider.minimum.get()).cast_unsigned();
        sb.page_count.set(range);
        sb.line_count.set(range);
        sb.slider.track_inset.set(0);
        sb
    }

    /// Allocates a new scrollbar and returns it in an `Rc`.
    pub fn new() -> Rc<WinScrollbar> {
        win::finish_new(Self::construct())
    }

    /// The part pressed by the last mouse down.
    pub fn pressed_part(&self) -> i32 {
        self.pressed_part.get()
    }

    /// Whether the cursor is over the pressed part.
    pub fn is_over_pressed_part(&self) -> bool {
        self.over_pressed_part.get()
    }

    // Inherent forwards for the methods both interfaces declare, so calls
    // on the concrete type are not ambiguous.

    /// Returns this scrollbar as an [`WinInterface`].
    pub fn as_igzwin(&self) -> &dyn WinInterface {
        self
    }
    /// Returns the current slider value.
    pub fn get_value(&self) -> i32 {
        WinScrollbarInterface::get_value(self)
    }
    /// Sets the scrollbar's value.
    pub fn set_value(&self, value: i32) -> bool {
        WinScrollbarInterface::set_value(self, value)
    }
    pub fn get_image(&self, rect: &mut Rect, image: &mut Option<Rc<dyn BufferInterface>>, extra: &mut i32) -> bool {
        WinScrollbarInterface::get_image(self, rect, image, extra)
    }

    /// Moves the value back by one line: `set_value(get_value() - (max - min) /
    /// line_count` (unsigned division), nothing when `line_count` is 0.
    pub fn move_line_previous(&self) {
        let n = self.line_count.get();
        if n == 0 {
            return;
        }
        let step = (self.range().cast_unsigned() / n).cast_signed();
        let v = WinSliderInterface::get_value(self);
        WinSliderInterface::set_value(self, v.wrapping_sub(step));
    }

    pub fn move_line_next(&self) {
        let n = self.line_count.get();
        if n == 0 {
            return;
        }
        let step = (self.range().cast_unsigned() / n).cast_signed();
        let v = WinSliderInterface::get_value(self);
        WinSliderInterface::set_value(self, v.wrapping_add(step));
    }

    /// Moves the value back by one page: `set_value(get_value() - (max + 1 - min) /
    /// page_count`, nothing when `page_count` is 0.
    pub fn move_page_previous(&self) {
        let n = self.page_count.get();
        if n == 0 {
            return;
        }
        let step = (self.range_plus_one().cast_unsigned() / n).cast_signed();
        let v = WinSliderInterface::get_value(self);
        WinSliderInterface::set_value(self, v.wrapping_sub(step));
    }

    pub fn move_page_next(&self) {
        let n = self.page_count.get();
        if n == 0 {
            return;
        }
        let step = (self.range_plus_one().cast_unsigned() / n).cast_signed();
        let v = WinSliderInterface::get_value(self);
        WinSliderInterface::set_value(self, v.wrapping_add(step));
    }

    fn range(&self) -> i32 {
        self.slider.maximum.get().wrapping_sub(self.slider.minimum.get())
    }

    fn range_plus_one(&self) -> i32 {
        self.slider.maximum.get().wrapping_add(1).wrapping_sub(self.slider.minimum.get())
    }

    /// `None` outside the window, else the part under the point along
    /// the orientation (1 is horizontal, anything else vertical).
    pub fn cursor_position_hit_test(&self, x: i32, y: i32) -> Option<i32> {
        if !self.is_point_in_window_window_coordinates(x, y) {
            return None;
        }
        let thumb = self.slider.thumb_pos.get();
        Some(if self.slider.direction.get() == direction::HORIZONTAL {
            let btn = self.get_prev_next_button_width();
            if btn > x {
                hit::LINE_PREVIOUS
            } else if thumb > x {
                hit::PAGE_PREVIOUS
            } else if thumb + self.get_thumb_width() > x {
                hit::THUMB
            } else if self.get_w() - btn > x {
                hit::PAGE_NEXT
            } else {
                hit::LINE_NEXT
            }
        } else {
            let btn = self.get_prev_next_button_height();
            if btn > y {
                hit::LINE_PREVIOUS
            } else if thumb > y {
                hit::PAGE_PREVIOUS
            } else if thumb + self.get_thumb_height() > y {
                hit::THUMB
            } else if self.get_h() - btn > y {
                hit::PAGE_NEXT
            } else {
                hit::LINE_NEXT
            }
        })
    }

    /// Same as the thumb width: `get_thumb_width()`.
    pub fn get_prev_next_button_width(&self) -> i32 {
        self.get_thumb_width()
    }

    /// Same as the thumb height: `get_thumb_height()`.
    pub fn get_prev_next_button_height(&self) -> i32 {
        self.get_thumb_height()
    }

    /// Current line: 0 with a single line, else
    /// `(get_value() - min) * (line_count - 1) / (max - min)` in floats,
    /// truncated through a 64-bit conversion.
    pub fn get_current_line(&self) -> u32 {
        Self::current_step(self, self.line_count.get())
    }

    /// Value of line n: `min + (max - min) * n / (line_count - 1)`
    /// in floats; min with a single line.
    pub fn get_value_of_given_line(&self, n: u32) -> i32 {
        Self::value_of_step(self, self.line_count.get(), n)
    }

    pub fn get_current_page(&self) -> u32 {
        Self::current_step(self, self.page_count.get())
    }

    pub fn get_value_of_given_page(&self, n: u32) -> i32 {
        Self::value_of_step(self, self.page_count.get(), n)
    }

    fn current_step(&self, count: u32) -> u32 {
        if count == 1 {
            return 0;
        }
        let range = self.range();
        let v = WinSliderInterface::get_value(self).wrapping_sub(self.slider.minimum.get());
        let steps = count.wrapping_sub(1).to_f32_lossy();
        vs::cvttss2si64(steps * v.to_f32_lossy() / range.to_f32_lossy()).trunc::<u32>()
    }

    fn value_of_step(&self, count: u32, n: u32) -> i32 {
        let min = self.slider.minimum.get();
        if count == 1 {
            return min;
        }
        let range = self.slider.maximum.get().wrapping_sub(min);
        let steps = count.wrapping_sub(1).to_f32_lossy();
        min.wrapping_add(vs::cvttss2si(range.to_f32_lossy() * n.to_f32_lossy() / steps))
    }

    /// Paints the bitmap look: six cells of the cell width, laid out horizontally in the image. The previous button uses cell 1 while pressed, the thumb uses cell 2, the track uses cell 3 and is tiled, and the next button uses cell 4, or cell 5 while pressed.
    fn scrollbar_paint_bmp(&self) -> bool {
        let Some(dc) = self.win().draw_context_ref() else { return true };
        let s = &self.slider;
        let Some(img) = s.image.borrow().clone() else { return true };
        let cell = s.image_rect.get();
        let w = cell.right - cell.left;
        let a = self.get_area_to_draw_to();
        let pressed = self.pressed_part.get();
        let mut src = cell;
        let move_to = |r: Rect, x: i32, y: i32| Rect::new(x, y, r.right + (x - r.left), r.bottom + (y - r.top));
        if pressed == hit::LINE_PREVIOUS {
            src.left += w;
            src.right += w;
        }
        let mut dst = move_to(cell, a.left, a.top);
        dc.blt(&img, &src, &dst);
        src = cell;
        src.left += 3 * w;
        src.right += 3 * w;
        if s.direction.get() == direction::HORIZONTAL {
            dst.left = dst.right;
            dst.right = a.right - w;
        } else {
            dst.top = dst.bottom;
            dst.bottom = cell.top - cell.bottom + a.bottom;
        }
        dc.blt_tiled(&img, &src, &dst, 0, 0);
        src = cell;
        let next = if pressed == hit::LINE_NEXT { 5 * w } else { 4 * w };
        src.left += next;
        src.right += next;
        if s.direction.get() == direction::HORIZONTAL {
            dst.left = dst.right;
            dst.right = a.right;
        } else {
            dst.top = dst.bottom;
            dst.bottom = a.bottom;
        }
        dc.blt(&img, &src, &dst);
        src = cell;
        src.left += 2 * w;
        src.right += 2 * w;
        let thumb = s.thumb_rect.get();
        let dst = if s.direction.get() == direction::HORIZONTAL {
            move_to(cell, a.left + thumb.left, a.top)
        } else {
            move_to(cell, a.left, a.top + thumb.top)
        };
        dc.blt(&img, &src, &dst);
        true
    }

    /// Paints the flat look: buttons and thumb in the fill colour, the track in the inverted fill colour.
    fn scrollbar_paint_flat(&self) -> bool {
        let tw = self.get_thumb_width();
        let th = self.get_thumb_height();
        let dir = self.slider.direction.get();
        let Some(dc) = self.win().draw_context_ref() else { return true };
        dc.set_color(self.get_fill_color_rgb());
        let a = self.get_area_to_draw_to();
        if dir == direction::HORIZONTAL {
            dc.fill(&Rect::new(a.left, a.top, a.left + tw, a.top + th));
            let right = a.right - tw;
            dc.set_color(!self.get_fill_color_rgb());
            dc.fill(&Rect::new(a.left + tw, a.top, right, a.top + th));
            dc.set_color(self.get_fill_color_rgb());
            dc.fill(&Rect::new(right, a.top, a.right, a.top + th));
            let l = a.left + self.slider.thumb_rect.get().left;
            dc.fill(&Rect::new(l, a.top, tw + l, th + a.top));
        } else {
            dc.fill(&Rect::new(a.left, a.top, a.left + tw, a.top + th));
            let bottom = a.bottom - th;
            dc.set_color(!self.get_fill_color_rgb());
            dc.fill(&Rect::new(a.left, a.top + th, a.left + tw, bottom));
            dc.set_color(self.get_fill_color_rgb());
            dc.fill(&Rect::new(a.left, bottom, a.left + tw, a.bottom));
            let t = a.top + self.slider.thumb_rect.get().top;
            dc.fill(&Rect::new(a.left, t, tw + a.left, th + t));
        }
        true
    }

    fn move_for_part(&self, part: i32) {
        match part {
            hit::LINE_PREVIOUS => self.move_line_previous(),
            hit::LINE_NEXT => self.move_line_next(),
            hit::PAGE_PREVIOUS => self.move_page_previous(),
            hit::PAGE_NEXT => self.move_page_next(),
            _ => {}
        }
    }

    /// The cell is a twelfth of the image (or `rect`) wide and as high as it. Direction 1 sets the height; direction 2 sets the width and moves the cell to the second half of the strip. A null image only clears the image and returns true. Any other direction returns false.
    fn set_image_impl(&self, image: Option<Rc<dyn BufferInterface>>, rect: Option<&Rect>) -> bool {
        let s = &self.slider;
        let old = std::mem::replace(&mut *s.image.borrow_mut(), image.clone());
        drop(old);
        let Some(img) = image else { return true };
        let area = match rect {
            Some(r) => *r,
            None => img.get_buffer_area(),
        };
        let cell_w = (area.right - area.left) / IMAGE_CELLS;
        s.image_rect.set(Rect::new(area.left, area.top, cell_w + area.left, area.bottom));
        match s.direction.get() {
            direction::HORIZONTAL => {
                self.set_h(area.bottom - area.top);
                true
            }
            direction::VERTICAL => {
                self.set_w(cell_w);
                let shift = cell_w * 6;
                let r = s.image_rect.get();
                s.image_rect.set(Rect::new(r.left + shift, r.top, r.right + shift, r.bottom));
                true
            }
            _ => false,
        }
    }

    /// Lays out the track between the two buttons. `track_start` is the button size, and `track_end` is the extent minus the button size minus the thumb, so 0% is at the left or top. The thumb position is then recalculated without invalidating the window.
    fn calculate_all_metrics_impl(&self) {
        let s = &self.slider;
        let end = if s.direction.get() == direction::HORIZONTAL {
            s.track_start.set(self.get_prev_next_button_width());
            self.get_w().wrapping_sub(self.get_prev_next_button_width()).wrapping_sub(self.get_thumb_width())
        } else {
            s.track_start.set(self.get_prev_next_button_height());
            self.get_h().wrapping_sub(self.get_prev_next_button_height()).wrapping_sub(self.get_thumb_height())
        };
        s.track_end.set(end);
        self.calculate_thumb_position();
    }
}

impl WinInterface for WinScrollbar {
    // Interface lookup, checked in order: the scrollbar's own interfaces first, then the base window's.
    crate::win_interface_ids! { WinScrollbar { dyn WinScrollbarInterface, dyn crate::controls::slider::WinSliderInterface } }
    fn scrollbar_ops_face(&self) -> Option<&dyn crate::controls::text_edit::WinScrollbarOps> {
        Some(self)
    }
    fn grid_scrollbar_face(&self) -> Option<&dyn crate::controls::grid::GridScrollbar> {
        Some(self)
    }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::Scrollbar(self))
    }
    crate::impl_win_plumbing!(slider.win);

    fn init(&self) -> bool {
        slider::base::init(self)
    }
    fn shutdown(&self) -> bool {
        slider::base::shutdown(self)
    }
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        slider::base::set_area(self, l, t, r, b);
    }
    /// While a button or the track is captured with the cursor over it, the move repeats once [`REPEAT_MS`] has passed, restarting the timer and keeping the window dirty. Then paints.
    fn on_paint(&self) -> bool {
        let part = self.pressed_part.get();
        if vs::am_capturing(self) && self.over_pressed_part.get() && (part.cast_unsigned()).wrapping_sub(1) <= 3 {
            if self.repeat_timer.get_elapsed_time() >= REPEAT_MS {
                self.move_for_part(self.pressed_part.get());
                self.repeat_timer.restart();
            }
            self.invalidate_self_and_parents();
        }
        let has_image = self.slider.image.borrow().is_some();
        if has_image {
            self.scrollbar_paint_bmp();
        } else {
            self.scrollbar_paint_flat();
        }
        true
    }
    /// Only in Avenue (live play): the paint is pure except while the scrollbar holds the mouse (a held button or
    /// track repeats its move inside the paint). Otherwise hashes everything it reads: the slider part (direction,
    /// range, thumb, image strip, fill colour), the pressed part and whether the cursor is over it (and the line
    /// and page counts, kept with them).
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use std::hash::Hash;
        if vs::am_capturing(self) {
            return false;
        }
        slider::base::paint_state(self, h);
        (self.pressed_part.get(), self.over_pressed_part.get(), self.line_count.get(), self.page_count.get()).hash(h);
        true
    }
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        slider::base::on_key_down(self, key, flags)
    }
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        slider::base::on_key_up(self, key, flags)
    }
    /// Hit-tests the press location; outside the window nothing happens. Otherwise captures the mouse, restarts the repeat timer and invalidates. A button or the track moves once.
    fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        let part = self.cursor_position_hit_test(x, y);
        self.pressed_part.set(part.unwrap_or(hit::NONE));
        if part.is_none() {
            return true;
        }
        self.over_pressed_part.set(true);
        if !vs::set_capture(self) {
            return true;
        }
        self.repeat_timer.restart();
        self.invalidate_self_and_parents();
        self.move_for_part(self.pressed_part.get());
        true
    }
    /// Releases the mouse. A thumb drag sets the final fraction, and the pressed part is cleared.
    fn on_mouse_up_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        if !vs::am_capturing(self) {
            return true;
        }
        vs::release_capture(self);
        if self.pressed_part.get() == hit::THUMB {
            self.set_percentage(self.cursor_position_to_percentage(x, y));
        }
        self.pressed_part.set(hit::NONE);
        self.invalidate_self_and_parents();
        true
    }
    /// A thumb drag follows the cursor. Otherwise the "over the pressed part" flag is updated.
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        if !vs::am_capturing(self) {
            return true;
        }
        if self.pressed_part.get() == hit::THUMB {
            self.set_percentage(self.cursor_position_to_percentage(x, y));
            return true;
        }
        let Some(part) = self.cursor_position_hit_test(x, y) else {
            self.over_pressed_part.set(false);
            return true;
        };
        self.over_pressed_part.set(part == self.pressed_part.get());
        true
    }
}

impl WinSliderInterface for WinScrollbar {
    fn slider(&self) -> &WinSlider {
        &self.slider
    }
    fn as_slider_class(&self) -> &dyn SliderClass {
        self
    }
    fn as_igzwin(&self) -> &dyn WinInterface {
        self
    }
    /// Delegates to the slider's value getter.
    fn get_value(&self) -> i32 {
        slider::base::get_value(self)
    }
    /// Delegates to the slider's value setter.
    fn set_value(&self, value: i32) -> bool {
        slider::base::set_value(self, value)
    }
    fn set_image(&self, image: Option<Rc<dyn BufferInterface>>, rect: Option<&Rect>) -> bool {
        self.set_image_impl(image, rect)
    }
}

impl SliderClass for WinScrollbar {
    fn calculate_all_metrics(&self) {
        self.calculate_all_metrics_impl();
    }
}

/// The scrollbar interface (IID 1630689837), listed in the order of its methods.
/// `ListBox`, `TextEdit`, `TreeView` and Grid drive their scrollbars through it.
pub trait WinScrollbarInterface: WinInterface {
    fn as_igzwin(&self) -> &dyn WinInterface;
    /// The slider interface.
    fn as_igzwin_slider(&self) -> &dyn WinSliderInterface;
    fn set_value(&self, value: i32) -> bool;
    fn get_value(&self) -> i32;
    /// Sets the minimum and maximum values.
    fn set_min_max(&self, min: i32, max: i32) -> bool;
    /// Gets the minimum and maximum values: always true.
    fn get_min_max(&self) -> (i32, i32);
    /// Sets the orientation: 1 and 2 are kept, anything else
    /// becomes 0; the metrics are not recalculated.
    fn set_orientation(&self, o: i32) -> bool;
    fn get_orientation(&self) -> i32;
    /// Sets the page size: `page_count = (max - min) / size`
    /// (signed), then recalculates all metrics; false for 0.
    fn set_page_size(&self, size: i32) -> bool;
    /// Page size: `(max + 1 - min) / page_count`
    /// (unsigned), 0 without pages.
    fn get_page_size(&self) -> i32;
    /// Sets the line size: `line_count = (max - min) / size`.
    fn set_line_size(&self, size: i32) -> bool;
    /// Line size: `(max - min) / line_count` (unsigned).
    fn get_line_size(&self) -> i32;
    /// Sets the line and page counts: 0 lines means max -
    /// min, 0 pages means 1; then recalculates all metrics.
    fn set_line_and_page_count(&self, lines: u32, pages: u32);
    fn get_line_and_page_count(&self) -> (u32, u32);
    /// Sets the image for the given rectangle.
    fn image_setup(&self, rect: &Rect, image: Option<Rc<dyn BufferInterface>>, unused: i32) -> bool;
    /// Gets the cell, the
    /// image and 0; true when there is an image.
    fn get_image(&self, rect: &mut Rect, image: &mut Option<Rc<dyn BufferInterface>>, extra: &mut i32) -> bool;
    /// Gets the minimum and maximum size
    /// (`{minW, minH, maxW, maxH}`); false for an unknown orientation.
    fn get_min_max_info(&self, rect: &mut Rect) -> bool;
}
framework::interface_id!(dyn WinScrollbarInterface = IID_IGZWINSCROLLBAR);

impl WinScrollbarInterface for WinScrollbar {
    fn as_igzwin(&self) -> &dyn WinInterface {
        self
    }
    fn as_igzwin_slider(&self) -> &dyn WinSliderInterface {
        self
    }
    fn set_value(&self, value: i32) -> bool {
        WinSliderInterface::set_value(self, value)
    }
    fn get_value(&self) -> i32 {
        WinSliderInterface::get_value(self)
    }
    fn set_min_max(&self, min: i32, max: i32) -> bool {
        self.set_minimum_value(min);
        self.set_maximum_value(max);
        true
    }
    fn get_min_max(&self) -> (i32, i32) {
        (self.slider.minimum.get(), self.slider.maximum.get())
    }
    fn set_orientation(&self, o: i32) -> bool {
        let v = if o == orientation::HORIZONTAL {
            o
        } else if o == orientation::VERTICAL {
            orientation::VERTICAL
        } else {
            orientation::NONE
        };
        self.slider.direction.set(v);
        true
    }
    fn get_orientation(&self) -> i32 {
        let d = self.slider.direction.get();
        if d == orientation::HORIZONTAL {
            d
        } else if d == orientation::VERTICAL {
            orientation::VERTICAL
        } else {
            orientation::NONE
        }
    }
    fn set_page_size(&self, size: i32) -> bool {
        if size == 0 {
            return false;
        }
        self.page_count.set(self.range().wrapping_div(size).cast_unsigned());
        self.calculate_all_metrics();
        true
    }
    fn get_page_size(&self) -> i32 {
        let n = self.page_count.get();
        if n == 0 {
            return 0;
        }
        (self.range_plus_one().cast_unsigned() / n).cast_signed()
    }
    fn set_line_size(&self, size: i32) -> bool {
        if size == 0 {
            return false;
        }
        self.line_count.set(self.range().wrapping_div(size).cast_unsigned());
        self.calculate_all_metrics();
        true
    }
    fn get_line_size(&self) -> i32 {
        let n = self.line_count.get();
        if n == 0 {
            return 0;
        }
        (self.range().cast_unsigned() / n).cast_signed()
    }
    fn set_line_and_page_count(&self, lines: u32, pages: u32) {
        let lines = if lines == 0 { self.range().cast_unsigned() } else { lines };
        self.line_count.set(lines);
        self.page_count.set(if pages != 0 { pages } else { 1 });
        self.calculate_all_metrics();
    }
    fn get_line_and_page_count(&self) -> (u32, u32) {
        (self.line_count.get(), self.page_count.get())
    }
    fn image_setup(&self, rect: &Rect, image: Option<Rc<dyn BufferInterface>>, _unused: i32) -> bool {
        self.set_image(image, Some(rect))
    }
    fn get_image(&self, rect: &mut Rect, image: &mut Option<Rc<dyn BufferInterface>>, extra: &mut i32) -> bool {
        *rect = self.slider.image_rect.get();
        *image = self.slider.image.borrow().clone();
        *extra = 0;
        image.is_some()
    }
    fn get_min_max_info(&self, rect: &mut Rect) -> bool {
        match self.slider.direction.get() {
            direction::HORIZONTAL => {
                rect.left = self.get_thumb_width() * 3;
                rect.top = self.get_thumb_height();
                rect.right = 0xFFFF;
                rect.bottom = self.get_thumb_height();
                true
            }
            direction::VERTICAL => {
                rect.left = self.get_thumb_width();
                rect.top = self.get_thumb_height() * 3;
                rect.right = self.get_thumb_width();
                rect.bottom = 0xFFFF;
                true
            }
            _ => false,
        }
    }
}

/// The concrete [`WinScrollbar`] behind a window, when the window is one.
pub fn as_scrollbar(w: &dyn WinInterface) -> Option<&WinScrollbar> {
    crate::win_class_as!(w, Scrollbar)
}

// The class factory table requires this `Option`-returning signature.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create() -> Option<WinObject> {
    Some(WinObject::Win(WinScrollbar::new()))
}

/// Registers class ID 1630689838 with the creation function.
pub fn register() {
    com::add_cls(CLSID_GZWIN_SCROLLBAR, create);
    // sInterpretVocab: InterpretPropertiesWin* by the control IID.
    crate::script_props::register_interpreter(IID_IGZWINSCROLLBAR, interpret_properties);
}

/// Script property IDs read by `InterpretPropertiesWinScrollbar` (besides
/// the slider's [`slider::props`]).
pub mod props {
    /// `page` (uint32): `SetPageSize`.
    pub const PAGE: u32 = 3328;
    /// `line` (uint32): `SetLineSize`.
    pub const LINE: u32 = 3329;
    /// line and page counts, coords `(lines,pages)`.
    pub const LINE_AND_PAGE_COUNT: u32 = 3330;
}

/// Applies the scrollbar's script properties. When `pre` is true, applies range, orientation, page and line sizes, counts and image. When false, applies the value.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(sb) = as_scrollbar(&**win) else { return };
    let sb: &dyn WinScrollbarInterface = sb;
    if !pre {
        if let Some(v) = script_props::get_property_i32(params, slider::props::VALUE) {
            sb.set_value(v);
        }
        return;
    }
    if let Some((a, b)) = script_props::get_property_coords(params, slider::props::RANGE) {
        let (lo, hi) = if a > b { (b, a) } else { (a, b) };
        sb.set_min_max(lo, hi);
    }
    if let Some(o) = script_props::get_property_u32(params, slider::props::ORIENTATION) {
        sb.set_orientation(if o == slider::props::ORIENTATION_VERTICAL {
            orientation::VERTICAL
        } else {
            orientation::HORIZONTAL
        });
    }
    if let Some(v) = script_props::get_property_u32(params, props::PAGE) {
        sb.set_page_size(v.cast_signed());
    }
    if let Some(v) = script_props::get_property_u32(params, props::LINE) {
        sb.set_line_size(v.cast_signed());
    }
    if let Some((lines, pages)) = script_props::get_property_coords(params, props::LINE_AND_PAGE_COUNT) {
        sb.set_line_and_page_count(lines.cast_unsigned(), pages.cast_unsigned());
    }
    if let Some(text) = script_props::get_property_string(params, slider::props::IMAGE) {
        let (n, group, instance) = vs::scan_hex_pair(text);
        if n == 2 {
            let buf = vs::load_buffer(group, instance);
            if let Some(b) = buf.as_ref() {
                let rect = match script_props::get_property_rect(params, slider::props::IMAGE_RECT) {
                    Some(r) => r,
                    None => b.get_buffer_area(),
                };
                sb.image_setup(&rect, Some(b.clone()), 0);
            }
            vs::set_resource_key_param(
                &**win,
                slider::props::PARAM_IMAGE_KEY,
                vs::RESOURCE_TYPE_UI_IMAGE,
                group,
                instance,
            );
            vs::set_gzwin_image(&**win, group, instance, 0);
        }
    }
}
