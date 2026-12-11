//! Line graph: a series of values drawn as polylines with a symbol character at every point. Categories run along the x axis (orientation 0) or the y axis (orientation 1).
//! Out-of-range indices are ignored: where a read or write goes past the end of a vector (a `SetData` with a large index, `InsertData` or `RemoveData` beyond the end, `RemoveSeries` when the info vector is shorter, or `pop_back` on an empty vector), nothing is done for that element.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

use framework::math::Rect;

use super::{COLOR_UNSET, GraphInterface, TEXT_DEFAULT, WinGraph, base, cvtt, maxss, minss, u2f};
use crate::draw::{BufferInterface, FontInterface};
use crate::types::Point;
use crate::win::WinInterface;

use super::rzdraw::lock;
use crate::thread_state::THREAD_STATE;
use framework::cast::*;

/// Symbol font (`LoadDefaultFonts`: FontAcquire("windings", 0, 12, 0, true),
/// "dingbats" if that fails; both spelled so in the binary).
pub const FONT_WINDINGS: &str = "windings";
pub const FONT_DINGBATS: &str = "dingbats";
pub const SYMBOL_FONT_SIZE: u32 = 12;

/// `GraphOrientation`: categories along x (0) or along y (1).
pub const ORIENTATION_VERTICAL: i32 = 0;
pub const ORIENTATION_HORIZONTAL: i32 = 1;

/// `LineGraphSeriesInfo` (defaults from the sized constructor and `InsertSeries`: 0x4101 for
/// `use_symbol`, 12 for `symbol_size`, 1 for `draw_line`, 0 for `color`, 1 for `line_thickness`).
#[derive(Clone, Debug, PartialEq)]
pub struct LineGraphSeriesInfo {
    /// Whether to draw a symbol at every point (the first argument of `set_symbol_use`).
    pub use_symbol: bool,
    /// Symbol character ('A').
    pub symbol_char: u8,
    /// Symbol size (12; not used when drawing).
    pub symbol_size: u32,
    /// Whether to draw the polyline (the second argument of `set_symbol_use`).
    pub draw_line: bool,
    /// Line and symbol colour (0).
    pub color: u32,
    /// Line thickness (1).
    pub line_thickness: u32,
    /// A string with the series label.
    pub name: String,
}

impl Default for LineGraphSeriesInfo {
    fn default() -> Self {
        LineGraphSeriesInfo {
            use_symbol: true,
            symbol_char: b'A',
            symbol_size: 12,
            draw_line: true,
            color: 0,
            line_thickness: 1,
            name: String::new(),
        }
    }
}

fn default_series_info(i: usize) -> LineGraphSeriesInfo {
    THREAD_STATE.with(|tls| tls.line_default_series_info[i & 7].clone())
}

/// What the interface lookup (`IID_IGZLINEGRAPH`) hands out.
pub struct LineGraphIface {
    this: Weak<dyn LineGraphInterface>,
}

impl LineGraphIface {
    pub fn get(&self) -> Option<Rc<dyn LineGraphInterface>> {
        self.this.upgrade()
    }
}

/// The LineGraphInterface interface of a window.
pub fn query_line_graph(w: &dyn WinInterface) -> Option<Rc<dyn LineGraphInterface>> {
    let this = w.win().this()?;
    crate::win::typed_face(&this, this.clone().as_line_graph())
}

/// The WinLineGraph data of a window.
pub fn as_line_graph(w: &dyn WinInterface) -> Option<&WinLineGraph> {
    crate::win_class_as!(w, LineGraph)
}

/// Registers a line graph (or a type derived from it) and binds its
/// GraphInterface and LineGraphInterface interface objects.
pub fn finish_new_line_graph<T: LineGraphInterface>(obj: T) -> Rc<T> {
    let rc = super::finish_new_graph(obj);
    let dynrc: Rc<dyn LineGraphInterface> = rc.clone();
    let _ = rc.line_graph().iface.set(LineGraphIface { this: Rc::downgrade(&dynrc) });
    rc
}

/// `WinLineGraph`: the line graph control.
pub struct WinLineGraph {
    pub graph: WinGraph,
    iface: OnceCell<LineGraphIface>,
    /// The graph orientation (0).
    pub orientation: Cell<i32>,
    /// A list of lists of floats: the values of every series.
    pub data: RefCell<Vec<Vec<f32>>>,
    /// A list of `LineGraphSeriesInfo`.
    pub series_info: RefCell<Vec<LineGraphSeriesInfo>>,
    /// A list of strings: the category names.
    pub category_names: RefCell<Vec<String>>,
    /// The font used for symbols.
    pub symbol_font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The colour of the symbol font ([`COLOR_UNSET`]).
    pub symbol_font_color: Cell<u32>,
}

impl WinLineGraph {
    /// Starts from the base graph defaults, then enables major ticks and grid on the y axis only.
    pub fn new_data() -> WinLineGraph {
        let graph = WinGraph::new_data();
        graph.major_tick_usage[0].set(false);
        graph.major_tick_usage[1].set(true);
        graph.major_tick_grid[0].set(false);
        graph.major_tick_grid[1].set(true);
        WinLineGraph {
            graph,
            iface: OnceCell::new(),
            orientation: Cell::new(ORIENTATION_VERTICAL),
            data: RefCell::new(Vec::new()),
            series_info: RefCell::new(Vec::new()),
            category_names: RefCell::new(Vec::new()),
            symbol_font: RefCell::new(None),
            symbol_font_color: Cell::new(COLOR_UNSET),
        }
    }

    /// `new WinLineGraph()`.
    pub fn new() -> Rc<WinLineGraph> {
        finish_new_line_graph(WinLineGraph::new_data())
    }

    /// The bound LineGraphInterface interface object (None before [`finish_new_line_graph`]); lets a
    /// derived class answer its own face without a second the interface lookup through the shared window.
    pub fn line_iface(&self) -> Option<Rc<dyn LineGraphInterface>> {
        self.iface.get().and_then(LineGraphIface::get)
    }

    fn series_count(&self) -> u32 {
        self.data.borrow().len().trunc::<u32>()
    }

    /// `series == -1` means the only series when there is exactly one
    /// (`InsertData` / `RemoveData` / SetData(vector) / `AppendData`).
    fn resolve_series(&self, series: u32) -> u32 {
        if series == u32::MAX { if self.data.borrow().len() == 1 { 0 } else { u32::MAX } } else { series }
    }
}

impl Drop for WinLineGraph {
    /// Releases the symbol font, then shuts down the base graph, which releases its vectors.
    fn drop(&mut self) {
        let f = self.symbol_font.borrow_mut().take();
        drop(f);
        base::shutdown(&*self);
    }
}

impl WinInterface for WinLineGraph {
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::LineGraph(self))
    }
    crate::impl_win_plumbing!(graph.win);
    crate::impl_graph_win_slots!();

    // The interface lookup: GraphInterface, then LineGraphInterface, then Window's; both graph faces are the interface
    // objects bound by finish_new_line_graph (the most derived object).
    crate::win_interface_ids! { WinLineGraph { dyn super::GraphInterface, dyn LineGraphInterface } }
    fn as_graph(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn super::GraphInterface>> {
        let o = &self;
        o.graph.iface().and_then(super::GraphIface::get)
    }
    fn as_line_graph(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn LineGraphInterface>> {
        let o = &self;
        o.iface.get().and_then(LineGraphIface::get)
    }
    /// Delegates initialisation to the base graph.
    fn init(&self) -> bool {
        base::init(self)
    }
    /// Releases the symbol font, then shuts down the base graph.
    fn shutdown(&self) -> bool {
        let f = self.symbol_font.borrow_mut().take();
        drop(f);
        base::shutdown(self)
    }
}

impl GraphInterface for WinLineGraph {
    crate::impl_graph_plumbing!(graph);

    /// Delegates the complete redraw to the base graph.
    fn complete_redraw(&self, buf: Option<&Rc<dyn BufferInterface>>) {
        base::complete_redraw(self, buf);
    }
    /// Delegates line drawing to the base graph.
    fn draw_line(
        &self,
        buf: &Rc<dyn BufferInterface>,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        color: u32,
        thickness: u32,
    ) -> bool {
        base::draw_line(buf, x1, y1, x2, y2, color, thickness)
    }
    fn load_default_fonts(&self) {
        load_default_fonts(self);
    }
    fn draw_ticks(&self, buf: &Rc<dyn BufferInterface>, axes: u32) {
        draw_ticks(self, buf, axes);
    }
    fn draw_tick_text(&self, buf: &Rc<dyn BufferInterface>, axes: u32) {
        draw_tick_text(self, buf, axes);
    }
    fn draw_graph_data(&self, buf: &Rc<dyn BufferInterface>) {
        draw_graph_data(self, buf);
    }
    /// Returns the largest value across all series, whatever the axis. The search starts from the most negative `f32` value.
    fn get_highest_axis_value(&self, _axis: u32) -> f32 {
        let data = self.data.borrow();
        let mut m = -f32::MAX;
        for s in data.iter().take(data.len().trunc::<u32>() as usize) {
            for &v in s.iter().take(s.len().trunc::<u32>() as usize) {
                m = maxss(v, m);
            }
        }
        m
    }
    /// Returns the smallest value across all series. The search starts from `f32::MAX`.
    fn get_lowest_axis_value(&self, _axis: u32) -> f32 {
        let data = self.data.borrow();
        let mut m = f32::MAX;
        for s in data.iter().take(data.len().trunc::<u32>() as usize) {
            for &v in s.iter().take(s.len().trunc::<u32>() as usize) {
                m = minss(v, m);
            }
        }
        m
    }
}

impl LineGraphInterface for WinLineGraph {
    fn line_graph(&self) -> &WinLineGraph {
        self
    }
    fn as_line_graph_dyn(&self) -> &dyn LineGraphInterface {
        self
    }
}

/// The line graph interface. Its methods for the highest and lowest axis value, complete redraw,
/// drawing graph data, loading default fonts and returning the window interface are the
/// [`GraphInterface`] methods with the same meanings.
pub trait LineGraphInterface: GraphInterface {
    fn line_graph(&self) -> &WinLineGraph;
    fn as_line_graph_dyn(&self) -> &dyn LineGraphInterface;

    /// Sets the graph orientation.
    fn set_graph_orientation(&self, o: i32) {
        self.line_graph().orientation.set(o);
    }
    /// Sets the font used for symbols, and its colour.
    fn set_symbol_font(&self, font: Option<Rc<dyn FontInterface>>, color: u32) {
        let lg = self.line_graph();
        base::store_font(&lg.symbol_font, font);
        if color != COLOR_UNSET {
            lg.symbol_font_color.set(color);
        }
    }
    /// Sets the number of series. Both lists are resized, and every info is reset to
    /// `defaultSeriesInfoArray[i & 7]`.
    fn set_series_count(&self, n: u32) {
        let lg = self.line_graph();
        lg.data.borrow_mut().resize(n as usize, Vec::new());
        let mut info = lg.series_info.borrow_mut();
        info.resize(n as usize, LineGraphSeriesInfo::default());
        for i in 0..n as usize {
            info[i] = default_series_info(i);
        }
    }
    /// Inserts an empty series and a default info at `index` (nothing when it is past the end),
    /// or at the end for -1.
    fn insert_series(&self, index: u32) {
        let lg = self.line_graph();
        if index == u32::MAX {
            lg.data.borrow_mut().push(Vec::new());
            lg.series_info.borrow_mut().push(LineGraphSeriesInfo::default());
        } else {
            if lg.data.borrow().len() <= index as usize {
                return;
            }
            lg.data.borrow_mut().insert(index as usize, Vec::new());
            let mut info = lg.series_info.borrow_mut();
            let at = (index as usize).min(info.len());
            info.insert(at, LineGraphSeriesInfo::default());
        }
    }
    /// Removes the series and its info (-1: the last of each).
    fn remove_series(&self, index: u32) {
        let lg = self.line_graph();
        if index == u32::MAX {
            lg.data.borrow_mut().pop();
            lg.series_info.borrow_mut().pop();
        } else {
            if lg.data.borrow().len() <= index as usize {
                return;
            }
            lg.data.borrow_mut().remove(index as usize);
            let mut info = lg.series_info.borrow_mut();
            if (index as usize) < info.len() {
                info.remove(index as usize);
            }
        }
    }
    /// Removes every series by calling `remove_series(-1)` once per series.
    fn remove_all_series(&self) {
        let n = self.line_graph().series_count();
        for _ in 0..n {
            self.remove_series(u32::MAX);
        }
    }
    /// Sets whether symbols and the polyline are used for a series; series -1: all.
    fn set_symbol_use(&self, symbol: u32, line: u32, series: u32) {
        for_series(&self.line_graph().series_info, series, |i| {
            i.use_symbol = symbol != 0;
            i.draw_line = line != 0;
        });
    }
    /// Sets the symbol character for a series.
    fn set_symbol_character(&self, ch: u8, series: u32) {
        for_series(&self.line_graph().series_info, series, |i| i.symbol_char = ch);
    }
    /// Sets the symbol size for a series.
    fn set_symbol_size(&self, size: u32, series: u32) {
        for_series(&self.line_graph().series_info, series, |i| i.symbol_size = size);
    }
    /// Sets the colour of a series.
    fn set_series_color(&self, color: u32, series: u32) {
        for_series(&self.line_graph().series_info, series, |i| i.color = color);
    }
    /// Sets the name of a series.
    fn set_series_name(&self, name: &str, series: u32) {
        for_series(&self.line_graph().series_info, series, |i| i.name = name.to_string());
    }
    /// Sets the info of a series.
    fn set_series_info(&self, info: &LineGraphSeriesInfo, series: u32) {
        let mut v = self.line_graph().series_info.borrow_mut();
        if let Some(slot) = v.get_mut(series as usize) {
            *slot = info.clone();
        }
    }
    /// Inserts the info for a series: -1 appends; otherwise inserted before `series` when it
    /// exists.
    fn insert_series_info(&self, info: &LineGraphSeriesInfo, series: u32) {
        let mut v = self.line_graph().series_info.borrow_mut();
        if series == u32::MAX {
            v.push(info.clone());
            return;
        }
        if v.len() <= series as usize {
            return;
        }
        v.insert(series as usize, info.clone());
    }
    /// Removes the info for a series; -1 removes the last.
    fn remove_series_info(&self, series: u32) {
        let mut v = self.line_graph().series_info.borrow_mut();
        if series == u32::MAX {
            v.pop();
        } else {
            if v.len() <= series as usize {
                return;
            }
            v.remove(series as usize);
        }
    }
    /// Stores a category name at `index` (-1: a new last one), growing the list.
    fn insert_category_name(&self, name: &str, index: u32) {
        let mut v = self.line_graph().category_names.borrow_mut();
        let index = if index == u32::MAX { v.len().trunc::<u32>() } else { index };
        if v.len() <= index as usize {
            v.resize(index as usize + 1, String::new());
        }
        v[index as usize] = name.to_string();
    }
    /// Empties the name at `index` (-1: the last); the entry stays.
    fn remove_category_name(&self, index: u32) {
        let mut v = self.line_graph().category_names.borrow_mut();
        let index = if index == u32::MAX { (v.len().trunc::<u32>()).wrapping_sub(1) } else { index };
        if v.len() <= index as usize {
            return;
        }
        v[index as usize].clear();
    }
    fn remove_category_names(&self) {
        self.line_graph().category_names.borrow_mut().clear();
    }
    /// Inserts a value into a series; index -1 appends.
    fn insert_data(&self, v: f32, series: u32, index: u32) {
        let lg = self.line_graph();
        let series = lg.resolve_series(series);
        let mut data = lg.data.borrow_mut();
        let Some(s) = data.get_mut(series as usize) else { return };
        if index == u32::MAX {
            s.push(v);
        } else if index as usize <= s.len() {
            s.insert(index as usize, v);
        }
    }
    /// Removes the value at `index` in a series.
    fn remove_data(&self, index: u32, series: u32) {
        let lg = self.line_graph();
        let series = lg.resolve_series(series);
        let mut data = lg.data.borrow_mut();
        let Some(s) = data.get_mut(series as usize) else { return };
        if (index as usize) < s.len() {
            s.remove(index as usize);
        }
    }
    /// Sets the value at `index` in a series; index -1 appends
    /// (series -1 is not resolved here).
    fn set_data(&self, v: f32, index: u32, series: u32) {
        let mut data = self.line_graph().data.borrow_mut();
        let Some(s) = data.get_mut(series as usize) else { return };
        if index == u32::MAX {
            s.push(v);
        } else if let Some(slot) = s.get_mut(index as usize) {
            *slot = v;
        }
    }
    /// Sets the values of the given series from the slice.
    fn set_data_vec(&self, values: &[f32], series: u32) {
        let lg = self.line_graph();
        let n = lg.series_count();
        let series = if series == u32::MAX && n == 1 { 0 } else { series };
        if series >= n {
            return;
        }
        lg.data.borrow_mut()[series as usize] = values.to_vec();
    }
    /// Appends the supplied values to the given series.
    fn append_data(&self, values: &[f32], series: u32) {
        let lg = self.line_graph();
        let n = lg.series_count();
        let series = if series == u32::MAX && n == 1 { 0 } else { series };
        if series >= n || values.is_empty() {
            return;
        }
        lg.data.borrow_mut()[series as usize].extend_from_slice(values);
    }
    /// Returns the centre of data point `i` of n (the count of series 0, at least 2)
    /// spread over the graph area: from the left edge (orientation 0) or up from the bottom edge.
    fn get_center_of_data_point(&self, i: u32) -> i32 {
        let lg = self.line_graph();
        let denom = {
            let data = lg.data.borrow();
            match data.first() {
                Some(s) => {
                    let n = s.len().trunc::<u32>();
                    u2f((if n > 2 { n } else { 2 }) - 1)
                }
                None => 1.0,
            }
        };
        let a = lg.graph.graph_area.get();
        if lg.orientation.get() != 0 {
            let span = a.bottom.wrapping_sub(a.top).to_f32_lossy();
            a.bottom.wrapping_sub(cvtt(span * u2f(i) / denom))
        } else {
            let span = a.right.wrapping_sub(a.left).to_f32_lossy();
            cvtt(span * u2f(i) / denom).wrapping_add(a.left)
        }
    }
    /// Draws the symbol character centred on `pt` using a text-line draw call; a series colour
    /// other than [`COLOR_UNSET`] is set as the font colour around the call.
    fn draw_symbol(&self, buf: &Rc<dyn BufferInterface>, pt: &Point, series: u32) {
        let lg = self.line_graph();
        let (ch, color) = {
            let info = lg.series_info.borrow();
            let Some(i) = info.get(series as usize) else { return };
            (i.symbol_char, i.color)
        };
        let font = lg.symbol_font.borrow().clone();
        let Some(font) = font else { return };
        draw_symbol_char(&font, buf, pt, ch, color);
    }
    /// Draws the segment (l, t) → (r, b) in the series colour and thickness.
    fn draw_series_line(&self, buf: &Rc<dyn BufferInterface>, r: &Rect, series: u32) {
        let (color, thickness) = {
            let info = self.line_graph().series_info.borrow();
            let Some(i) = info.get(series as usize) else { return };
            (i.color, i.line_thickness)
        };
        self.draw_line(buf, r.left, r.top, r.right, r.bottom, color, thickness);
    }
    /// The [`GraphInterface`] interface.
    fn as_igz_graph(&self) -> Option<Rc<dyn GraphInterface>> {
        self.graph().iface().and_then(crate::controls::graph::GraphIface::get)
    }
}
framework::interface_id!(dyn LineGraphInterface = crate::controls::graph::IID_IGZLINEGRAPH);

/// The per-series setters: one series, or every series for -1.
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

/// The symbol drawing shared by the line and scatter graphs (DrawSymbol):
/// `CharWidth` of the character, CharHeight(0, 0), `DrawTextLine` at
/// `pt - (w >> 1, h >> 1)` (logical shifts) with colour and flags 0x8000000;
/// a colour other than [`COLOR_UNSET`] becomes the font colour for the call
/// (SetFontColor(color, 0x8000000), restored afterwards).
// Also called from the scatter graph, which hands over a `&Point`.
#[allow(clippy::trivially_copy_pass_by_ref)]
pub(crate) fn draw_symbol_char(
    font: &Rc<dyn FontInterface>,
    buf: &Rc<dyn BufferInterface>,
    pt: &Point,
    ch: u8,
    color: u32,
) {
    let text = [ch];
    let w = font.char_width(&text);
    let h = font.char_height(&[]);
    let x = pt.x.wrapping_sub(((w.cast_unsigned()) >> 1).cast_signed());
    let y = pt.y.wrapping_sub(((h.cast_unsigned()) >> 1).cast_signed());
    if color == COLOR_UNSET {
        font.draw_text_line(buf, x, y, &text, TEXT_DEFAULT, TEXT_DEFAULT, None, None);
    } else {
        let old = font.get_font_color();
        font.set_font_color(color, TEXT_DEFAULT);
        font.draw_text_line(buf, x, y, &text, TEXT_DEFAULT, TEXT_DEFAULT, None, None);
        font.set_font_color(old, TEXT_DEFAULT);
    }
}

/// Loads the symbol font if none is set, through the overridable setter, then loads the base graph's default fonts.
pub fn load_default_fonts(this: &dyn LineGraphInterface) {
    if this.line_graph().symbol_font.borrow().is_none()
        && let Some(f) = super::acquire_default_font(FONT_WINDINGS, FONT_DINGBATS, SYMBOL_FONT_SIZE)
    {
        this.set_symbol_font(Some(f), COLOR_UNSET);
    }
    base::load_default_fonts(this);
}

/// Draws the segments of every series that has lines, with the line-drawing state held around them. Then draws the symbols of every series that has symbols, between locking and unlocking the symbol font for use. Values map to pixels through the clamped value-to-pixel conversion: on y for orientation 0, on x otherwise.
/// In orientation 1 the segment rect is built as (p1, c0, p0, c1), so the two value coordinates are swapped. The symbol pass draws as many points per series as the last series with lines has (the first series' count when none has lines). Points a series does not have are skipped.
pub fn draw_graph_data(this: &dyn LineGraphInterface, buf: &Rc<dyn BufferInterface>) {
    let lg = this.line_graph();
    let n_series = (lg.data.borrow().len().trunc::<u32>()).cast_signed();
    if n_series == 0 {
        return;
    }
    let mut n_points = lg.data.borrow()[0].len() as u64;
    if n_points.trunc::<u32>() == 0 {
        return;
    }
    let axis = u32::from(lg.orientation.get() == 0);
    if buf.lock(lock::LINE) {
        for s in 0..n_series.max(0).wrap::<usize>() {
            let draws_line = lg.series_info.borrow().get(s).is_some_and(|i| i.draw_line);
            if !draws_line {
                continue;
            }
            let cnt = lg.data.borrow().get(s).map_or(0, std::vec::Vec::len) as u64;
            n_points = cnt;
            if (cnt.trunc::<u32>().cast_signed()) < 2 {
                continue;
            }
            let last = u64::from(cnt.trunc::<u32>() - 1) - 1;
            let mut i: u64 = 0;
            loop {
                let (start_val, end_val) = {
                    let d = lg.data.borrow();
                    (d[s][i.wrap::<usize>()], d[s][i.wrap::<usize>() + 1])
                };
                let c0 = this.get_center_of_data_point(i.trunc::<u32>());
                let p0 = this.value_to_pixel(axis, start_val, true);
                let c1 = this.get_center_of_data_point(i.trunc::<u32>() + 1);
                let p1 = this.value_to_pixel(axis, end_val, true);
                let mut r = Rect::new(c0, p0, c1, p1);
                if lg.orientation.get() == 1 {
                    r = Rect::new(p1, c0, p0, c1);
                }
                this.draw_series_line(buf, &r, s.trunc::<u32>());
                if last == i {
                    break;
                }
                i += 1;
            }
        }
        buf.unlock(lock::LINE);
    }
    let font = lg.symbol_font.borrow().clone();
    let Some(font) = font else { return };
    if !font.lock_surface_for_font_use(buf) {
        return;
    }
    let count = n_points.trunc::<u32>();
    for s in 0..n_series.max(0).wrap::<usize>() {
        let uses_symbol = lg.series_info.borrow().get(s).is_some_and(|i| i.use_symbol);
        if !uses_symbol || (count.cast_signed()) <= 0 {
            continue;
        }
        for i in 0..count {
            let v = lg.data.borrow().get(s).and_then(|d| d.get(i as usize).copied());
            let Some(v) = v else { continue };
            let c = this.get_center_of_data_point(i);
            let p = this.value_to_pixel(axis, v, true);
            let pt = if lg.orientation.get() == 1 { Point::new(p, c) } else { Point::new(c, p) };
            this.draw_symbol(buf, &pt, s.trunc::<u32>());
        }
    }
    font.unlock_surface_for_font_use(buf);
}

/// Draws the value axis via the base graph's tick drawing (y for orientation 0, x for orientation 1). Then draws the category axis: minor ticks at every data point (the first at the left or top edge, the last at the right or bottom edge), and major ticks halfway between neighbouring points.
/// In orientation 1 the major tick position comes from a variable that only the orientation-0 loop sets. It is kept and starts at 0 so it is initialised.
pub fn draw_ticks(this: &dyn LineGraphInterface, buf: &Rc<dyn BufferInterface>, axes: u32) {
    let lg = this.line_graph();
    let g = this.graph();
    if axes & 2 != 0 && lg.orientation.get() == 0 {
        base::draw_ticks(this, buf, 2);
    }
    if axes & 1 != 0 && lg.orientation.get() == 1 {
        base::draw_ticks(this, buf, 1);
    }
    if !g.major_tick_usage[0].get()
        && !g.minor_tick_usage[0].get()
        && !g.major_tick_usage[1].get()
        && !g.minor_tick_usage[1].get()
    {
        return;
    }
    if lg.data.borrow().is_empty() {
        return;
    }
    if !buf.lock(lock::LINE) {
        return;
    }
    // -0x34 of the original frame: the last centre of the x loop.
    let mut stale_center: i32 = 0;
    let o = lg.orientation.get();
    let mut x_part_ran = false;
    if axes & 1 != 0 && o == 0 {
        let a = g.graph_area.get();
        let (mut major_y1, mut major_y2, mut minor_y1, mut minor_y2) = (0, 0, 0, 0);
        let mut go = true;
        if g.major_tick_usage[0].get() {
            major_y2 = g.major_tick_length[0].get().wrapping_add(a.bottom);
            major_y1 = if g.major_tick_grid[0].get() { a.top } else { a.bottom };
        } else if !g.minor_tick_usage[0].get() {
            go = false;
        }
        if go && g.minor_tick_usage[0].get() {
            minor_y2 = g.minor_tick_length[0].get().wrapping_add(a.bottom);
            minor_y1 = if g.minor_tick_grid[0].get() { a.top } else { a.bottom };
        }
        if go {
            let n = lg.data.borrow()[0].len().trunc::<u32>();
            if n == 0 {
                go = false;
            }
            if go {
                let mut i: u32 = 0;
                loop {
                    let c = this.get_center_of_data_point(i);
                    stale_center = c;
                    if g.minor_tick_usage[0].get() {
                        let x = if i == 0 {
                            g.graph_area.get().left
                        } else if i.wrapping_sub(n) == u32::MAX {
                            g.graph_area.get().right
                        } else {
                            c
                        };
                        this.draw_line(buf, x, minor_y1, x, minor_y2, g.tick_color.get(), 1);
                    }
                    i = i.wrapping_add(1);
                    if g.major_tick_usage[0].get() && i < n {
                        let c2 = this.get_center_of_data_point(i);
                        let mid = c2.wrapping_add(c) / 2;
                        this.draw_line(buf, mid, major_y1, mid, major_y2, g.tick_color.get(), 1);
                    }
                    if i.wrapping_sub(n) == 0 {
                        break;
                    }
                }
                x_part_ran = true;
            }
        }
        if !go {
            buf.unlock(lock::LINE);
            return;
        }
    }
    let o = if x_part_ran { lg.orientation.get() } else { o };
    if axes & 2 != 0 && o == 1 {
        let a = g.graph_area.get();
        let (mut major_x1, mut major_x2, mut minor_x1, mut minor_x2) = (0, 0, 0, 0);
        let mut go = true;
        if g.major_tick_usage[1].get() {
            major_x1 = a.left.wrapping_sub(g.major_tick_length[1].get());
            major_x2 = if g.major_tick_grid[1].get() { a.right } else { a.left };
        } else if !g.minor_tick_usage[1].get() {
            go = false;
        }
        if go && g.minor_tick_usage[1].get() {
            minor_x1 = a.left.wrapping_sub(g.minor_tick_length[1].get());
            minor_x2 = if g.minor_tick_grid[1].get() { a.right } else { a.left };
        }
        if go {
            let n = lg.data.borrow()[0].len().trunc::<u32>();
            if n != 0 {
                let mut i: u32 = 0;
                loop {
                    let c = this.get_center_of_data_point(i);
                    if g.minor_tick_usage[1].get() {
                        let y = if i == 0 {
                            g.graph_area.get().top
                        } else if i.wrapping_sub(n) == u32::MAX {
                            g.graph_area.get().bottom
                        } else {
                            c
                        };
                        this.draw_line(buf, minor_x1, y, minor_x2, y, g.tick_color.get(), 1);
                    }
                    i = i.wrapping_add(1);
                    if g.major_tick_usage[1].get() && i < n {
                        let c2 = this.get_center_of_data_point(i);
                        let mid = c2.wrapping_add(stale_center) / 2;
                        this.draw_line(buf, major_x1, mid, major_x2, mid, g.tick_color.get(), 1);
                    }
                    if i.wrapping_sub(n) == 0 {
                        break;
                    }
                }
            }
        }
    }
    buf.unlock(lock::LINE);
}

/// Draws the value axis via the base graph's tick text. Then draws the category names, as many as there are names and points in series 0, centred on their points with paragraph drawing (alignment 1). They stay inside the graph area: below the x ticks for orientation 0, or right-aligned to the left of the y ticks for orientation 1.
pub fn draw_tick_text(this: &dyn LineGraphInterface, buf: &Rc<dyn BufferInterface>, axes: u32) {
    let lg = this.line_graph();
    let g = this.graph();
    let o = lg.orientation.get();
    if o == 0 {
        if axes & 2 != 0 && g.tick_text_drawing[1].get() {
            base::draw_tick_text(this, buf, 2);
        }
        if axes & 1 == 0 || !g.tick_text_drawing[0].get() || lg.data.borrow().is_empty() {
            return;
        }
        let font = g.axis_tick_font[0].borrow().clone();
        let Some(font) = font else { return };
        let color = g.axis_tick_color[0].get();
        let h = font.char_height(&[]);
        let tl = this.get_max_tick_length_for_axis(0);
        let n = category_count(lg);
        for i in 0..n {
            let name = lg.category_names.borrow().get(i as usize).cloned().unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let w = font.get_string_width(name.as_bytes());
            let top = g.graph_area.get().bottom.wrapping_add(tl);
            let bottom = top.wrapping_add(h);
            let c = this.get_center_of_data_point(i);
            let half = w / 2;
            let lv = c.wrapping_sub(half);
            let mut l = c.wrapping_sub(half).wrapping_sub(1);
            let mut r = w.wrapping_add(lv).wrapping_add(1);
            let left = g.graph_area.get().left;
            if left >= lv {
                l = left;
                r = w.wrapping_add(2).wrapping_add(left);
            }
            let right = g.graph_area.get().right;
            let over = right.wrapping_sub(r);
            if right < r {
                l = over.wrapping_add(l);
                r = right;
            }
            let rect = Rect::new(l, top, r, bottom);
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
    if axes & 2 == 0 || !g.tick_text_drawing[1].get() || lg.data.borrow().is_empty() {
        return;
    }
    let font = g.axis_tick_font[1].borrow().clone();
    let Some(font) = font else { return };
    let color = g.axis_tick_color[1].get();
    let h = font.char_height(&[]);
    let tl = this.get_max_tick_length_for_axis(1);
    let n = category_count(lg);
    if n == 0 {
        return;
    }
    let half = h / 2;
    let h2 = h.wrapping_add(2);
    for i in 0..n {
        let name = lg.category_names.borrow().get(i as usize).cloned().unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let w = font.get_string_width(name.as_bytes());
        let r = g.graph_area.get().left.wrapping_sub(tl);
        let l = r.wrapping_sub(w);
        let c = this.get_center_of_data_point(i);
        let mut t = c.wrapping_sub(half);
        let mut b = h2.wrapping_add(t);
        let top = g.graph_area.get().top;
        if top > t {
            t = top;
            b = h2.wrapping_add(top);
        }
        let bottom = g.graph_area.get().bottom;
        let over = bottom.wrapping_sub(b);
        if bottom < b {
            t = over.wrapping_add(t);
            b = bottom;
        }
        let rect = Rect::new(l, t, r, b);
        font.draw_text_paragraph(buf, &rect, name.as_bytes(), 1, super::text_color(color), TEXT_DEFAULT, None, None);
    }
}

/// min(category names, points of series 0), as an unsigned count.
fn category_count(lg: &WinLineGraph) -> u32 {
    let points = lg.data.borrow().first().map_or(0, std::vec::Vec::len) as u64;
    let names = lg.category_names.borrow().len() as u64;
    (if names >= points { points } else { names }).trunc::<u32>()
}
