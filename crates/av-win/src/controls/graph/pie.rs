//! Pie graph: one value per series, drawn as the slices of a disk. In view 0 it is a flat filled ellipse in the graph area. In view 1 it is a 3D disk made of two mask buffers (see `Set3DViewMaskBuffers`), shaded with `SaturationMaskBlt`. The percentages are written on the slices.
//! The ellipse fill, flood fill, circle and tiled blit come from the Graphic module ([`super::rzdraw`]).

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

use framework::math::Rect;

use super::rzdraw::{self, lock};
use super::{COLOR_UNSET, GraphInterface, TEXT_DEFAULT, WinGraph, base, cvtt, maxss, minss, sprintf_fixed};
use crate::draw::{BufferInterface, FontInterface};
use crate::thread_state::THREAD_STATE;
use crate::types::Point;
use crate::win::WinInterface;
use framework::cast::*;

/// `ViewType`: 0 flat, 1 3D (set by `Set3DViewMaskBuffers` with both masks).
pub const VIEW_2D: i32 = 0;
pub const VIEW_3D: i32 = 1;
/// Percentage text font (`LoadDefaultFonts`: "arial" 12, else "helvetica" 12).
pub const PERCENT_FONT_SIZE: u32 = 12;
/// Colour of the flat disk's `FillEllipse`.
pub const DISK_FILL_COLOR: u32 = 0xEEEE_EEEE;
/// The text sits at 0.6 of the radius on slices wider than 0.1 of the disk, else at 0.8.
pub const PERCENT_TEXT_RADIUS: [f32; 2] = [0.8, 0.6];
/// The ctor's disk rect (`disk_rect`): `INT_MAX`, `INT_MAX`, `INT_MIN`, `INT_MIN`.
pub const DEFAULT_DISK_RECT: Rect = Rect { left: i32::MAX, top: i32::MAX, right: i32::MIN, bottom: i32::MIN };

/// `PieGraphSeriesInfo` (48 bytes; vector(n) constructor and `InsertSeries`:
/// colour 0, text colour 0x80000000, empty name).
#[derive(Clone, Debug, PartialEq)]
pub struct PieGraphSeriesInfo {
    /// Slice colour.
    pub color: u32,
    /// Percentage text colour ([`COLOR_UNSET`]).
    pub text_color: u32,
    /// A string.
    pub name: String,
}

impl Default for PieGraphSeriesInfo {
    fn default() -> Self {
        PieGraphSeriesInfo { color: 0, text_color: COLOR_UNSET, name: String::new() }
    }
}

fn default_series_info(i: usize) -> PieGraphSeriesInfo {
    THREAD_STATE.with(|tls| tls.pie_default_series_info[i & 7].clone())
}

/// What the interface lookup (`IID_IGZPIEGRAPH`) hands out.
pub struct PieGraphIface {
    this: Weak<dyn PieGraphInterface>,
}

impl PieGraphIface {
    pub fn get(&self) -> Option<Rc<dyn PieGraphInterface>> {
        self.this.upgrade()
    }
}

/// The PieGraphInterface interface of a window.
pub fn query_pie_graph(w: &dyn WinInterface) -> Option<Rc<dyn PieGraphInterface>> {
    let this = w.win().this()?;
    crate::win::typed_face(&this, this.clone().as_pie_graph())
}

/// The WinPieGraph data of a window.
pub fn as_pie_graph(w: &dyn WinInterface) -> Option<&WinPieGraph> {
    crate::win_class_as!(w, PieGraph)
}

/// Registers a pie graph (or a derived type) and binds its interfaces.
pub fn finish_new_pie_graph<T: PieGraphInterface>(obj: T) -> Rc<T> {
    let rc = super::finish_new_graph(obj);
    let dynrc: Rc<dyn PieGraphInterface> = rc.clone();
    let _ = rc.pie_graph().iface.set(PieGraphIface { this: Rc::downgrade(&dynrc) });
    rc
}

/// The pie graph.
pub struct WinPieGraph {
    pub graph: WinGraph,
    iface: OnceCell<PieGraphIface>,
    /// Kind of view (0).
    pub view_type: Cell<i32>,
    /// Draw the percentages (true).
    pub draw_percentages: Cell<bool>,
    /// A list of floats: one value per series.
    pub data: RefCell<Vec<f32>>,
    /// Percentage decimal places (0, at most 9).
    pub percent_decimal_places: Cell<u32>,
    /// A list of `PieGraphSeriesInfo`.
    pub series_info: RefCell<Vec<PieGraphSeriesInfo>>,
    /// Smallest share whose percentage is written (flat view).
    pub min_percentage_to_display: Cell<f32>,
    /// Percentage text font.
    pub percent_font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// Percentage text font colour ([`COLOR_UNSET`]).
    pub percent_font_color: Cell<u32>,
    /// 3D view: the disk top mask.
    pub mask_top: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// 3D view: the disk side buffer (blitted once per depth pixel).
    pub mask_side: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// A rectangle.
    pub disk_rect: Cell<Rect>,
    /// Bounds of the side mask's non-key pixels.
    pub mask_rect: Cell<Rect>,
    /// 3D depth (top mask height - mask bottom).
    pub depth: Cell<i32>,
}

impl WinPieGraph {
    /// Constructor: starts from the base graph defaults, with no axes, no tick text, and every tick and grid usage off.
    pub fn new_data() -> WinPieGraph {
        let graph = WinGraph::new_data();
        graph.draw_axes.set(false);
        graph.tick_text_drawing[0].set(false);
        graph.tick_text_drawing[1].set(false);
        for i in 0..2 {
            graph.major_tick_usage[i].set(false);
            graph.minor_tick_usage[i].set(false);
            graph.major_tick_grid[i].set(false);
            graph.minor_tick_grid[i].set(false);
        }
        WinPieGraph {
            graph,
            iface: OnceCell::new(),
            view_type: Cell::new(VIEW_2D),
            draw_percentages: Cell::new(true),
            data: RefCell::new(Vec::new()),
            percent_decimal_places: Cell::new(0),
            series_info: RefCell::new(Vec::new()),
            min_percentage_to_display: Cell::new(0.0),
            percent_font: RefCell::new(None),
            percent_font_color: Cell::new(COLOR_UNSET),
            mask_top: RefCell::new(None),
            mask_side: RefCell::new(None),
            disk_rect: Cell::new(DEFAULT_DISK_RECT),
            mask_rect: Cell::new(Rect::new(0, 0, 0, 0)),
            depth: Cell::new(0),
        }
    }

    /// `new WinPieGraph()`.
    pub fn new() -> Rc<WinPieGraph> {
        finish_new_pie_graph(WinPieGraph::new_data())
    }

    /// Releases this graph's own resources: both masks and the percentage font.
    fn release_own(&self) {
        let m = self.mask_top.borrow_mut().take();
        drop(m);
        let m = self.mask_side.borrow_mut().take();
        drop(m);
        let f = self.percent_font.borrow_mut().take();
        drop(f);
    }

    fn resolve_index(&self, index: u32) -> u32 {
        if index == u32::MAX { if self.data.borrow().len() == 1 { 0 } else { u32::MAX } } else { index }
    }
}

impl Drop for WinPieGraph {
    /// Drop: runs the non-virtual own shutdown, then drops the vectors and the base graph.
    fn drop(&mut self) {
        self.release_own();
        base::shutdown(&*self);
    }
}

impl WinInterface for WinPieGraph {
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::PieGraph(self))
    }
    crate::impl_win_plumbing!(graph.win);
    crate::impl_graph_win_slots!();

    // The interface lookup: GraphInterface, then PieGraphInterface, then Window's; both graph faces are the interface
    // objects bound by finish_new_pie_graph (the most derived object).
    crate::win_interface_ids! { WinPieGraph { dyn super::GraphInterface, dyn PieGraphInterface } }
    fn as_graph(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn super::GraphInterface>> {
        let o = &self;
        o.graph.iface().and_then(super::GraphIface::get)
    }
    fn as_pie_graph(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn PieGraphInterface>> {
        let o = &self;
        o.iface.get().and_then(PieGraphIface::get)
    }
    /// Init: delegates to the base graph's init.
    fn init(&self) -> bool {
        base::init(self)
    }
    /// Shutdown: releases the masks and the percentage font, then the base graph's shutdown.
    fn shutdown(&self) -> bool {
        self.release_own();
        base::shutdown(self)
    }
}

impl GraphInterface for WinPieGraph {
    crate::impl_graph_plumbing!(graph);

    /// Complete redraw: delegates to the base graph's complete redraw.
    fn complete_redraw(&self, buf: Option<&Rc<dyn BufferInterface>>) {
        base::complete_redraw(self, buf);
    }
    /// Also moves the disk to the mask bounds relative to the area's top-left.
    fn set_graph_area(&self, r: &Rect) {
        self.graph.graph_area.set(*r);
        let a = self.graph.graph_area.get();
        let m = self.mask_rect.get();
        self.disk_rect.set(Rect::new(
            m.left.wrapping_add(a.left),
            m.top.wrapping_add(a.top),
            m.right.wrapping_add(a.left),
            m.bottom.wrapping_add(a.top),
        ));
    }
    /// Loads the percentage font through `SetPercentageTextFont`, then the base graph's default fonts.
    fn load_default_fonts(&self) {
        if self.percent_font.borrow().is_none()
            && let Some(f) = super::acquire_default_font(super::FONT_ARIAL, super::FONT_HELVETICA, PERCENT_FONT_SIZE)
        {
            self.set_percentage_text_font(Some(f), COLOR_UNSET);
        }
        base::load_default_fonts(self);
    }
    fn draw_graph_data(&self, buf: &Rc<dyn BufferInterface>) {
        draw_graph_data(self, buf);
    }
}

impl PieGraphInterface for WinPieGraph {
    fn pie_graph(&self) -> &WinPieGraph {
        self
    }
    fn as_pie_graph_dyn(&self) -> &dyn PieGraphInterface {
        self
    }
}

/// The pie graph interface. Its Init, Shutdown, `CompleteRedraw`, `DrawGraphData`,
/// `SetGraphArea` and `AsWin` are the window / [`GraphInterface`] virtuals.
pub trait PieGraphInterface: GraphInterface {
    fn pie_graph(&self) -> &WinPieGraph;
    fn as_pie_graph_dyn(&self) -> &dyn PieGraphInterface;

    fn set_view_type(&self, v: i32) {
        self.pie_graph().view_type.set(v);
    }
    /// Stores both (view 1 when both are set); with a side buffer, scans it (Lock 0x8080) for the
    /// bounds of the pixels that differ from pixel (0, 0): the disk is those bounds moved to the
    /// graph area and the depth is the top mask's height below them. Without such pixels the disk
    /// is (0, 0, w, h) and the depth 0.
    fn set_3d_view_mask_buffers(&self, top: Option<Rc<dyn BufferInterface>>, side: Option<Rc<dyn BufferInterface>>) {
        let pg = self.pie_graph();
        *pg.mask_top.borrow_mut() = top;
        *pg.mask_side.borrow_mut() = side.clone();
        if pg.mask_top.borrow().is_some() && side.is_some() {
            pg.view_type.set(VIEW_3D);
        }
        let Some(side) = side else { return };
        if !side.lock(lock::MASK_SCAN) {
            return;
        }
        let w = side.width().cast_signed();
        let h = side.height().cast_signed();
        let key = side.get_pixel(0, 0);
        let mut m = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        pg.mask_rect.set(m);
        let mut depth = 0;
        let mut found = false;
        if h > 0 {
            for y in 0..h {
                for x in 0..w.max(0) {
                    if side.get_pixel(x.cast_unsigned(), y.cast_unsigned()) != key {
                        if m.left > x {
                            m.left = x;
                        }
                        if m.top > y {
                            m.top = y;
                        }
                        if m.right < x {
                            m.right = x;
                        }
                        if m.bottom < y {
                            m.bottom = y;
                        }
                    }
                }
            }
            pg.mask_rect.set(m);
            found = m.left != i32::MAX;
        }
        if found {
            let (r0, b0) = (m.right, m.bottom);
            m.right = r0.wrapping_add(1);
            m.bottom = b0.wrapping_add(1);
            pg.mask_rect.set(m);
            let a = pg.graph.graph_area.get();
            pg.disk_rect.set(Rect::new(
                m.left.wrapping_add(a.left),
                m.top.wrapping_add(a.top),
                a.left.wrapping_add(r0).wrapping_add(1),
                a.top.wrapping_add(b0).wrapping_add(1),
            ));
            // The original reads the top mask without checking it.
            let top_h = pg.mask_top.borrow().as_ref().map_or(0, |t| t.height().cast_signed());
            depth = top_h.wrapping_sub(m.bottom);
        } else {
            pg.disk_rect.set(Rect::new(0, 0, w, h));
        }
        pg.depth.set(depth);
        side.unlock(lock::MASK_SCAN);
    }
    /// Returns the line from the disk's centre to its edge at angle `share * 2π + π/2`, where `share` is a fraction of the whole.
    /// In view 0 the edge lies on the disk ellipse. In view 1 the vertical part is scaled by height / width. Other views set only the centre.
    /// Sine and cosine are computed together.
    fn get_line_from_center_of_disk_to_edge(&self, share: f32, center: &mut Point, edge: &mut Point) {
        let pg = self.pie_graph();
        let d = pg.disk_rect.get();
        center.x = d.right.wrapping_add(d.left) / 2;
        center.y = d.bottom.wrapping_add(d.top) / 2;
        let angle = share * 6.283_185_5 + 1.570_796_4;
        match pg.view_type.get() {
            0 => {
                let (s, c) = framework::x86_libm::sincosf(angle);
                let x = (d.right.wrapping_sub(d.left).to_f32_lossy()) * c * 0.5;
                let y = (d.bottom.wrapping_sub(d.top).to_f32_lossy()) * s * 0.5;
                edge.x = center.x.wrapping_add(cvtt(x));
                edge.y = center.y.wrapping_sub(cvtt(y));
            }
            1 => {
                let (s, c) = framework::x86_libm::sincosf(angle);
                let w = d.right.wrapping_sub(d.left).to_f32_lossy();
                let x = c * w * 0.5;
                let y = s * w * 0.5;
                edge.x = center.x.wrapping_add(cvtt(x));
                let d = pg.disk_rect.get();
                let ratio =
                    (d.bottom.wrapping_sub(d.top).to_f32_lossy()) / (d.right.wrapping_sub(d.left).to_f32_lossy());
                edge.y = center.y.wrapping_sub(cvtt(ratio * y));
            }
            _ => {}
        }
    }
    /// Computes the shares before and up to the series, then the (float, float) overload. The
    /// original reads past the array for a series beyond it; missing shares count as 0 here.
    fn get_position_for_percentage_text(&self, series: u32, pt: &mut Point) {
        let mut norm = Vec::new();
        let data = self.pie_graph().data.borrow().clone();
        self.make_normalized_data_array(&data, &mut norm);
        let mut start;
        let mut end = 0.0f32;
        let mut k: u64 = 0;
        loop {
            start = end;
            end = norm.get(k.wrap::<usize>()).copied().unwrap_or(0.0) + start;
            if k >= u64::from(series) || k.wrap::<usize>() >= norm.len() {
                break;
            }
            k += 1;
        }
        self.get_position_for_percentage_text_range(start, end, pt);
    }
    /// On the radius through the middle of the slice, at 0.6 of it for slices wider than 0.1, else
    /// at 0.8.
    fn get_position_for_percentage_text_range(&self, start: f32, end: f32, pt: &mut Point) {
        let mid = (start + end) * 0.5;
        let mut c = Point::new(0, 0);
        let mut e = Point::new(0, 0);
        self.get_line_from_center_of_disk_to_edge(mid, &mut c, &mut e);
        let f = PERCENT_TEXT_RADIUS[usize::from(end - start > 0.1)];
        pt.x = cvtt((e.x.wrapping_sub(c.x).to_f32_lossy()) * f).wrapping_add(c.x);
        pt.y = cvtt((e.y.wrapping_sub(c.y).to_f32_lossy()) * f).wrapping_add(c.y);
    }
    /// Appends each input value's absolute value, divided by the sum of all absolute values (floored at 0.0001), to the output.
    fn make_normalized_data_array(&self, input: &[f32], out: &mut Vec<f32>) {
        if input.is_empty() {
            return;
        }
        let mut sum = 0.0f32;
        for v in input {
            sum += v.abs();
        }
        let inv = 1.0 / maxss(0.0001, sum);
        for v in input {
            out.push(v.abs() * inv);
        }
    }
    /// Sets the decimal places of the percentage text: at most 9.
    fn set_percentage_text_decimal_places(&self, n: u32) {
        self.pie_graph().percent_decimal_places.set(if n < 9 { n } else { 9 });
    }
    fn set_percentage_text_font(&self, font: Option<Rc<dyn FontInterface>>, color: u32) {
        let pg = self.pie_graph();
        base::store_font(&pg.percent_font, font);
        if color != COLOR_UNSET {
            pg.percent_font_color.set(color);
        }
    }
    /// Sets the minimum percentage to display: at least 0; values above 1 are percents (divided by
    /// 100); at most 1.
    fn set_min_percentage_to_display(&self, p: f32) {
        let v = maxss(0.0, p);
        let v = if 1.0 < v { v / 100.0 } else { v };
        self.pie_graph().min_percentage_to_display.set(minss(1.0, v));
    }
    /// Sets the series count: both vectors resized (new values 0); every series without a name gets
    /// `defaultSeriesInfoArray[i & 7]`.
    fn set_series_count(&self, n: u32) {
        let pg = self.pie_graph();
        pg.data.borrow_mut().resize(n as usize, 0.0);
        let mut info = pg.series_info.borrow_mut();
        info.resize(n as usize, PieGraphSeriesInfo::default());
        for i in 0..n as usize {
            if info[i].name.is_empty() {
                info[i] = default_series_info(i);
            }
        }
    }
    /// Inserts a series: a value of 1 and a default info at `index` (when it exists), or at the end
    /// for -1.
    fn insert_series(&self, index: u32) {
        let pg = self.pie_graph();
        if index == u32::MAX {
            pg.data.borrow_mut().push(1.0);
            pg.series_info.borrow_mut().push(PieGraphSeriesInfo::default());
        } else {
            if pg.data.borrow().len() <= index as usize {
                return;
            }
            pg.data.borrow_mut().insert(index as usize, 1.0);
            let mut info = pg.series_info.borrow_mut();
            let at = (index as usize).min(info.len());
            info.insert(at, PieGraphSeriesInfo::default());
        }
    }
    fn remove_series(&self, index: u32) {
        let pg = self.pie_graph();
        if index == u32::MAX {
            pg.data.borrow_mut().pop();
            pg.series_info.borrow_mut().pop();
        } else {
            if pg.data.borrow().len() <= index as usize {
                return;
            }
            pg.data.borrow_mut().remove(index as usize);
            let mut info = pg.series_info.borrow_mut();
            if (index as usize) < info.len() {
                info.remove(index as usize);
            }
        }
    }
    /// Removes every series: calls `remove_series` with -1 once per value.
    fn remove_all_series(&self) {
        let n = self.pie_graph().data.borrow().len().trunc::<u32>();
        for _ in 0..n {
            self.remove_series(u32::MAX);
        }
    }
    /// Sets the series colour and text colour; -1: all.
    fn set_series_color(&self, color: u32, series: u32, text_color: u32) {
        for_series(&self.pie_graph().series_info, series, |i| {
            i.color = color;
            i.text_color = text_color;
        });
    }
    fn set_series_name(&self, name: &str, series: u32) {
        for_series(&self.pie_graph().series_info, series, |i| i.name = name.to_string());
    }
    fn set_series_info(&self, info: &PieGraphSeriesInfo, series: u32) {
        let mut v = self.pie_graph().series_info.borrow_mut();
        if let Some(slot) = v.get_mut(series as usize) {
            *slot = info.clone();
        }
    }
    fn insert_series_info(&self, info: &PieGraphSeriesInfo, series: u32) {
        let mut v = self.pie_graph().series_info.borrow_mut();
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
        let mut v = self.pie_graph().series_info.borrow_mut();
        if series == u32::MAX {
            v.pop();
        } else {
            if v.len() <= series as usize {
                return;
            }
            v.remove(series as usize);
        }
    }
    /// Inserts a value at `index`. An index of -1 appends by growing the data by one; when there are fewer infos than values, `SetSeriesCount` is called first. The new value is then set.
    /// An existing index is overwritten through the overridable `SetData`.
    fn insert_data(&self, v: f32, index: u32) {
        let pg = self.pie_graph();
        let n = pg.data.borrow().len() as u64;
        if index != u32::MAX && n <= u64::from(index) {
            return;
        }
        let mut index = index;
        if index == u32::MAX {
            let n1 = (n.trunc::<u32>()).wrapping_add(1);
            if (pg.series_info.borrow().len() as u64) < u64::from(n1) {
                self.set_series_count(n1);
            }
            if (pg.data.borrow().len() as u64) < u64::from(n1) {
                pg.data.borrow_mut().resize(n1 as usize, 0.0);
            }
            index = n.trunc::<u32>();
        }
        self.set_data(v, index);
    }
    /// Removes a value: -1 is the only value when there is exactly one.
    fn remove_data(&self, index: u32) {
        let pg = self.pie_graph();
        let index = pg.resolve_index(index);
        let mut d = pg.data.borrow_mut();
        if d.len() <= index as usize {
            return;
        }
        d.remove(index as usize);
    }
    fn set_data(&self, v: f32, index: u32) {
        let pg = self.pie_graph();
        let index = pg.resolve_index(index);
        let mut d = pg.data.borrow_mut();
        if let Some(slot) = d.get_mut(index as usize) {
            *slot = v;
        }
    }
    /// The graph interface.
    fn as_igz_graph(&self) -> Option<Rc<dyn GraphInterface>> {
        self.graph().iface().and_then(crate::controls::graph::GraphIface::get)
    }
}
framework::interface_id!(dyn PieGraphInterface = crate::controls::graph::IID_IGZPIEGRAPH);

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

fn slice_color(pg: &WinPieGraph, i: usize) -> (u32, u32) {
    // The original indexes the info vector without checking it.
    pg.series_info.borrow().get(i).map_or((0, COLOR_UNSET), |s| (s.color, s.text_color))
}

/// The percentage of a slice with `DrawTextLine`, centred on `pt`
/// (`GetStringVisibleWidth` gives the width and the length drawn).
fn draw_percentage(
    pg: &WinPieGraph,
    font: &dyn FontInterface,
    buf: &Rc<dyn BufferInterface>,
    share: f32,
    pt: Point,
    color: u32,
) {
    let digit = (pg.percent_decimal_places.get().wrapping_add(0x30)).trunc::<u8>();
    let s = sprintf_fixed(digit, f64::from(share * 100.0), true);
    let h = font.char_height(&[]);
    let mut vis = 0u32;
    let w = font.get_string_visible_width(&s, &mut vis);
    let x = pt.x.wrapping_sub(w / 2);
    let y = pt.y.wrapping_sub(h / 2);
    let len = (vis as usize).min(s.len());
    font.draw_text_line(buf, x, y, &s[..len], super::text_color(color), TEXT_DEFAULT, None, None);
}

/// Draws the pie data.
/// View 1 (3D): blits the side buffer depth + 1 times, one pixel lower each time. For each slice, draws the two radii in the slice colour, reusing the first edge for the last slice. Where a radius points down, draws a line at the edge's depth on the side buffer. Then flood-fills at the text position, unless it is the edge point.
/// Then `SaturationMaskBlt` applies the top mask at the graph area's top-left, and the percentage of every slice is written in its text colour.
/// View 0 (flat): the disk is the graph area shrunk by one pixel and made round, filled with `FillEllipse` in colour 0xEEEEEEEE. Slices are drawn as above, without depth. The outline is drawn with `DrawDrawCircle` in colour 0, the radii are drawn again in colour 0, and percentages are written for slices of at least the minimum share.
/// Missing masks in view 1 skip their part.
pub fn draw_graph_data(this: &dyn PieGraphInterface, buf: &Rc<dyn BufferInterface>) {
    let pg = this.pie_graph();
    let mut norm = Vec::new();
    let data = pg.data.borrow().clone();
    this.make_normalized_data_array(&data, &mut norm);
    let view = pg.view_type.get();
    if view != 0 && view != 1 {
        return;
    }
    // -0x58 / -0x38 / -0x40 of the original frame: the first edge, the last
    // centre and edge of GetLineFromCenterOfDiskToEdge.
    let mut first_edge = Point::new(0, 0);
    let mut c = Point::new(0, 0);
    let mut e = Point::new(0, 0);
    let n = norm.len().trunc::<u32>();
    if view == 1 {
        if buf.lock(lock::BLT) {
            let mut r = pg.disk_rect.get();
            if pg.depth.get() != -1 {
                let side = pg.mask_side.borrow().clone();
                let mut i: u32 = 0;
                loop {
                    if let Some(side) = side.as_ref() {
                        let area = side.get_buffer_area();
                        this.blt(side, buf, &area, &r);
                    }
                    r.top = r.top.wrapping_add(1);
                    r.bottom = r.bottom.wrapping_add(1);
                    i = i.wrapping_add(1);
                    if i >= (pg.depth.get().cast_unsigned()).wrapping_add(1) {
                        break;
                    }
                }
            }
            buf.unlock(lock::BLT);
        }
        if n != 0 {
            let last = n - 1;
            let mut acc = 0.0f32;
            for i in 0..n {
                let (color, _) = slice_color(pg, i as usize);
                if buf.lock(lock::LINE) {
                    this.get_line_from_center_of_disk_to_edge(acc, &mut c, &mut e);
                    if i == 0 {
                        first_edge = e;
                    }
                    this.draw_line(buf, c.x, c.y, e.x, e.y, color, 1);
                    if e.y > c.y {
                        buf.draw_line(e.x, e.y, e.x, pg.depth.get().wrapping_add(e.y), color, 1);
                    }
                    this.get_line_from_center_of_disk_to_edge(norm[i as usize] + acc, &mut c, &mut e);
                    if i == last {
                        e = first_edge;
                    }
                    this.draw_line(buf, c.x, c.y, e.x, e.y, color, 1);
                    if e.y > c.y {
                        this.draw_line(buf, e.x, e.y, e.x, pg.depth.get().wrapping_add(e.y), color, 1);
                    }
                    buf.unlock(lock::LINE);
                }
                let mut pt = Point::new(0, 0);
                this.get_position_for_percentage_text_range(acc, norm[i as usize] + acc, &mut pt);
                if (pt.x != e.x || pt.y != e.y) && buf.lock(lock::FLOOD) {
                    rzdraw::draw_flood_fill(buf, pt.x, pt.y, color);
                    buf.unlock(lock::FLOOD);
                }
                acc += norm[i as usize];
            }
        }
        let top = pg.mask_top.borrow().clone();
        if let Some(top) = top {
            let area = top.get_buffer_area();
            let a = pg.graph.graph_area.get();
            rzdraw::saturation_mask_blt(buf.as_ref(), top.as_ref(), &area, Point::new(a.left, a.top), None);
        }
        if n == 0 {
            return;
        }
        let mut acc = 0.0f32;
        for i in 0..n {
            let mut pt = Point::new(0, 0);
            this.get_position_for_percentage_text_range(acc, norm[i as usize] + acc, &mut pt);
            let font = pg.percent_font.borrow().clone();
            if let (true, Some(font)) = (pg.draw_percentages.get(), font) {
                let (_, text_color) = slice_color(pg, i as usize);
                draw_percentage(pg, &*font, buf, norm[i as usize], pt, text_color);
            }
            acc += norm[i as usize];
        }
        return;
    }
    // View 0.
    let a = pg.graph.graph_area.get();
    let mut d =
        Rect::new(a.left.wrapping_add(1), a.top.wrapping_add(1), a.right.wrapping_sub(1), a.bottom.wrapping_sub(1));
    let w = d.right.wrapping_sub(d.left);
    let h = d.bottom.wrapping_sub(d.top);
    if w > h {
        d.right = h.wrapping_add(d.left);
    } else if h > w {
        d.bottom = w.wrapping_add(d.top);
    }
    pg.disk_rect.set(d);
    if buf.lock(lock::ELLIPSE) {
        let d = pg.disk_rect.get();
        rzdraw::fill_ellipse(buf, d.left, d.top, d.right, d.bottom, DISK_FILL_COLOR);
        buf.unlock(lock::ELLIPSE);
    }
    if n != 0 {
        let last = n - 1;
        let mut acc = 0.0f32;
        for i in 0..n {
            let (color, _) = slice_color(pg, i as usize);
            if buf.lock(lock::LINE) {
                this.get_line_from_center_of_disk_to_edge(acc, &mut c, &mut e);
                if i == 0 {
                    first_edge = e;
                }
                this.draw_line(buf, c.x, c.y, e.x, e.y, color, 1);
                this.get_line_from_center_of_disk_to_edge(norm[i as usize] + acc, &mut c, &mut e);
                if i == last {
                    e = first_edge;
                }
                this.draw_line(buf, c.x, c.y, e.x, e.y, color, 1);
                buf.unlock(lock::LINE);
            }
            let mut pt = Point::new(0, 0);
            this.get_position_for_percentage_text_range(acc, norm[i as usize] + acc, &mut pt);
            if (pt.x != e.x || pt.y != e.y) && buf.lock(lock::FLOOD) {
                rzdraw::draw_flood_fill(buf, pt.x, pt.y, color);
                buf.unlock(lock::FLOOD);
            }
            acc += norm[i as usize];
        }
    }
    if buf.lock(lock::CIRCLE) {
        let d = pg.disk_rect.get();
        rzdraw::draw_draw_circle(buf, d.left, d.top, d.right, d.bottom, 0, 1);
        buf.unlock(lock::CIRCLE);
    }
    if n == 0 {
        return;
    }
    let last = n - 1;
    let mut saved = first_edge;
    let mut acc = 0.0f32;
    for i in 0..n {
        if buf.lock(lock::LINE) {
            this.get_line_from_center_of_disk_to_edge(acc, &mut c, &mut e);
            if i == 0 {
                saved = e;
            }
            this.draw_line(buf, c.x, c.y, e.x, e.y, 0, 1);
            this.get_line_from_center_of_disk_to_edge(norm[i as usize] + acc, &mut c, &mut e);
            if i == last {
                e = saved;
            }
            this.draw_line(buf, c.x, c.y, e.x, e.y, 0, 1);
            buf.unlock(lock::LINE);
        }
        let font = pg.percent_font.borrow().clone();
        if let (true, Some(font)) = (pg.draw_percentages.get(), font)
            && norm[i as usize] >= pg.min_percentage_to_display.get()
        {
            let mut pt = Point::new(0, 0);
            this.get_position_for_percentage_text_range(acc, norm[i as usize] + acc, &mut pt);
            let (_, text_color) = slice_color(pg, i as usize);
            draw_percentage(pg, &*font, buf, norm[i as usize], pt, text_color);
        }
        acc += norm[i as usize];
    }
}
