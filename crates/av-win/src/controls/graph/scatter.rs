//! Scatter graph: a set of series, each a list of (x, y) points drawn as symbol characters and optionally joined by lines. The graph area is square and, by default, both axes share the same automatic range.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

use framework::math::Rect;

use super::line::{FONT_DINGBATS, FONT_WINDINGS, SYMBOL_FONT_SIZE, draw_symbol_char};
use super::{COLOR_UNSET, GraphInterface, WinGraph, base, maxss, minss};
use crate::draw::{BufferInterface, FontInterface};
use crate::thread_state::THREAD_STATE;
use crate::types::Point;
use crate::win::WinInterface;
use framework::cast::*;

/// Point2DFloat32.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point2F {
    pub x: f32,
    pub y: f32,
}

impl Point2F {
    pub const fn new(x: f32, y: f32) -> Self {
        Point2F { x, y }
    }
}

/// `ScatterGraphSeriesInfo`. The series-list constructor and `insert_series` set symbol 'A', size
/// 12, colour 0 and an empty name; the line-drawing flag (`draw_lines`) is left uninitialised there
/// (false here).
#[derive(Clone, Debug, PartialEq)]
pub struct ScatterGraphSeriesInfo {
    /// The marker character ('A').
    pub symbol_char: u8,
    /// The marker size (12; not used when drawing).
    pub symbol_size: u32,
    /// The marker and line colour (0).
    pub color: u32,
    /// The series name, a string.
    pub name: String,
    /// Whether to join the points with lines.
    pub draw_lines: bool,
}

impl Default for ScatterGraphSeriesInfo {
    fn default() -> Self {
        ScatterGraphSeriesInfo { symbol_char: b'A', symbol_size: 12, color: 0, name: String::new(), draw_lines: false }
    }
}

fn default_series_info(i: usize) -> ScatterGraphSeriesInfo {
    THREAD_STATE.with(|tls| tls.scatter_default_series_info[i & 7].clone())
}

/// What the interface lookup (`IID_IGZSCATTERGRAPH`) hands out.
pub struct ScatterGraphIface {
    this: Weak<dyn ScatterGraphInterface>,
}

impl ScatterGraphIface {
    pub fn get(&self) -> Option<Rc<dyn ScatterGraphInterface>> {
        self.this.upgrade()
    }
}

/// The ScatterGraphInterface interface of a window.
pub fn query_scatter_graph(w: &dyn WinInterface) -> Option<Rc<dyn ScatterGraphInterface>> {
    let this = w.win().this()?;
    crate::win::typed_face(&this, this.clone().as_scatter_graph())
}

/// The WinScatterGraph data of a window.
pub fn as_scatter_graph(w: &dyn WinInterface) -> Option<&WinScatterGraph> {
    crate::win_class_as!(w, ScatterGraph)
}

/// Registers a scatter graph (or a derived type) and binds its interfaces.
pub fn finish_new_scatter_graph<T: ScatterGraphInterface>(obj: T) -> Rc<T> {
    let rc = super::finish_new_graph(obj);
    let dynrc: Rc<dyn ScatterGraphInterface> = rc.clone();
    let _ = rc.scatter_graph().iface.set(ScatterGraphIface { this: Rc::downgrade(&dynrc) });
    rc
}

/// The scatter graph control, exposed through the `ScatterGraphInterface` trait.
pub struct WinScatterGraph {
    pub graph: WinGraph,
    iface: OnceCell<ScatterGraphIface>,
    /// Automatic min and max cover both axes (true).
    pub same_axis_range: Cell<bool>,
    /// A list of lists of 2D float points.
    pub data: RefCell<Vec<Vec<Point2F>>>,
    /// A list of series info records.
    pub series_info: RefCell<Vec<ScatterGraphSeriesInfo>>,
    /// The symbol font.
    pub symbol_font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The symbol font colour ([`COLOR_UNSET`]).
    pub symbol_font_color: Cell<u32>,
}

impl WinScatterGraph {
    /// Constructor: starts from the base graph defaults and enables tick text on both axes.
    pub fn new_data() -> WinScatterGraph {
        let graph = WinGraph::new_data();
        graph.tick_text_drawing[0].set(true);
        graph.tick_text_drawing[1].set(true);
        WinScatterGraph {
            graph,
            iface: OnceCell::new(),
            same_axis_range: Cell::new(true),
            data: RefCell::new(Vec::new()),
            series_info: RefCell::new(Vec::new()),
            symbol_font: RefCell::new(None),
            symbol_font_color: Cell::new(COLOR_UNSET),
        }
    }

    /// `new WinScatterGraph()`.
    pub fn new() -> Rc<WinScatterGraph> {
        finish_new_scatter_graph(WinScatterGraph::new_data())
    }

    fn series_count(&self) -> u32 {
        self.data.borrow().len().trunc::<u32>()
    }

    fn resolve_series(&self, series: u32) -> u32 {
        if series == u32::MAX { if self.data.borrow().len() == 1 { 0 } else { u32::MAX } } else { series }
    }

    /// The x (axis 0) or y (axis 1) extreme of every point, from `start`.
    fn axis_extreme(&self, axis: u32, start: f32, highest: bool) -> f32 {
        if axis > 1 {
            return start;
        }
        let data = self.data.borrow();
        let mut m = start;
        for s in data.iter().take(data.len().trunc::<u32>() as usize) {
            for p in s.iter().take(s.len().trunc::<u32>() as usize) {
                let v = if axis == 0 { p.x } else { p.y };
                m = if highest { maxss(v, m) } else { minss(v, m) };
            }
        }
        m
    }
}

impl Drop for WinScatterGraph {
    /// Releases the symbol font, then runs the base graph's shutdown.
    fn drop(&mut self) {
        let f = self.symbol_font.borrow_mut().take();
        drop(f);
        base::shutdown(&*self);
    }
}

impl WinInterface for WinScatterGraph {
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::ScatterGraph(self))
    }
    crate::impl_win_plumbing!(graph.win);
    crate::impl_graph_win_slots!();

    // The interface lookup: GraphInterface, then ScatterGraphInterface, then Window's; both graph faces are the interface
    // objects bound by finish_new_scatter_graph (the most derived object).
    crate::win_interface_ids! { WinScatterGraph { dyn super::GraphInterface, dyn ScatterGraphInterface } }
    fn as_graph(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn super::GraphInterface>> {
        let o = &self;
        o.graph.iface().and_then(super::GraphIface::get)
    }
    fn as_scatter_graph(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn ScatterGraphInterface>> {
        let o = &self;
        o.iface.get().and_then(ScatterGraphIface::get)
    }
    /// Initialises the base graph.
    fn init(&self) -> bool {
        base::init(self)
    }
    /// Releases the symbol font, then runs the base graph's shutdown.
    fn shutdown(&self) -> bool {
        let f = self.symbol_font.borrow_mut().take();
        drop(f);
        base::shutdown(self)
    }
}

impl GraphInterface for WinScatterGraph {
    crate::impl_graph_plumbing!(graph);

    /// Runs the base graph's complete redraw.
    fn complete_redraw(&self, buf: Option<&Rc<dyn BufferInterface>>) {
        base::complete_redraw(self, buf);
    }
    /// Loads the symbol font as "windings" at 12 point, falling back to "dingbats" at 12, then loads the base graph's default fonts.
    fn load_default_fonts(&self) {
        if self.symbol_font.borrow().is_none()
            && let Some(f) = super::acquire_default_font(FONT_WINDINGS, FONT_DINGBATS, SYMBOL_FONT_SIZE)
        {
            self.set_symbol_font(Some(f), COLOR_UNSET);
        }
        base::load_default_fonts(self);
    }
    fn draw_graph_data(&self, buf: &Rc<dyn BufferInterface>) {
        draw_graph_data(self, buf);
    }
    /// Returns the largest x (axis 0) or y (axis 1) across all points, starting from `-FLT_MAX`.
    fn get_highest_axis_value(&self, axis: u32) -> f32 {
        self.axis_extreme(axis, -f32::MAX, true)
    }
    /// Returns the smallest value on the given axis across all points, starting from `FLT_MAX`.
    fn get_lowest_axis_value(&self, axis: u32) -> f32 {
        self.axis_extreme(axis, f32::MAX, false)
    }
    /// The base graph's rect, made square by shortening its longer side.
    fn get_automatic_graph_area_rect(&self, r: &mut Rect) {
        let mut t = Rect::new(0, 0, 0, 0);
        base::get_automatic_graph_area_rect(self, &mut t);
        let w = t.right.wrapping_sub(t.left);
        let h = t.bottom.wrapping_sub(t.top);
        if w > h {
            t.right = h.wrapping_add(t.left);
        } else if h > w {
            t.bottom = w.wrapping_add(t.top);
        }
        *r = t;
    }
    /// When the axes share one range, uses the lower of both axes' lowest values (0 when not negative) divided by 0.9. Otherwise uses the axis' lowest value divided by 0.9 when it is negative, else 0.
    fn get_automatic_axis_min_value(&self, axis: u32, out: &mut f32) {
        if self.same_axis_range.get() {
            let a = self.get_lowest_axis_value(0);
            let b = self.get_lowest_axis_value(1);
            let a = if 0.0 <= a { 0.0 } else { a };
            let b = if 0.0 <= b { 0.0 } else { b };
            *out = minss(a, b) / 0.9;
            return;
        }
        let v = self.get_lowest_axis_value(axis);
        *out = if v >= 0.0 { 0.0 } else { v / 0.9 };
    }
    /// As the minimum, but using the highest values, with 0 when not positive.
    fn get_automatic_axis_max_value(&self, axis: u32, out: &mut f32) {
        if self.same_axis_range.get() {
            let a = self.get_highest_axis_value(0);
            let b = self.get_highest_axis_value(1);
            let a = if a <= 0.0 { 0.0 } else { a };
            let b = if b <= 0.0 { 0.0 } else { b };
            *out = maxss(a, b) / 0.9;
            return;
        }
        let v = self.get_highest_axis_value(axis);
        *out = if 0.0 >= v { 0.0 } else { v / 0.9 };
    }
}

impl ScatterGraphInterface for WinScatterGraph {
    fn scatter_graph(&self) -> &WinScatterGraph {
        self
    }
    fn as_scatter_graph_dyn(&self) -> &dyn ScatterGraphInterface {
        self
    }
}

/// The scatter graph interface. Its methods from [`GraphInterface`] cover the automatic graph area
/// rectangle, the automatic axis minimum and maximum values, the highest and lowest axis values, a
/// complete redraw, drawing the graph data, loading the default fonts, and returning the window
/// interface.
pub trait ScatterGraphInterface: GraphInterface {
    fn scatter_graph(&self) -> &WinScatterGraph;
    fn as_scatter_graph_dyn(&self) -> &dyn ScatterGraphInterface;

    fn set_symbol_font(&self, font: Option<Rc<dyn FontInterface>>, color: u32) {
        let sg = self.scatter_graph();
        base::store_font(&sg.symbol_font, font);
        if color != COLOR_UNSET {
            sg.symbol_font_color.set(color);
        }
    }
    /// Sets the number of series: both lists are resized, and every info is reset to
    /// `defaultSeriesInfoArray[i & 7]` (symbol, size, colour, name and the line flag).
    fn set_series_count(&self, n: u32) {
        let sg = self.scatter_graph();
        sg.data.borrow_mut().resize(n as usize, Vec::new());
        let mut info = sg.series_info.borrow_mut();
        info.resize(n as usize, ScatterGraphSeriesInfo::default());
        for i in 0..n as usize {
            info[i] = default_series_info(i);
        }
    }
    fn insert_series(&self, index: u32) {
        let sg = self.scatter_graph();
        if index == u32::MAX {
            sg.data.borrow_mut().push(Vec::new());
            sg.series_info.borrow_mut().push(ScatterGraphSeriesInfo::default());
        } else {
            if sg.data.borrow().len() <= index as usize {
                return;
            }
            sg.data.borrow_mut().insert(index as usize, Vec::new());
            let mut info = sg.series_info.borrow_mut();
            let at = (index as usize).min(info.len());
            info.insert(at, ScatterGraphSeriesInfo::default());
        }
    }
    fn remove_series(&self, index: u32) {
        let sg = self.scatter_graph();
        if index == u32::MAX {
            sg.data.borrow_mut().pop();
            sg.series_info.borrow_mut().pop();
        } else {
            if sg.data.borrow().len() <= index as usize {
                return;
            }
            sg.data.borrow_mut().remove(index as usize);
            let mut info = sg.series_info.borrow_mut();
            if (index as usize) < info.len() {
                info.remove(index as usize);
            }
        }
    }
    /// Sets the symbol character of a series; -1: all series.
    fn set_symbol_character(&self, ch: u8, series: u32) {
        for_series(&self.scatter_graph().series_info, series, |i| i.symbol_char = ch);
    }
    fn set_symbol_size(&self, size: u32, series: u32) {
        for_series(&self.scatter_graph().series_info, series, |i| i.symbol_size = size);
    }
    fn set_series_color(&self, color: u32, series: u32) {
        for_series(&self.scatter_graph().series_info, series, |i| i.color = color);
    }
    fn set_series_name(&self, name: &str, series: u32) {
        for_series(&self.scatter_graph().series_info, series, |i| i.name = name.to_string());
    }
    fn set_series_line_drawing(&self, on: bool, series: u32) {
        for_series(&self.scatter_graph().series_info, series, |i| i.draw_lines = on);
    }
    fn set_series_info(&self, info: &ScatterGraphSeriesInfo, series: u32) {
        let mut v = self.scatter_graph().series_info.borrow_mut();
        if let Some(slot) = v.get_mut(series as usize) {
            *slot = info.clone();
        }
    }
    fn insert_series_info(&self, info: &ScatterGraphSeriesInfo, series: u32) {
        let mut v = self.scatter_graph().series_info.borrow_mut();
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
        let mut v = self.scatter_graph().series_info.borrow_mut();
        if series == u32::MAX {
            v.pop();
        } else {
            if v.len() <= series as usize {
                return;
            }
            v.remove(series as usize);
        }
    }
    fn insert_data(&self, p: Point2F, series: u32, index: u32) {
        let sg = self.scatter_graph();
        let series = sg.resolve_series(series);
        let mut data = sg.data.borrow_mut();
        let Some(s) = data.get_mut(series as usize) else { return };
        if index != u32::MAX {
            if index as usize <= s.len() {
                s.insert(index as usize, p);
            }
            return;
        }
        s.push(p);
    }
    /// The point overload, called directly.
    fn insert_data_xy(&self, x: f32, y: f32, series: u32, index: u32) {
        insert_data_point(self.as_scatter_graph_dyn(), Point2F::new(x, y), series, index);
    }
    fn remove_data(&self, index: u32, series: u32) {
        let sg = self.scatter_graph();
        let series = sg.resolve_series(series);
        let mut data = sg.data.borrow_mut();
        let Some(s) = data.get_mut(series as usize) else { return };
        if (index as usize) < s.len() {
            s.remove(index as usize);
        }
    }
    fn set_data(&self, p: Point2F, index: u32, series: u32) {
        let mut data = self.scatter_graph().data.borrow_mut();
        let Some(s) = data.get_mut(series as usize) else { return };
        if index != u32::MAX {
            if let Some(slot) = s.get_mut(index as usize) {
                *slot = p;
            }
            return;
        }
        s.push(p);
    }
    /// The point overload, called directly.
    fn set_data_xy(&self, x: f32, y: f32, index: u32, series: u32) {
        set_data_point(self.as_scatter_graph_dyn(), Point2F::new(x, y), index, series);
    }
    /// Replaces the points of the given series with the supplied points.
    fn set_data_vec(&self, points: &[Point2F], series: u32) {
        let sg = self.scatter_graph();
        let n = sg.series_count();
        let series = if series == u32::MAX && n == 1 { 0 } else { series };
        if series >= n {
            return;
        }
        sg.data.borrow_mut()[series as usize] = points.to_vec();
    }
    /// Appends the supplied points to the given series.
    fn append_data(&self, points: &[Point2F], series: u32) {
        let sg = self.scatter_graph();
        let n = sg.series_count();
        let series = if series == u32::MAX && n == 1 { 0 } else { series };
        if series >= n || points.len().trunc::<u32>() == 0 {
            return;
        }
        sg.data.borrow_mut()[series as usize].extend_from_slice(points);
    }
    /// Draws one symbol at the point, using this graph's symbol font.
    fn draw_symbol(&self, buf: &Rc<dyn BufferInterface>, pt: &Point, series: u32) {
        let sg = self.scatter_graph();
        let (ch, color) = {
            let info = sg.series_info.borrow();
            let Some(i) = info.get(series as usize) else { return };
            (i.symbol_char, i.color)
        };
        let font = sg.symbol_font.borrow().clone();
        let Some(font) = font else { return };
        draw_symbol_char(&font, buf, pt, ch, color);
    }
    /// The [`GraphInterface`] interface.
    fn as_igz_graph(&self) -> Option<Rc<dyn GraphInterface>> {
        self.graph().iface().and_then(crate::controls::graph::GraphIface::get)
    }
}
framework::interface_id!(dyn ScatterGraphInterface = crate::controls::graph::IID_IGZSCATTERGRAPH);

/// Inserts one point at the given index in a series. Called directly rather than through dynamic dispatch by the float overload.
fn insert_data_point(this: &dyn ScatterGraphInterface, p: Point2F, series: u32, index: u32) {
    let sg = this.scatter_graph();
    let series = sg.resolve_series(series);
    let mut data = sg.data.borrow_mut();
    let Some(s) = data.get_mut(series as usize) else { return };
    if index != u32::MAX {
        if index as usize <= s.len() {
            s.insert(index as usize, p);
        }
        return;
    }
    s.push(p);
}

/// Sets one point at the given index in a series. Called directly rather than through dynamic dispatch by the float overload.
fn set_data_point(this: &dyn ScatterGraphInterface, p: Point2F, index: u32, series: u32) {
    let mut data = this.scatter_graph().data.borrow_mut();
    let Some(s) = data.get_mut(series as usize) else { return };
    if index != u32::MAX {
        if let Some(slot) = s.get_mut(index as usize) {
            *slot = p;
        }
        return;
    }
    s.push(p);
}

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

/// Draws the data with the symbol font locked for font use. For every series, and for as many points as series 0 has, maps each point to pixels on both axes (clamped). When the series joins its points, draws a line from the previous point in the series colour with thickness 1. Then draws the symbol.
/// Nothing is drawn without a symbol font, and points missing from shorter series are skipped.
pub fn draw_graph_data(this: &dyn ScatterGraphInterface, buf: &Rc<dyn BufferInterface>) {
    let sg = this.scatter_graph();
    let n_series = sg.series_count();
    if n_series == 0 {
        return;
    }
    let n_points = sg.data.borrow()[0].len().trunc::<u32>();
    if n_points == 0 {
        return;
    }
    let font = sg.symbol_font.borrow().clone();
    let Some(font) = font else { return };
    if !font.lock_surface_for_font_use(buf) {
        return;
    }
    let (mut prev_x, mut prev_y) = (0i32, 0i32);
    for s in 0..n_series {
        let (draw_lines, color) = {
            let info = sg.series_info.borrow();
            info.get(s as usize).map_or((false, 0), |i| (i.draw_lines, i.color))
        };
        for i in 0..n_points {
            let p = sg.data.borrow().get(s as usize).and_then(|d| d.get(i as usize).copied());
            let Some(p) = p else { continue };
            let px = this.value_to_pixel(0, p.x, true);
            let py = this.value_to_pixel(1, p.y, true);
            if draw_lines && i != 0 {
                this.draw_line(buf, prev_x, prev_y, px, py, color, 1);
            }
            prev_x = px;
            prev_y = py;
            this.draw_symbol(buf, &Point::new(px, py), s);
        }
    }
    font.unlock_surface_for_font_use(buf);
}
