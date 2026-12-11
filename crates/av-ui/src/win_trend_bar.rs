//! The vertical trend bar with trend arrows.
//! The float computations live in pure functions ([`value_step`], [`interpolate_step`], [`trend_step`], [`paint_plan`]) so they can be checked bit by bit; the methods only read and write the fields and call the slots.

use av_iface::msg::{self, MessageId, Subscriptions, match_msg, subscriptions};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;
use av_win::draw::BufferInterface as WinBuffer;
use av_win::graphic_bind::GBuf;
use av_win::types::Rect;
use av_win::win::{WinInterface, WinRef, Window};
use framework::message2::{IID_IGZMESSAGETARGET2, MessageRef, MessageServer2Interface, MessageTarget2Interface};

/// "New point in the history" message that the bar subscribes to (id `-1980783306`); data1 is the series id, data2 the new value.
pub const MSG_HISTORY_POINT: u32 = <msg::RecordHistoryData as MessageId>::ID;
/// Tick message that animates the bar (id `1721067540`).
pub const MSG_TICK: u32 = <msg::Daily as MessageId>::ID;
/// The messages the bar listens to, subscribed and unsubscribed in this order.
const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::RecordHistoryData, msg::Daily];
/// Interpolation factor used on each tick and in `UpdateTrend` (float bits `0x3c23d70a`).
pub const INTERPOLATE_STEP: f32 = 0.01;
/// Lock/Unlock flags of the destination buffer used by `Paint`.
pub const PAINT_LOCK_FLAGS: u32 = 0x8010;

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Evaluates the response curve at `x`. The av_iface curve type lacks this method, so it is implemented here as a const method.
/// With fewer than 2 points it returns the y of point 0, which is read even when the curve is empty. Otherwise it binary-searches for the segment: `do { mid = (lo+hi)>>1; data[mid].x > x ? hi = mid : lo = mid+1 } while (hi > lo)`. `lo == 0` gives data[0].y; `lo < count-1` or `!(x >= data[last].x)` (NaN interpolates) gives `(x - prev_x) * slope + prev_y`, computed in that order (subtract, multiply, add); otherwise data[last].y.
pub fn response_curve_output(c: &ResponseCurve, x: f32) -> f32 {
    let d = &c.data;
    if c.count >= 2 {
        let last = c.count - 1;
        let (mut lo, mut hi) = (0i32, last);
        loop {
            let mid = lo.wrapping_add(hi) >> 1;
            if d[mid.wrap::<usize>()].x > x {
                hi = mid;
            } else {
                lo = mid + 1;
            }
            if hi <= lo {
                break;
            }
        }
        if lo > 0 {
            if lo < last || !(x >= d[last.wrap::<usize>()].x) {
                let s = &d[lo.wrap::<usize>()];
                return (x - s.prev_x) * s.slope + s.prev_y;
            }
            return d[last.wrap::<usize>()].y;
        }
    }
    d[0].y
}

/// Creates a date from a day number, via `framework::date::SharedDate::new`.
fn shared_date(day: u32) -> Rc<dyn DateInterface> {
    Rc::new(framework::date::SharedDate::new(day))
}

/// Clamps to [0, 1]: `0 > x ? 0 : x`, then `1 < v ? 1 : v`. NaN passes through unchanged.
fn clamp01(x: f32) -> f32 {
    let v = if 0.0 > x { 0.0 } else { x };
    if 1.0 < v { 1.0 } else { v }
}

use framework::cast::*;
use framework::x86::cvttsd2si;

/// Same buffer identity (the original compares the pointers): the av_iface ones come wrapped in `GBuf`,
/// so it compares the inner buffer.
// Callers compare `Option` slots they hold by reference.
#[allow(clippy::ref_option)]
fn same_buffer(a: &Option<Rc<dyn WinBuffer>>, b: &Option<Rc<dyn WinBuffer>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => match (a.graphic_buffer(), b.graphic_buffer()) {
            (Some(x), Some(y)) => Rc::ptr_eq(&x, &y),
            _ => Rc::ptr_eq(a, b),
        },
        _ => false,
    }
}

/// The step of [`WinTrendBar::update_value`] with the curve's output already computed: value = clamp(out), trend = value - old value. Returns (value, trend, changed); changed = value != old or trend != old trend (NaN counts as a change).
pub fn value_step(old_value: f32, old_trend: f32, out: f32) -> (f32, f32, bool) {
    let v = clamp01(out);
    let t = v - old_value;
    (v, t, !(v == old_value && t == old_trend))
}

/// Pure step of [`WinTrendBar::interpolate_value`]: step = factor * trend. If `|step| >= |value - target|`, the value becomes the target; otherwise it becomes `step + value`, clamped to [0, 1], with the clamp applied only when the sum is above 1. Returns (new value, changed).
pub fn interpolate_step(value: f32, target: f32, trend: f32, factor: f32) -> (f32, bool) {
    let step = factor * trend;
    let dist = (value - target).abs();
    let new = if step.abs() >= dist {
        target
    } else {
        let s = step + value;
        let v = if 0.0 > s { 0.0 } else { s };
        if v > 1.0 { 1.0 } else { v }
    };
    (new, new != value)
}

/// Pure step of [`WinTrendBar::update_trend`], given the curve's output: target = clamp(out), trend = target - value, then an interpolation step with factor 0.01. Returns (target, value, trend, changed); changed = value or trend differs from before.
pub fn trend_step(value: f32, trend: f32, out: f32) -> (f32, f32, f32, bool) {
    let target = clamp01(out);
    let new_trend = target - value;
    let (new_value, _) = interpolate_step(value, target, new_trend, INTERPOLATE_STEP);
    (target, new_value, new_trend, !(new_value == value && new_trend == trend))
}

/// How many arrows (0..3) [`WinTrendBar::on_paint`] draws for the trend, returned as (up, down). Thresholds are 0.02, 0.01 and 1e-5, along with their negatives, compared as f32.
pub fn arrow_levels(trend: f32) -> (u32, u32) {
    let up = if trend > 0.02 {
        3
    } else if trend > 0.01 {
        2
    } else {
        u32::from(trend > 1e-5)
    };
    let down = if trend < -0.02 {
        3
    } else if trend < -0.01 {
        2
    } else {
        u32::from(trend < -1e-5)
    };
    (up, down)
}

/// The rectangles described by [`paint_plan`], in drawing order: arrows down (blit of the arrows' artwork), arrows up (same) and the bar (tiled blit of the bar's artwork). Each one is (source, destination).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaintPlan {
    pub down: Option<(Rect, Rect)>,
    pub up: Option<(Rect, Rect)>,
    pub bar: (Rect, Rect),
}

/// Computes the drawing plan for [`WinTrendBar::on_paint`]. `area` is the area to draw into.
/// The arrows' artwork has 6 frames horizontally (`art_w / 6`, unsigned division): the 3 on the left point down, the 3 on the right point up. The bar copies, tiled, the row `bar_h - 1 - (int)((double)((float)(bar_h - 1) * value) + 0.5)` of the bar's artwork, centered horizontally (unsigned `>> 1`); the arrows are centered vertically (signed `/ 2`).
pub fn paint_plan(area: Rect, value: f32, trend: f32, bar_w: u32, bar_h: u32, art_w: u32, art_h: u32) -> PaintPlan {
    let (up, down) = arrow_levels(trend);
    let w6 = art_w / 6;
    let last = (bar_h.cast_signed()).wrapping_sub(1);
    let pos = last.to_f32_lossy() * value;
    let rounded = cvttsd2si(f64::from(pos) + 0.5);
    let art_h = art_h.cast_signed();
    let (l, t, r, b) = (area.left.cast_unsigned(), area.top, area.right.cast_unsigned(), area.bottom);
    let down_rects = (down != 0).then(|| {
        let y = (b.wrapping_sub(t.wrapping_add(art_h)) / 2).wrapping_add(t);
        let src = Rect { left: 0, top: 0, right: down.wrapping_mul(w6).cast_signed(), bottom: art_h };
        let dst = Rect {
            left: l.wrapping_add((down ^ 3).wrapping_mul(w6)).cast_signed(),
            top: y,
            right: l.wrapping_add(w6.wrapping_mul(3)).cast_signed(),
            bottom: art_h.wrapping_add(y),
        };
        (src, dst)
    });
    let row = last.wrapping_sub(rounded);
    let up_rects = (up != 0).then(|| {
        let y = (b.wrapping_sub(art_h.wrapping_add(t)) / 2).wrapping_add(t);
        let x0 = w6.wrapping_mul(3);
        let src =
            Rect { left: x0.cast_signed(), top: 0, right: (up + 3).wrapping_mul(w6).cast_signed(), bottom: art_h };
        let dst = Rect {
            left: r.wrapping_sub(x0).cast_signed(),
            top: y,
            right: r.wrapping_sub((up ^ 3).wrapping_mul(w6)).cast_signed(),
            bottom: art_h.wrapping_add(y),
        };
        (src, dst)
    });
    let x = (r.wrapping_sub(l).wrapping_sub(bar_w) >> 1).wrapping_add(l);
    let src = Rect { left: 0, top: row, right: bar_w.cast_signed(), bottom: row.wrapping_add(1) };
    let dst = Rect { left: x.cast_signed(), top: t, right: bar_w.wrapping_add(x).cast_signed(), bottom: b };
    PaintPlan { down: down_rects, up: up_rects, bar: (src, dst) }
}

/// WinTrendBar (sizeof 0x1a8).
pub struct WinTrendBar {
    pub base: Window,
    pub me: Weak<Self>,
    /// Id of the series in the city's history
    pub data_source: Cell<u32>,
    /// Displayed amount, in [0, 1]
    pub value: Cell<f32>,
    /// The value to aim for, as set by `UpdateTrend`
    pub target: Cell<f32>,
    /// How the value is moving over time
    pub trend: Cell<f32>,
    /// Artwork drawn for the bar
    pub bar_art: RefCell<Option<Rc<dyn WinBuffer>>>,
    /// Artwork drawn for the arrow
    pub arrow_art: RefCell<Option<Rc<dyn WinBuffer>>>,
    pub curve: RefCell<ResponseCurve>,
}

thread_local! {
    /// The trend bars this crate created, kept typed next to the window handles they are held through.
    static TREND_BARS: av_iface::concrete_slot::ConcreteSlot<WinTrendBar> =
        const { av_iface::concrete_slot::ConcreteSlot::new() };
}

impl WinTrendBar {
    /// Creates the bar window, zeroes its trailing 32 bytes of fields, and builds the response curve.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self {
            base: Window::new(),
            me: me.clone(),
            data_source: Cell::new(0),
            value: Cell::new(0.0),
            target: Cell::new(0.0),
            trend: Cell::new(0.0),
            bar_art: RefCell::new(None),
            arrow_art: RefCell::new(None),
            curve: RefCell::new(ResponseCurve::new()),
        });
        let w: WinRef = rc.clone();
        Window::attach(&w);
        TREND_BARS.with(|s| s.publish(&rc));
        rc
    }

    /// The trend bar behind a window handle, read from this crate's typed slot. None for a window
    /// this crate did not create.
    pub fn concrete<I: ?Sized>(handle: &Rc<I>) -> Option<Rc<WinTrendBar>> {
        TREND_BARS.with(|s| s.get(handle))
    }

    fn target2(&self) -> Option<Rc<dyn MessageTarget2Interface>> {
        self.me.upgrade().map(|r| r as Rc<dyn MessageTarget2Interface>)
    }

    /// Checks `is_visible` and, if so, calls `invalidate_self_and_parents`: the common tail of
    /// `UpdateValue`, `InterpolateValue` and `UpdateTrend`.
    fn invalidate_if_visible(&self) {
        if self.is_visible() {
            self.invalidate_self_and_parents();
        }
    }

    /// Replaces the bar and arrows artwork references; the `Rc` handles the reference counting. When arrows artwork is given, it sets transparency to the native form of magenta (255, 0, 255). Then it invalidates this window and its parents.
    pub fn set_artwork_buffers(&self, bar: Option<Rc<dyn WinBuffer>>, arrows: Option<Rc<dyn WinBuffer>>) {
        if !same_buffer(&self.bar_art.borrow(), &bar) {
            let old = self.bar_art.replace(bar);
            drop(old);
        }
        if !same_buffer(&self.arrow_art.borrow(), &arrows) {
            let old = self.arrow_art.replace(arrows);
            drop(old);
        }
        let arrows = self.arrow_art.borrow().clone();
        if let Some(a) = arrows {
            let gs = av_win::services::gs().expect("RZ::GS()");
            a.set_transparency(gs.convert_rgb_value_to_native(255, 0, 255));
        }
        self.invalidate_self_and_parents();
    }

    /// Sets the value from the curve at `x`, clamped to [0, 1]. The trend is the change from the old value. If anything changed and the window is visible, it invalidates the window.
    pub fn update_value(&self, x: f32) {
        let out = response_curve_output(&self.curve.borrow(), x);
        self.update_value_from_output(out);
    }

    /// Like [`update_value`], but takes the curve's output already computed (see [`value_step`]).
    pub fn update_value_from_output(&self, out: f32) {
        let (v, t, changed) = value_step(self.value.get(), self.trend.get(), out);
        self.value.set(v);
        self.trend.set(t);
        if changed {
            self.invalidate_if_visible();
        }
    }

    /// Moves the value toward the target by [`interpolate_step`]. If it changed and the window is visible, it invalidates the window.
    pub fn interpolate_value(&self, factor: f32) {
        let (v, changed) = interpolate_step(self.value.get(), self.target.get(), self.trend.get(), factor);
        self.value.set(v);
        if changed {
            self.invalidate_if_visible();
        }
    }

    /// Sets the target from the curve at `x`, clamped to [0, 1]. The trend is target - value, then the value is interpolated with factor 0.01. If the value or the trend changed and the window is visible, it invalidates the window (the interpolation may already have invalidated it).
    pub fn update_trend(&self, x: f32) {
        let out = response_curve_output(&self.curve.borrow(), x);
        self.update_trend_from_output(out);
    }

    /// Like [`update_trend`], but takes the curve's output already computed (see [`trend_step`]).
    pub fn update_trend_from_output(&self, out: f32) {
        let (old_value, old_trend) = (self.value.get(), self.trend.get());
        self.target.set(clamp01(out));
        self.trend.set(self.target.get() - self.value.get());
        self.interpolate_value(INTERPOLATE_STEP);
        if !(self.value.get() == old_value && self.trend.get() == old_trend) {
            self.invalidate_if_visible();
        }
    }

    /// Shared part of the data-source setters: fetches the city's history warehouse, gets the point for series `id` at the current simulation date, and if there is one, updates the value from it. Then invalidates this window and its parents.
    fn refresh_from_history(&self, id: u32) {
        let wh = ctx().city().get_history_warehouse();
        let day = ctx().simulator().get_sim_date_number();
        let date = shared_date(day.cast_unsigned());
        let mut point = 0.0f32;
        let wh = wh.expect("cISC4City::GetHistoryWarehouse");
        if wh.get_point(id, &*date, &mut point) {
            self.update_value(point);
        }
        self.invalidate_self_and_parents();
    }
}

impl Object for WinTrendBar {
    // The interfaces this class exposes. AddRef and Release come from the window base and have no side effect, so they are the defaults.
    framework::interfaces! { WinTrendBar {
        dyn WinTrendBarInterface,
        dyn Object,
        dyn WinInterface,
        dyn MessageTarget2Interface,
    } }
}

impl WinTrendBarInterface for WinTrendBar {
    /// Returns this object as an `WinInterface` handle.
    fn as_igz_win(&self) -> Option<Rc<dyn WinInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn WinInterface>)
    }
    /// The av_iface buffers are wrapped in `GBuf` before they enter the window; see [`WinTrendBar::set_artwork_buffers`].
    fn set_artwork(&self, art_a: Option<&Rc<dyn BufferInterface>>, art_b: Option<&Rc<dyn BufferInterface>>) {
        let wrap = |b: Option<&Rc<dyn BufferInterface>>| b.map(|b| Rc::new(GBuf(b.clone())) as Rc<dyn WinBuffer>);
        self.set_artwork_buffers(wrap(art_a), wrap(art_b));
    }
    /// Sets the data source to series `id`, with value 0.5 and a two-point curve from (x1, 0) to (x2, 1). Then reads the current history point.
    fn set_data_source_range(&self, series_id: u32, x1: f32, x2: f32) {
        self.data_source.set(series_id);
        self.value.set(0.5);
        let pts = [GridPoint { x: x1, y: 0.0 }, GridPoint { x: x2, y: 1.0 }];
        self.curve.borrow_mut().set_response_curve_data(&pts);
        self.refresh_from_history(series_id);
    }
    /// Sets the data source to series `id`, with value 0.5 and a copy of the given curve. Then reads the current history point.
    fn set_data_source_curve(&self, series_id: u32, curve: &ResponseCurve) {
        self.data_source.set(series_id);
        self.value.set(0.5);
        self.curve.borrow_mut().assign(curve);
        self.refresh_from_history(series_id);
    }
}

impl WinInterface for WinTrendBar {
    av_win::impl_win_plumbing!(base);
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_WIN_TREND_BAR || iid == IID_IGZMESSAGETARGET2 || av_win::win::base::query_interface(iid)
    }
    /// If already initialized, returns true. Otherwise it initializes the window base, fetches the window manager (result unused) and, if the message service exists, subscribes its message-target part to the two messages `0x89efa536` and `0x66956814`, in that order. Returns true.
    fn init(&self) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        av_win::win::base::init(self);
        if let (Some(ms2), Some(t)) = (sl_ms2(), self.target2()) {
            SUBSCRIPTIONS.add(&*ms2, &t);
        }
        true
    }
    /// If not initialized, returns true. Otherwise removes the two subscriptions and shuts down the window base.
    fn shutdown(&self) -> bool {
        if !self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        if let (Some(ms2), Some(t)) = (sl_ms2(), self.target2()) {
            SUBSCRIPTIONS.remove(&*ms2, &t);
        }
        av_win::win::base::shutdown(self)
    }
    /// Without the two artworks, returns false. Locks the destination buffer with flags 0x8010; if the lock fails, returns true without drawing.
    /// Otherwise draws the arrows down and up without clipping, then the bar's row with a tiled blit, and unlocks the buffer. Returns true. The rectangles come from [`paint_plan`].
    fn on_paint(&self) -> bool {
        let bar = self.bar_art.borrow().clone();
        let arrows = self.arrow_art.borrow().clone();
        let (Some(bar), Some(arrows)) = (bar, arrows) else { return false };
        let plan = paint_plan(
            self.base.area_to_draw_to(),
            self.value.get(),
            self.trend.get(),
            bar.width(),
            bar.height(),
            arrows.width(),
            arrows.height(),
        );
        let Some(dst) = self.base.buffer_to_draw_to_ref() else { return true };
        if !dst.lock(PAINT_LOCK_FLAGS) {
            return true;
        }
        if let Some((s, d)) = plan.down {
            dst.blt(&*arrows, &s, &d, None);
        }
        if let Some((s, d)) = plan.up {
            dst.blt(&*arrows, &s, &d, None);
        }
        av_win::controls::graph::rzdraw::draw_blt_tiled(&dst, &bar, &plan.bar.0, &plan.bar.1, 0, 0, None);
        dst.unlock(PAINT_LOCK_FLAGS);
        true
    }

    /// Only in Avenue (live play): the paint is pure while it stays inside the window (it blits unclipped, so art
    /// larger than the window would draw outside it). Then hashes everything it reads: the value, the trend and
    /// both artworks (and the data source and target, kept with them).
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use av_win::controls::paint_hash;
        use std::hash::Hash;
        let bar = self.bar_art.borrow().clone();
        let arrows = self.arrow_art.borrow().clone();
        if let (Some(bar), Some(arrows)) = (&bar, &arrows) {
            let area = self.base.area_to_draw_to();
            let plan = paint_plan(
                area,
                self.value.get(),
                self.trend.get(),
                bar.width(),
                bar.height(),
                arrows.width(),
                arrows.height(),
            );
            let inside =
                [plan.down, plan.up, Some(plan.bar)].into_iter().flatten().all(|(_, d)| paint_hash::within(&d, &area));
            if !inside {
                return false;
            }
        }
        self.data_source.get().hash(h);
        for v in [self.value.get(), self.target.get(), self.trend.get()] {
            paint_hash::f32_bits(v, h);
        }
        paint_hash::buffer(bar.as_ref(), h);
        paint_hash::buffer(arrows.as_ref(), h);
        true
    }
}

impl MessageTarget2Interface for WinTrendBar {
    /// On the tick, interpolates the value with factor 0.01.
    /// On a history point for this bar's series (data1 matches the stored id), updates the trend from data2, read as an integer and converted to float.
    /// Always returns false. The city's history warehouse is fetched and a date is built, though neither result is used.
    fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::RecordHistoryData(_) => {
                // Compares the full data1 value against the series id, zero-extended.
                if msg.get_data(1) != u64::from(self.data_source.get()) {
                    return false;
                }
                let _ = ctx().city().get_history_warehouse();
                let _ = ctx().simulator().get_sim_date_number();
                let v = msg.get_data(2).trunc::<i32>();
                self.update_trend(v.to_f32_lossy());
                false
            }
            msg::Daily(_) => {
                self.interpolate_value(INTERPOLATE_STEP);
                false
            }
            _ => false,
        })
    }
}
// Drops the curve, releases the arrows artwork, then the bar artwork, then runs the window base's cleanup. The fields are dropped automatically.
