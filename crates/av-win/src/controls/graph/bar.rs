//! One bar per series and category, stacked (type 0) or side by side (type 1).
//! Out-of-range indices are handled as in the line graph: no-ops where the code would otherwise read or write past the end of a vector.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

use framework::math::Rect;

use super::{GraphInterface, TEXT_DEFAULT, WinGraph, base, cvtt, cvtt64, maxss, minss, u2f};
use crate::draw::BufferInterface;
use crate::types::Point;
use crate::win::WinInterface;
use framework::cast::*;

use super::rzdraw::{self, lock};
use crate::thread_state::THREAD_STATE;

/// `BarGraphType`: 0 stacks the series of a category, 1 puts them side by side.
pub const BAR_TYPE_STACKED: i32 = 0;
pub const BAR_TYPE_SIDE_BY_SIDE: i32 = 1;
/// `GraphOrientation`: 0 vertical bars, 1 horizontal (only `GetLeftOfBar` /
/// `GetRectOfBar` / the ticks and tick text honour it; `DrawAllBars` always lays
/// the bars out vertically).
pub const ORIENTATION_VERTICAL: i32 = 0;
pub const ORIENTATION_HORIZONTAL: i32 = 1;
/// `BarDirection` passed to `DrawBar`; the bar drawing ignores it.
pub const BAR_DIRECTION_UP: u32 = 0;
pub const BAR_DIRECTION_DOWN: u32 = 1;
/// The result code of a hit bar.
pub const HIT_BAR: u32 = 0x3E9;
/// Constructor default: bar width and spacing 1.0 (`bar_width` and `bar_spacing`,
/// recomputed by `CalculateBarWidthAndSpacing`) and bar width percentage 0.75
/// (`bar_width_percentage`).
pub const DEFAULT_BAR_WIDTH: f32 = 1.0;
pub const DEFAULT_BAR_SPACING: f32 = 1.0;
pub const DEFAULT_BAR_WIDTH_PERCENTAGE: f32 = 0.75;
/// Returned by the highest/lowest axis value queries of a stacked graph without data.
pub const EMPTY_STACKED_AXIS_VALUE: f32 = 100.0;

/// `BarGraphSeriesInfo` (64 bytes; defaults from the vector(n) constructor and
/// `InsertSeries`).
#[derive(Clone)]
pub struct BarGraphSeriesInfo {
    /// Whether the bars are outlined (the first argument of `set_bar_color_use`; true).
    pub use_outline: bool,
    /// Colour of the outline, default 0.
    pub outline_color: u32,
    /// Whether the bars are filled (the second argument of `set_bar_color_use`; true).
    pub use_fill: bool,
    /// Colour of the fill, default 0xFFFFFFFF.
    pub fill_color: u32,
    /// A buffer tiled into the bars instead of the fill and outline.
    pub pattern: Option<Rc<dyn BufferInterface>>,
    /// The series label as a string.
    pub name: String,
}

impl Default for BarGraphSeriesInfo {
    fn default() -> Self {
        BarGraphSeriesInfo {
            use_outline: true,
            outline_color: 0,
            use_fill: true,
            fill_color: 0xFFFF_FFFF,
            pattern: None,
            name: String::new(),
        }
    }
}

fn default_series_info(i: usize) -> BarGraphSeriesInfo {
    THREAD_STATE.with(|tls| tls.bar_default_series_info[i & 7].clone())
}

/// What the interface lookup (`IID_IGZBARGRAPH`) hands out.
pub struct BarGraphIface {
    this: Weak<dyn BarGraphInterface>,
}

impl BarGraphIface {
    pub fn get(&self) -> Option<Rc<dyn BarGraphInterface>> {
        self.this.upgrade()
    }
}

/// The BarGraphInterface interface of a window.
pub fn query_bar_graph(w: &dyn WinInterface) -> Option<Rc<dyn BarGraphInterface>> {
    let this = w.win().this()?;
    crate::win::typed_face(&this, this.clone().as_bar_graph())
}

/// The WinBarGraph data of a window.
pub fn as_bar_graph(w: &dyn WinInterface) -> Option<&WinBarGraph> {
    crate::win_class_as!(w, BarGraph)
}

/// Registers a bar graph (or a derived type) and binds its interfaces.
pub fn finish_new_bar_graph<T: BarGraphInterface>(obj: T) -> Rc<T> {
    let rc = super::finish_new_graph(obj);
    let dynrc: Rc<dyn BarGraphInterface> = rc.clone();
    let _ = rc.bar_graph().iface.set(BarGraphIface { this: Rc::downgrade(&dynrc) });
    rc
}

pub struct WinBarGraph {
    pub graph: WinGraph,
    iface: OnceCell<BarGraphIface>,
    /// The kind of bar graph, default 0.
    pub bar_graph_type: Cell<i32>,
    /// Orientation of the graph, default 0.
    pub orientation: Cell<i32>,
    /// A list of lists of values (series → category values).
    pub data: RefCell<Vec<Vec<f32>>>,
    /// A list of `BarGraphSeriesInfo`, one per series.
    pub series_info: RefCell<Vec<BarGraphSeriesInfo>>,
    /// A list of strings naming each category.
    pub category_names: RefCell<Vec<String>>,
    /// Width of each bar, default 1.0.
    pub bar_width: Cell<f32>,
    /// Space between categories, default 1.0.
    pub bar_spacing: Cell<f32>,
    /// Share of the graph area the bars take, default 0.75.
    pub bar_width_percentage: Cell<f32>,
}

impl WinBarGraph {
    /// Starts from the base graph defaults, with major ticks and grid only on the y axis and tick text on the x axis too.
    pub fn new_data() -> WinBarGraph {
        let graph = WinGraph::new_data();
        graph.major_tick_usage[0].set(false);
        graph.major_tick_usage[1].set(true);
        graph.major_tick_grid[0].set(false);
        graph.major_tick_grid[1].set(true);
        graph.tick_text_drawing[0].set(true);
        WinBarGraph {
            graph,
            iface: OnceCell::new(),
            bar_graph_type: Cell::new(BAR_TYPE_STACKED),
            orientation: Cell::new(ORIENTATION_VERTICAL),
            data: RefCell::new(Vec::new()),
            series_info: RefCell::new(Vec::new()),
            category_names: RefCell::new(Vec::new()),
            bar_width: Cell::new(DEFAULT_BAR_WIDTH),
            bar_spacing: Cell::new(DEFAULT_BAR_SPACING),
            bar_width_percentage: Cell::new(DEFAULT_BAR_WIDTH_PERCENTAGE),
        }
    }

    /// `new WinBarGraph()`.
    pub fn new() -> Rc<WinBarGraph> {
        finish_new_bar_graph(WinBarGraph::new_data())
    }

    fn series_count(&self) -> u32 {
        self.data.borrow().len().trunc::<u32>()
    }

    /// `(~series | count ^ 1) != 0 ? series : 0`: -1 means the only series
    /// when there is exactly one.
    fn resolve_series(&self, series: u32) -> u32 {
        if series == u32::MAX && self.series_count() == 1 { 0 } else { series }
    }
}

impl Drop for WinBarGraph {
    /// Shuts down the base graph, then releases the vectors.
    fn drop(&mut self) {
        base::shutdown(&*self);
    }
}

impl WinInterface for WinBarGraph {
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::BarGraph(self))
    }
    crate::impl_win_plumbing!(graph.win);
    crate::impl_graph_win_slots!();

    // The interface lookup: GraphInterface, then BarGraphInterface, then Window's; both graph faces are the interface
    // objects bound by finish_new_bar_graph (the most derived object).
    crate::win_interface_ids! { WinBarGraph { dyn super::GraphInterface, dyn BarGraphInterface } }
    fn as_graph(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn super::GraphInterface>> {
        let o = &self;
        o.graph.iface().and_then(super::GraphIface::get)
    }
    fn as_bar_graph(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn BarGraphInterface>> {
        let o = &self;
        o.iface.get().and_then(BarGraphIface::get)
    }
    /// Initialises the base graph.
    fn init(&self) -> bool {
        base::init(self)
    }
    /// Shuts down the base graph.
    fn shutdown(&self) -> bool {
        base::shutdown(self)
    }
}

impl GraphInterface for WinBarGraph {
    crate::impl_graph_plumbing!(graph);

    /// Recalculates bar width and spacing (via the overridable method), then does the base redraw; does nothing without a buffer.
    fn complete_redraw(&self, buf: Option<&Rc<dyn BufferInterface>>) {
        let buf = match buf {
            Some(b) => b.clone(),
            None => match self.win().buffer_to_draw_to_ref() {
                Some(b) => b,
                None => return,
            },
        };
        self.calculate_bar_width_and_spacing();
        base::complete_redraw(self, Some(&buf));
    }
    /// Finds the first bar (series by series, category by category) whose rect contains the point, edges included.
    /// Hit-test data is 12 bytes, with the series at byte 4 and the category at byte 8; `result` is set to `HIT_BAR`.
    fn do_hit_test(&self, pt: &Point, result: &mut u32) -> bool {
        let n = self.series_count();
        for s in 0..n {
            let cnt = self.data.borrow().get(s as usize).map_or(0, std::vec::Vec::len).trunc::<u32>();
            for c in 0..cnt {
                let r = self.rect_of_bar(c, s).unwrap_or(Rect::new(0, 0, 0, 0));
                if pt.x >= r.left && pt.y >= r.top && pt.x <= r.right && pt.y <= r.bottom {
                    self.allocate_hit_test_data(12);
                    if let Some(d) = self.graph.hit_test_result_data.borrow_mut().as_mut()
                        && d.len() >= 12
                    {
                        d[4..8].copy_from_slice(&s.to_le_bytes());
                        d[8..12].copy_from_slice(&c.to_le_bytes());
                    }
                    *result = HIT_BAR;
                    return true;
                }
            }
        }
        false
    }
    /// Delegates to the overridable bar-drawing step.
    fn draw_graph_data(&self, buf: &Rc<dyn BufferInterface>) {
        self.draw_all_bars(buf);
    }
    fn draw_ticks(&self, buf: &Rc<dyn BufferInterface>, axes: u32) {
        draw_ticks(self, buf, axes);
    }
    fn draw_tick_text(&self, buf: &Rc<dyn BufferInterface>, axes: u32) {
        draw_tick_text(self, buf, axes);
    }
    /// Side by side: the largest value, starting from -`f32::MAX`. Stacked: the largest per-category sum of the positive values, or 100 without data.
    fn get_highest_axis_value(&self, _axis: u32) -> f32 {
        let data = self.data.borrow();
        if self.bar_graph_type.get() != 0 {
            let mut m = -f32::MAX;
            for s in data.iter().take(data.len().trunc::<u32>() as usize) {
                for &v in s.iter().take(s.len().trunc::<u32>() as usize) {
                    m = maxss(v, m);
                }
            }
            return m;
        }
        if data.is_empty() {
            return EMPTY_STACKED_AXIS_VALUE;
        }
        stacked_extreme(&data, true)
    }
    /// Side by side: the smallest value, starting from `f32::MAX`. Stacked: the smallest per-category sum of the negative values, or 100 without data.
    fn get_lowest_axis_value(&self, _axis: u32) -> f32 {
        let data = self.data.borrow();
        if self.bar_graph_type.get() != 0 {
            let mut m = f32::MAX;
            for s in data.iter().take(data.len().trunc::<u32>() as usize) {
                for &v in s.iter().take(s.len().trunc::<u32>() as usize) {
                    m = minss(v, m);
                }
            }
            return m;
        }
        if data.is_empty() {
            return EMPTY_STACKED_AXIS_VALUE;
        }
        stacked_extreme(&data, false)
    }
}

/// The stacked branch of GetHighest/LowestAxisValue: counts of every series,
/// the longest count; for each category the sum of the positive (negative)
/// values of the series that have it; the max (min) of those sums.
fn stacked_extreme(series: &[Vec<f32>], highest: bool) -> f32 {
    let n = series.len().trunc::<u32>();
    let start = if highest { -f32::MAX } else { f32::MAX };
    if n == 0 {
        return start;
    }
    let counts: Vec<u32> = series.iter().take(n as usize).map(|s| s.len().trunc::<u32>()).collect();
    let max_count = counts.iter().copied().fold(0u32, |m, c| if c > m { c } else { m });
    if max_count == 0 {
        return start;
    }
    let mut m = start;
    for c in 0..max_count {
        let mut sum = 0.0f32;
        for (s, &cnt) in counts.iter().enumerate() {
            if c < cnt {
                let v = series[s][c as usize];
                if highest {
                    if 0.0 < v {
                        sum += v;
                    }
                } else if v < 0.0 {
                    sum += v;
                }
            }
        }
        m = if highest { maxss(sum, m) } else { minss(sum, m) };
    }
    m
}

impl BarGraphInterface for WinBarGraph {
    fn bar_graph(&self) -> &WinBarGraph {
        self
    }
    fn as_bar_graph_dyn(&self) -> &dyn BarGraphInterface {
        self
    }
}

/// The bar graph interface. Hit testing, complete redraw, drawing graph data, the highest
/// and lowest axis value, and conversion to the window interface are the [`GraphInterface`]
/// virtuals of the same job.
pub trait BarGraphInterface: GraphInterface {
    fn bar_graph(&self) -> &WinBarGraph;
    fn as_bar_graph_dyn(&self) -> &dyn BarGraphInterface;

    fn set_bar_graph_type(&self, t: i32) {
        self.bar_graph().bar_graph_type.set(t);
    }
    fn set_graph_orientation(&self, o: i32) {
        self.bar_graph().orientation.set(o);
    }
    /// Sets the number of series: both lists are resized, and every info is reset to
    /// `defaultSeriesInfoArray[i & 7]` (the original copies the pattern pointer over without
    /// releasing the old one).
    fn set_series_count(&self, n: u32) {
        let bg = self.bar_graph();
        bg.data.borrow_mut().resize(n as usize, Vec::new());
        let mut info = bg.series_info.borrow_mut();
        info.resize(n as usize, BarGraphSeriesInfo::default());
        for i in 0..n as usize {
            info[i] = default_series_info(i);
        }
    }
    fn insert_series(&self, index: u32) {
        let bg = self.bar_graph();
        if index == u32::MAX {
            bg.data.borrow_mut().push(Vec::new());
            bg.series_info.borrow_mut().push(BarGraphSeriesInfo::default());
        } else {
            if bg.data.borrow().len() <= index as usize {
                return;
            }
            bg.data.borrow_mut().insert(index as usize, Vec::new());
            let mut info = bg.series_info.borrow_mut();
            let at = (index as usize).min(info.len());
            info.insert(at, BarGraphSeriesInfo::default());
        }
    }
    fn remove_series(&self, index: u32) {
        let bg = self.bar_graph();
        if index == u32::MAX {
            bg.data.borrow_mut().pop();
            bg.series_info.borrow_mut().pop();
        } else {
            if bg.data.borrow().len() <= index as usize {
                return;
            }
            bg.data.borrow_mut().remove(index as usize);
            let mut info = bg.series_info.borrow_mut();
            if (index as usize) < info.len() {
                info.remove(index as usize);
            }
        }
    }
    /// Sets the series name; -1: all.
    fn set_series_name(&self, name: &str, series: u32) {
        for_series(&self.bar_graph().series_info, series, |i| i.name = name.to_string());
    }
    fn set_series_info(&self, info: &BarGraphSeriesInfo, series: u32) {
        let mut v = self.bar_graph().series_info.borrow_mut();
        if let Some(slot) = v.get_mut(series as usize) {
            *slot = info.clone();
        }
    }
    fn insert_series_info(&self, info: &BarGraphSeriesInfo, series: u32) {
        let mut v = self.bar_graph().series_info.borrow_mut();
        if series == u32::MAX {
            v.push(info.clone());
            return;
        }
        if v.len() <= series as usize {
            return;
        }
        v.insert(series as usize, info.clone());
    }
    fn remove_series_info(&self, series: u32) {
        let mut v = self.bar_graph().series_info.borrow_mut();
        if series == u32::MAX {
            v.pop();
        } else {
            if v.len() <= series as usize {
                return;
            }
            v.remove(series as usize);
        }
    }
    fn insert_category_name(&self, name: &str, index: u32) {
        let mut v = self.bar_graph().category_names.borrow_mut();
        let index = if index == u32::MAX { v.len().trunc::<u32>() } else { index };
        if v.len() <= index as usize {
            v.resize(index as usize + 1, String::new());
        }
        v[index as usize] = name.to_string();
    }
    /// Empties the name.
    fn remove_category_name(&self, index: u32) {
        let mut v = self.bar_graph().category_names.borrow_mut();
        let index = if index == u32::MAX { (v.len().trunc::<u32>()).wrapping_sub(1) } else { index };
        if v.len() <= index as usize {
            return;
        }
        v[index as usize].clear();
    }
    fn set_bar_color_use(&self, outline: u32, fill: u32, series: u32) {
        for_series(&self.bar_graph().series_info, series, |i| {
            i.use_outline = outline != 0;
            i.use_fill = fill != 0;
        });
    }
    fn set_bar_fill_color(&self, color: u32, series: u32) {
        for_series(&self.bar_graph().series_info, series, |i| i.fill_color = color);
    }
    fn set_bar_outline_color(&self, color: u32, series: u32) {
        for_series(&self.bar_graph().series_info, series, |i| i.outline_color = color);
    }
    /// Sets the pattern for one series only (-1 is out of range).
    fn set_bar_pattern(&self, pattern: Option<Rc<dyn BufferInterface>>, series: u32) {
        let mut v = self.bar_graph().series_info.borrow_mut();
        if let Some(i) = v.get_mut(series as usize) {
            i.pattern = pattern;
        }
    }
    /// Clamped to 0.1 … 1.
    fn set_bar_width_percentage(&self, p: f32) {
        let p = if p < 0.1 {
            0.1
        } else if p > 1.0 {
            1.0
        } else {
            p
        };
        self.bar_graph().bar_width_percentage.set(p);
    }
    fn insert_data(&self, v: f32, series: u32, index: u32) {
        let bg = self.bar_graph();
        let n = bg.series_count();
        let series = bg.resolve_series(series);
        if series >= n {
            return;
        }
        let mut data = bg.data.borrow_mut();
        let s = &mut data[series as usize];
        if index == u32::MAX {
            s.push(v);
        } else if index as usize <= s.len() {
            s.insert(index as usize, v);
        }
    }
    fn remove_data(&self, index: u32, series: u32) {
        let bg = self.bar_graph();
        let n = bg.series_count();
        let series = bg.resolve_series(series);
        if series >= n {
            return;
        }
        let mut data = bg.data.borrow_mut();
        let s = &mut data[series as usize];
        if (index as usize) < s.len() {
            s.remove(index as usize);
        }
    }
    fn set_data(&self, v: f32, index: u32, series: u32) {
        let bg = self.bar_graph();
        let n = bg.series_count();
        let series = bg.resolve_series(series);
        if series >= n {
            return;
        }
        let mut data = bg.data.borrow_mut();
        let s = &mut data[series as usize];
        if index == u32::MAX {
            s.push(v);
        } else if let Some(slot) = s.get_mut(index as usize) {
            *slot = v;
        }
    }
    /// Replaces the values of one series from a slice.
    fn set_data_vec(&self, values: &[f32], series: u32) {
        let bg = self.bar_graph();
        let n = bg.series_count();
        let series = bg.resolve_series(series);
        if series >= n {
            return;
        }
        bg.data.borrow_mut()[series as usize] = values.to_vec();
    }
    /// Appends values to one series from a slice.
    fn append_data(&self, values: &[f32], series: u32) {
        let bg = self.bar_graph();
        let n = bg.series_count();
        let series = bg.resolve_series(series);
        if series >= n || values.is_empty() {
            return;
        }
        bg.data.borrow_mut()[series as usize].extend_from_slice(values);
    }
    /// Left edge of the bar, measured from the graph area's left (orientation 0) or top:
    /// (category + 1) spacings and `category` widths (times the series count side by side,
    /// plus `series` widths). Without data: the spacing.
    fn get_left_of_bar(&self, category: u32, series: u32) -> i32 {
        let bg = self.bar_graph();
        let (n_series, empty) = {
            let d = bg.data.borrow();
            (d.len() as u64, d.is_empty())
        };
        if empty {
            return cvtt(bg.bar_spacing.get());
        }
        let t = bg.bar_graph_type.get();
        let a = bg.graph.graph_area.get();
        let origin = if bg.orientation.get() != 0 { a.top.to_f32_lossy() } else { a.left.to_f32_lossy() };
        match t {
            1 => {
                let x1 = u2f(category.wrapping_add(1)) * bg.bar_spacing.get() + origin;
                let x2 = u2f(category) * bg.bar_width.get() * (n_series.to_f32_lossy());
                let x1 = x1 + x2;
                cvtt(bg.bar_width.get() * u2f(series) + x1)
            }
            0 => {
                let x1 = u2f(category.wrapping_add(1)) * bg.bar_spacing.get() + origin;
                cvtt(u2f(category) * bg.bar_width.get() + x1)
            }
            _ => cvtt(bg.bar_spacing.get()),
        }
    }
    /// Left + width.
    fn get_right_of_bar(&self, category: u32, series: u32) -> i32 {
        let l = self.get_left_of_bar(category, series);
        cvtt(l.to_f32_lossy() + self.bar_graph().bar_width.get())
    }
    /// Left + width / 2.
    fn get_center_of_bar(&self, category: u32, series: u32) -> i32 {
        let l = self.get_left_of_bar(category, series);
        cvtt(self.bar_graph().bar_width.get() * 0.5 + l.to_f32_lossy())
    }
    /// Rect of the bar: from the value axis' zero position by the value's pixel amount (side by
    /// side), or stacked on the earlier values; false and an empty rect when the bar does not
    /// exist.
    ///
    /// As in the original, the stacked case stacks the values of categories 0 … `category` of
    /// this one series (not the other series). For a bar type other than 0 and 1, the original
    /// returns uninitialised registers for the value edges; 0 here.
    fn rect_of_bar(&self, category: u32, series: u32) -> Option<Rect> {
        let bg = self.bar_graph();
        let exists = {
            let d = bg.data.borrow();
            match d.get(series as usize) {
                Some(s) => (category as usize) < s.len(),
                None => false,
            }
        };
        if !exists {
            return None;
        }
        let o = bg.orientation.get();
        let value_axis = u32::from(o == 0);
        let left = self.get_left_of_bar(category, series);
        let right_f = left.to_f32_lossy() + bg.bar_width.get();
        let (mut lo, mut hi) = (0i32, 0i32);
        match bg.bar_graph_type.get() {
            1 => {
                let zero = bg.graph.axis_zero_position[usize::from(o == 0)].get();
                let v = bg.data.borrow()[series as usize][category as usize];
                let p = self.value_amount_to_pixel_amount(value_axis, v);
                let edge = zero.wrapping_sub(p);
                if v > 0.0 {
                    lo = edge;
                    hi = zero;
                } else {
                    lo = zero;
                    hi = edge;
                }
            }
            0 => {
                let zero = bg.graph.axis_zero_position[usize::from(o == 0)].get();
                let mut pos = zero;
                let mut neg = zero;
                lo = zero;
                hi = zero;
                let mut i: u32 = 0;
                loop {
                    let v = bg.data.borrow()[series as usize][i as usize];
                    if v > 0.0 {
                        let p = self.value_amount_to_pixel_amount(value_axis, v);
                        lo = pos.wrapping_sub(p);
                        hi = pos;
                        pos = lo;
                    } else if 0.0 > v {
                        let p = self.value_amount_to_pixel_amount(value_axis, v);
                        hi = neg.wrapping_sub(p);
                        lo = neg;
                        neg = hi;
                    }
                    i = i.wrapping_add(1);
                    if i > category {
                        break;
                    }
                }
            }
            _ => {}
        }
        let right = cvtt(right_f);
        Some(if o != 0 { Rect::new(lo, left, hi, right) } else { Rect::new(left, lo, right, hi) })
    }
    /// The union of the rects of every series' bar (`None` when
    /// series 0 has no such category).
    fn rect_of_bars_in_category(&self, category: u32) -> Option<Rect> {
        let bg = self.bar_graph();
        let ok = {
            let d = bg.data.borrow();
            match d.first() {
                Some(s) => (category as usize) < s.len(),
                None => false,
            }
        };
        if !ok {
            return None;
        }
        let mut r = Rect::new(0, 0, 0, 0);
        let n = bg.series_count();
        for s in 0..n {
            if s == 0 {
                r = self.rect_of_bar(category, 0).unwrap_or(r);
            } else {
                let t = self.rect_of_bar(category, s).unwrap_or(Rect::new(0, 0, 0, 0));
                r.left = if r.left < t.left { r.left } else { t.left };
                r.top = if r.top < t.top { r.top } else { t.top };
                r.right = if r.right > t.right { r.right } else { t.right };
                r.bottom = if r.bottom > t.bottom { r.bottom } else { t.bottom };
            }
        }
        Some(r)
    }
    fn draw_all_bars(&self, buf: &Rc<dyn BufferInterface>) {
        draw_all_bars(self.as_bar_graph_dyn(), buf);
    }
    /// Draws one bar of the series into the rect: the pattern tiled into the rect, or the fill
    /// and the outline.
    /// The direction is not used.
    fn draw_bar(&self, buf: &Rc<dyn BufferInterface>, r: &Rect, series: u32, _direction: u32) {
        let info = match self.bar_graph().series_info.borrow().get(series as usize) {
            Some(i) => i.clone(),
            None => return,
        };
        if let Some(p) = info.pattern.clone() {
            if !buf.lock(lock::BLT) {
                return;
            }
            let src = Rect::new(0, 0, p.width().cast_signed(), p.height().cast_signed());
            rzdraw::draw_blt_tiled(buf, &p, &src, r, 0, 0, None);
            buf.unlock(lock::BLT);
            return;
        }
        if info.use_fill && buf.lock(lock::FILL) {
            buf.fill(info.fill_color, r, None);
            buf.unlock(lock::FILL);
        }
        if !info.use_outline {
            return;
        }
        if !buf.lock(lock::OUTLINE) {
            return;
        }
        self.draw_rectangle_outline(buf, r, info.outline_color, 1);
        buf.unlock(lock::OUTLINE);
    }
    /// Sets the bar width and spacing: the bars take the percentage of the span (width of the graph
    /// area, or its height in orientation 1), split among the categories (and series side by side);
    /// the rest is the spacing, (categories + 1) gaps. Without data the width is
    /// `calculate_maximum_bar_width` and there is one category.
    fn calculate_bar_width_and_spacing(&self) {
        let bg = self.bar_graph();
        let a = bg.graph.graph_area.get();
        let span = if bg.orientation.get() != 0 { a.bottom.wrapping_sub(a.top) } else { a.right.wrapping_sub(a.left) };
        let t = bg.bar_graph_type.get();
        if t != 0 && t != 1 {
            return;
        }
        let (n_series, n_cat) = {
            let d = bg.data.borrow();
            let cat = match d.first() {
                Some(s) if !s.is_empty() => Some(s.len().trunc::<u32>()),
                _ => None,
            };
            (d.len() as u64, cat)
        };
        let (width, cats) = match n_cat {
            Some(c) => {
                let mut w = u2f(span.cast_unsigned()) * bg.bar_width_percentage.get();
                if t == 0 {
                    w /= u2f(c);
                } else {
                    w /= n_series.wrapping_mul(u64::from(c)).to_f32_lossy();
                }
                (w, c)
            }
            None => ((self.calculate_maximum_bar_width().trunc::<u32>()).to_f32_lossy(), 1),
        };
        bg.bar_width.set(width);
        let used = if t == 0 { u2f(cats) * width } else { u2f(cats) * width * (n_series.to_f32_lossy()) };
        let spacing = (u2f(span.cast_unsigned()) - used) / u2f(cats.wrapping_add(1));
        bg.bar_spacing.set(spacing);
    }
    /// Calculates the maximum bar width: the graph area width times the percentage, divided by the
    /// series count side by side.
    fn calculate_maximum_bar_width(&self) -> i64 {
        let bg = self.bar_graph();
        let a = bg.graph.graph_area.get();
        let mut w = (a.right.wrapping_sub(a.left).to_f32_lossy()) * bg.bar_width_percentage.get();
        if bg.bar_graph_type.get() == 1 {
            let n = bg.series_count();
            if n != 0 {
                w /= u2f(n);
            }
        }
        cvtt64(w)
    }
    /// The `GraphInterface` interface.
    fn as_igz_graph(&self) -> Option<Rc<dyn GraphInterface>> {
        self.graph().iface().and_then(crate::controls::graph::GraphIface::get)
    }
}
framework::interface_id!(dyn BarGraphInterface = crate::controls::graph::IID_IGZBARGRAPH);

fn for_series<T>(v: &RefCell<Vec<T>>, series: u32, mut f: impl FnMut(&mut T)) {
    let mut v = v.borrow_mut();
    if series != u32::MAX {
        if let Some(i) = v.get_mut(series as usize) {
            f(i);
        }
        return;
    }
    for i in v.iter_mut() {
        f(i);
    }
}

/// Draws all bars. Stacked (type 0): category by category from left + spacing, every series' value stacked from the zero position of the value axis (positives up through `ValueAmountToPixelAmount`, negatives down), with one `DrawBar` per non-zero value (direction 1 for negatives). Side by side (type 1): series after series, the bar from the value's pixel (`ValueToPixel`, clamped) to the zero position. Bars are always laid out left to right (vertical), whatever the orientation.
/// A NaN value draws a bar with the previous value's edges and direction (stack slots, which start zeroed here). Side by side, a series shorter than series 0 has its missing bars skipped.
pub fn draw_all_bars(this: &dyn BarGraphInterface, buf: &Rc<dyn BufferInterface>) {
    let bg = this.bar_graph();
    let o = bg.orientation.get();
    if bg.data.borrow().is_empty() {
        return;
    }
    let value_axis = u32::from(o == 0);
    let za = usize::from(o == 0);
    let n_series = bg.data.borrow().len() as u64;
    match bg.bar_graph_type.get() {
        1 => {
            let n_cat = bg.data.borrow()[0].len().trunc::<u32>();
            if n_cat == 0 {
                return;
            }
            let a = bg.graph.graph_area.get();
            let mut pos = a.left.to_f32_lossy() + bg.bar_spacing.get();
            let mut pos_end = pos + bg.bar_width.get();
            let (mut top_f, mut bottom_f, mut dir) = (0.0f32, 0.0f32, 0u32);
            for c in 0..n_cat {
                let mut spacing = bg.bar_spacing.get();
                if n_series.trunc::<u32>() != 0 {
                    for s in 0..(n_series.trunc::<u32>()) {
                        let v = bg.data.borrow().get(s as usize).and_then(|d| d.get(c as usize).copied());
                        let width = bg.bar_width.get();
                        let Some(v) = v else {
                            pos += width;
                            pos_end += width;
                            continue;
                        };
                        if v == 0.0 {
                            pos += width;
                            pos_end += width;
                            continue;
                        }
                        if v > 0.0 {
                            let p = this.value_to_pixel(value_axis, v, true);
                            let zero = bg.graph.axis_zero_position[za].get();
                            dir = 0;
                            top_f = p.to_f32_lossy();
                            bottom_f = zero.to_f32_lossy();
                        } else if 0.0 > v {
                            let zero = bg.graph.axis_zero_position[za].get();
                            dir = 1;
                            let p = this.value_to_pixel(value_axis, v, true);
                            top_f = zero.to_f32_lossy();
                            bottom_f = p.to_f32_lossy();
                        }
                        let rect = Rect::new(cvtt(pos), cvtt(top_f), cvtt(pos_end), cvtt(bottom_f));
                        this.draw_bar(buf, &rect, s, dir);
                        let width = bg.bar_width.get();
                        pos += width;
                        pos_end += width;
                    }
                    spacing = bg.bar_spacing.get();
                }
                pos += spacing;
                pos_end += spacing;
            }
        }
        0 => {
            let counts: Vec<u32> = bg
                .data
                .borrow()
                .iter()
                .take(n_series.trunc::<u32>() as usize)
                .map(|s| s.len().trunc::<u32>())
                .collect();
            let max_count = counts.iter().copied().fold(0u32, |m, c| if c > m { c } else { m });
            if max_count == 0 {
                return;
            }
            let a = bg.graph.graph_area.get();
            let mut pos = a.left.to_f32_lossy() + bg.bar_spacing.get();
            let mut pos_end = bg.bar_width.get() + pos;
            // -0x70 / -0xb0 / r8 of the original: the previous bar's edges and
            // direction; -0x70 starts out holding the orientation word.
            let (mut top_f, mut bottom_f, mut dir) = (f32::from_bits(o.cast_unsigned()), 0.0f32, 0u32);
            for c in 0..max_count {
                if n_series.trunc::<u32>() != 0 {
                    let zero = bg.graph.axis_zero_position[za].get();
                    let l = cvtt(pos);
                    let r = cvtt(pos_end);
                    let mut pos_acc = zero;
                    let mut neg_acc = zero;
                    for (s, &cnt) in counts.iter().enumerate() {
                        if c >= cnt {
                            continue;
                        }
                        let v = bg.data.borrow()[s][c as usize];
                        if v == 0.0 {
                            continue;
                        }
                        if v > 0.0 {
                            let p = this.value_amount_to_pixel_amount(value_axis, v);
                            bottom_f = pos_acc.to_f32_lossy();
                            let t = pos_acc.wrapping_sub(p);
                            top_f = t.to_f32_lossy();
                            pos_acc = cvtt(top_f);
                            dir = 0;
                        } else if 0.0 > v {
                            let p = this.value_amount_to_pixel_amount(value_axis, v);
                            top_f = neg_acc.to_f32_lossy();
                            let b = neg_acc.wrapping_sub(p);
                            bottom_f = b.to_f32_lossy();
                            neg_acc = cvtt(bottom_f);
                            dir = 1;
                        }
                        let rect = Rect::new(l, cvtt(top_f), r, cvtt(bottom_f));
                        this.draw_bar(buf, &rect, s.trunc::<u32>(), dir);
                    }
                }
                let step = bg.bar_spacing.get() + bg.bar_width.get();
                pos += step;
                pos_end = bg.bar_width.get() + pos;
            }
        }
        _ => {}
    }
}

/// Draws the value axis via the base graph, then the category axis per category: major ticks half a spacing before the first bar, minor ticks at the middle of the category's bars.
/// In orientation 1, a side-by-side graph with more than one series draws its minor ticks from (m, s1) to (m, s2), where m is the middle and s1/s2 are the stack slots filled by the orientation-0 branch (0 when that branch did not run).
pub fn draw_ticks(this: &dyn BarGraphInterface, buf: &Rc<dyn BufferInterface>, axes: u32) {
    let bg = this.bar_graph();
    let g = this.graph();
    if axes & 2 != 0 && bg.orientation.get() == 0 {
        base::draw_ticks(this, buf, 2);
    }
    if axes & 1 != 0 && bg.orientation.get() == 1 {
        base::draw_ticks(this, buf, 1);
    }
    if !g.major_tick_usage[0].get()
        && !g.minor_tick_usage[0].get()
        && !g.major_tick_usage[1].get()
        && !g.minor_tick_usage[1].get()
    {
        return;
    }
    if bg.data.borrow().is_empty() {
        return;
    }
    if !buf.lock(lock::LINE) {
        return;
    }
    // -0x40 / -0x44 of the original frame.
    let (mut slot40, mut slot44) = (0i32, 0i32);
    let mut o = bg.orientation.get();
    let middle = |left: i32| -> i32 {
        let n = bg.series_count();
        let w = if bg.bar_graph_type.get() != 0 && n != 1 { u2f(n) * bg.bar_width.get() } else { bg.bar_width.get() };
        cvtt(w * 0.5 + left.to_f32_lossy())
    };
    if axes & 1 != 0 && o == 0 {
        let a = g.graph_area.get();
        let (mut major_y1, mut major_y2) = (0, 0);
        if g.major_tick_usage[0].get() {
            major_y2 = g.major_tick_length[0].get().wrapping_add(a.bottom);
            major_y1 = if g.major_tick_grid[0].get() { a.top } else { a.bottom };
        } else if !g.minor_tick_usage[0].get() {
            buf.unlock(lock::LINE);
            return;
        }
        if g.minor_tick_usage[0].get() {
            slot44 = g.minor_tick_length[0].get().wrapping_add(a.bottom);
            slot40 = if g.minor_tick_grid[0].get() { a.top } else { a.bottom };
        }
        let n = bg.data.borrow()[0].len().trunc::<u32>();
        if n == 0 {
            buf.unlock(lock::LINE);
            return;
        }
        for c in 0..n {
            let left = this.get_left_of_bar(c, 0);
            if g.major_tick_usage[0].get() {
                let x = cvtt(bg.bar_spacing.get() * -0.5 + left.to_f32_lossy());
                this.draw_line(buf, x, major_y1, x, major_y2, g.tick_color.get(), 1);
            }
            if g.minor_tick_usage[0].get() {
                let mx = middle(left);
                this.draw_line(buf, mx, slot40, mx, slot44, g.tick_color.get(), 1);
            }
        }
        o = bg.orientation.get();
    }
    if axes & 2 != 0 && o == 1 {
        let a = g.graph_area.get();
        let (mut minor_x1, mut minor_x2) = (0, 0);
        let (major_x1, major_x2) = if g.major_tick_usage[1].get() {
            (
                a.left.wrapping_sub(g.major_tick_length[1].get()),
                if g.major_tick_grid[1].get() { a.right } else { a.left },
            )
        } else if !g.minor_tick_usage[1].get() {
            buf.unlock(lock::LINE);
            return;
        } else {
            // The original copies one stale slot into the other here; the
            // major ticks are off, so neither is used.
            (0, 0)
        };
        if g.minor_tick_usage[1].get() {
            minor_x1 = a.left.wrapping_sub(g.minor_tick_length[1].get());
            minor_x2 = if g.minor_tick_grid[1].get() { a.right } else { a.left };
        }
        let n = bg.data.borrow()[0].len().trunc::<u32>();
        if n != 0 {
            for c in 0..n {
                let top = this.get_left_of_bar(c, 0);
                if g.major_tick_usage[1].get() {
                    let y = cvtt(bg.bar_spacing.get() * -0.5 + top.to_f32_lossy());
                    this.draw_line(buf, major_x1, y, major_x2, y, g.tick_color.get(), 1);
                }
                if g.minor_tick_usage[1].get() {
                    let ns = bg.series_count();
                    if bg.bar_graph_type.get() != 0 && ns != 1 {
                        let m = cvtt(u2f(ns) * bg.bar_width.get() * 0.5 + top.to_f32_lossy());
                        minor_x1 = m;
                        minor_x2 = m;
                        this.draw_line(buf, minor_x1, slot40, minor_x2, slot44, g.tick_color.get(), 1);
                    } else {
                        let m = cvtt(bg.bar_width.get() * 0.5 + top.to_f32_lossy());
                        this.draw_line(buf, minor_x1, m, minor_x2, m, g.tick_color.get(), 1);
                        slot40 = m;
                        slot44 = m;
                    }
                }
            }
        }
    }
    buf.unlock(lock::LINE);
}

/// Draws the value axis via the base graph, then the category names centred under (orientation 0) or left of (orientation 1) each category's bar rect, with alignment 1.
pub fn draw_tick_text(this: &dyn BarGraphInterface, buf: &Rc<dyn BufferInterface>, axes: u32) {
    let bg = this.bar_graph();
    let g = this.graph();
    let o = bg.orientation.get();
    if o == 0 {
        if axes & 2 != 0 && g.tick_text_drawing[1].get() {
            base::draw_tick_text(this, buf, 2);
        }
        if axes & 1 == 0 || !g.tick_text_drawing[0].get() || bg.data.borrow().is_empty() {
            return;
        }
        let font = g.axis_tick_font[0].borrow().clone();
        let Some(font) = font else { return };
        let color = g.axis_tick_color[0].get();
        let h = font.char_height(&[]);
        let tl = this.get_max_tick_length_for_axis(0);
        let n = category_count(bg);
        for i in 0..n {
            let name = bg.category_names.borrow().get(i as usize).cloned().unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let r = this.rect_of_bars_in_category(i).unwrap_or(Rect::new(0, 0, 0, 0));
            let w = font.get_string_width(name.as_bytes());
            let top = g.graph_area.get().bottom.wrapping_add(tl);
            let bottom = top.wrapping_add(h);
            let half_bars = r.right.wrapping_sub(r.left) / 2;
            let start = r.left.wrapping_sub(w / 2);
            let l = half_bars.wrapping_add(start).wrapping_sub(1);
            let right = w.wrapping_add(start.wrapping_add(half_bars)).wrapping_add(1);
            let rect = Rect::new(l, top, right, bottom);
            font.draw_text_paragraph(
                buf,
                &rect,
                name.as_bytes(),
                1,
                super::text_color(color),
                TEXT_DEFAULT,
                None,
                None,
            );
        }
        return;
    }
    if o != 1 {
        return;
    }
    if axes & 1 != 0 && g.tick_text_drawing[0].get() {
        base::draw_tick_text(this, buf, 1);
    }
    if axes & 2 == 0 || !g.tick_text_drawing[1].get() || bg.data.borrow().is_empty() {
        return;
    }
    let font = g.axis_tick_font[1].borrow().clone();
    let Some(font) = font else { return };
    let color = g.axis_tick_color[1].get();
    let h = font.char_height(&[]);
    let tl = this.get_max_tick_length_for_axis(1);
    let n = category_count(bg);
    if n == 0 {
        return;
    }
    let neg_half = (h / 2).wrapping_neg();
    let h1 = h.wrapping_add(1);
    for i in 0..n {
        let name = bg.category_names.borrow().get(i as usize).cloned().unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let r = this.rect_of_bars_in_category(i).unwrap_or(Rect::new(0, 0, 0, 0));
        let w = font.get_string_width(name.as_bytes());
        let right = g.graph_area.get().left.wrapping_sub(tl);
        let left = right.wrapping_sub(w);
        let top = r.top.wrapping_add(neg_half).wrapping_add(r.bottom.wrapping_sub(r.top) / 2);
        let rect = Rect::new(left, top, right, top.wrapping_add(h1));
        font.draw_text_paragraph(buf, &rect, name.as_bytes(), 1, super::text_color(color), TEXT_DEFAULT, None, None);
    }
}

fn category_count(bg: &WinBarGraph) -> u32 {
    let points = bg.data.borrow().first().map_or(0, std::vec::Vec::len) as u64;
    let names = bg.category_names.borrow().len() as u64;
    (if names >= points { points } else { names }).trunc::<u32>()
}
