//! The base graph type and the chart windows derived from it: the graph base (background, graph area, axes, ticks, tick text, axis labels, title, value/pixel mapping, dynamic objects) and the line, bar, scatter and pie graphs in the submodules.
//! The graphs are not COM-registered: game code creates them with `new` ([`WinGraph::new`], [`line::WinLineGraph::new`], …). Every graph draws into its own private buffer (Init sets winflag `0x1_0000`) at window coordinates, through buffer calls (Lock / Fill / `DrawLine` / Blt / Unlock) and font `DrawTextParagraph` / `DrawTextLine`; `Paint` is `CompleteRedraw(nullptr)`.
//! Object model. [`WinGraph`] is the base data (it embeds [`Window`]); the derived structs embed a `WinGraph`. [`GraphInterface`] holds every virtual beyond the window interface: first the graph interface in its vtable order (each doc gives the interface slot and, in brackets, the slot of the class vtable), then the graph's own virtuals that are not part of that interface. Defaults run the code in [`base`]; derived graphs override what their vtables override. The interface lookup hands out interface objects ([`GraphIface`] and the derived ones) that resolve to the most derived object, so calls through an interface reach the overrides ([`query_graph`]).
//! Axis arguments are 0 (x) and 1 (y). The per-axis setters index their arrays without checking; an axis >= 2 (or negative) would overwrite neighbouring fields there, so it is ignored here. `DrawTicks` and `DrawTickText` take a mask instead (1 = x, 2 = y; `CompleteRedraw` passes 7).

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

use framework::math::Rect;

use crate::draw::{BufferInterface, FontInterface, FontSysInterface};
use crate::flags;
use crate::services;
use crate::types::Point;
use crate::win::{self, WinClass, WinInterface, WinRef, Window};

pub mod bar;
pub mod line;
pub mod pie;
pub mod rzdraw;
pub mod scatter;

use rzdraw::lock;

/// Answers the graph interface, which every graph provides.
pub const IID_IGZGRAPH: u32 = 0x02CF_2351;
/// Answers the line graph interface.
pub const IID_IGZLINEGRAPH: u32 = 0x12CF_2351;
/// Answers the bar graph interface.
pub const IID_IGZBARGRAPH: u32 = 0x22CF_2351;
/// Answers the scatter graph interface.
pub const IID_IGZSCATTERGRAPH: u32 = 0x32CF_2351;
/// Answers the pie graph interface.
pub const IID_IGZPIEGRAPH: u32 = 0x42CF_2351;

/// Axis index 0.
pub const AXIS_X: u32 = 0;
/// Axis index 1.
pub const AXIS_Y: u32 = 1;
/// `DrawTicks` / `DrawTickText` mask bits; `CompleteRedraw` passes 7.
pub const AXES_X: u32 = 1;
pub const AXES_Y: u32 = 2;
pub const AXES_ALL: u32 = 7;

/// "Automatic" marker of the rects (graph area, title, axis labels: their
/// left edge) and of the axis zero positions (WinGraph ctor).
pub const AUTO_POS: i32 = i32::MAX;
/// "Automatic" marker of axis min/max and tick spacings: the bit pattern
/// 0x00800000 (`FLT_MIN`) the ctor stores and `CommitDefaultValues` compares with.
pub const AUTO_VALUE: f32 = f32::from_bits(0x0080_0000);
/// "Automatic" marker of the tick decimal places (ctor: 0x80).
pub const AUTO_DECIMALS: u8 = 0x80;
/// Font colour argument / field meaning "leave the colour as it is"
/// (`SetTitleFont` & co. skip the store; the ctor default of every font colour).
pub const COLOR_UNSET: u32 = 0x8000_0000;
/// What the draw calls pass as colour when the stored colour is
/// [`COLOR_UNSET`], and the flags argument of every text call.
pub const TEXT_DEFAULT: u32 = 0x0800_0000;
/// WinGraph ctor: graph area fill colour.
pub const DEFAULT_GRAPH_AREA_FILL_COLOR: u32 = 0x1234_5678;
/// WinGraph ctor: background fill colour.
pub const DEFAULT_BACKGROUND_FILL_COLOR: u32 = 0xFFFF_FFFF;
/// Default title height used by the constructor, applied when the title area is sized
/// automatically.
pub const DEFAULT_TITLE_HEIGHT: i32 = 32;
/// WinGraph ctor: major / minor tick lengths.
pub const DEFAULT_MAJOR_TICK_LENGTH: i32 = 4;
pub const DEFAULT_MINOR_TICK_LENGTH: i32 = 2;
/// Text alignment values the ctor stores (`DrawTextParagraph` alignment):
/// title 1, x label 1, y label 0, x tick text 1, y tick text 2.
pub const ALIGN_LEFT: i32 = 0;
pub const ALIGN_CENTER: i32 = 1;
pub const ALIGN_RIGHT: i32 = 2;
/// The usage check for major tick and grid settings and the tick text tests `!= 0`; the minor ones test `== 1`.
pub const USAGE_OFF: u32 = 0;
pub const USAGE_ON: u32 = 1;
/// `GraphRotation` (`SetAxisLabelRotation`, y label): 0 draws directly; 1 → 90,
/// 2 → 180, anything else → 270 degrees (`DrawTitles`).
pub const ROTATION_NONE: i32 = 0;
pub const ROTATION_90: i32 = 1;
pub const ROTATION_180: i32 = 2;
pub const ROTATION_270: i32 = 3;
/// Default fonts (`LoadDefaultFonts`: FontAcquire(name, 0, size, 0, true),
/// "arial" first, "helvetica" if that fails).
pub const FONT_ARIAL: &str = "arial";
pub const FONT_HELVETICA: &str = "helvetica";
pub const TITLE_FONT_SIZE: u32 = 24;
pub const LABEL_FONT_SIZE: u32 = 16;
pub const TICK_FONT_SIZE: u32 = 14;
/// `MiscGraphTextInfo::Init` font size.
pub const MISC_TEXT_FONT_SIZE: u32 = 12;
/// Tick text width used when an axis has no tick font, label height without a
/// label font (`GetAutomaticGraphAreaRect` / `GetAutomaticAxisLabelRect`).
pub const NO_FONT_EXTENT: i32 = 16;
/// `GetHighestAxisValue` / `GetLowestAxisValue`.
pub const BASE_HIGHEST_AXIS_VALUE: f32 = 90.0;
pub const BASE_LOWEST_AXIS_VALUE: f32 = 0.0;

pub(crate) use framework::x86::cvttss2si as cvtt;

use framework::cast::*;
pub(crate) use framework::x86::cvttss2si64 as cvtt64;

/// `maxss %src, %dst`: `dst > src ? dst : src` (NaN picks `src`).
#[inline]
pub(crate) fn maxss(dst: f32, src: f32) -> f32 {
    if dst > src { dst } else { src }
}

/// `minss %src, %dst`: `dst < src ? dst : src` (NaN picks `src`).
#[inline]
pub(crate) fn minss(dst: f32, src: f32) -> f32 {
    if dst < src { dst } else { src }
}

/// `u32 as f32` through the 64-bit cvtsi2ss the compiler emits.
#[inline]
pub(crate) fn u2f(v: u32) -> f32 {
    v.to_f32_lossy()
}

#[inline]
fn ax(axis: u32) -> Option<usize> {
    if axis < 2 { Some(axis as usize) } else { None }
}

/// Data-pointer identity of two (possibly differently-typed) Rc objects.
#[inline]
pub(crate) fn same_rc<A: ?Sized, B: ?Sized>(a: &Rc<A>, b: &Rc<B>) -> bool {
    std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b))
}

fn same_font(a: Option<&Rc<dyn FontInterface>>, b: Option<&Rc<dyn FontInterface>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same_rc(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// Formats with the format string built here: `"%._f"` with `_` replaced by `digit` ('0' + decimal places), optionally followed by `"%%"` (the pie percentages). A digit outside '0'..'9' (an unresolved decimal-place value of 0x80 gives 0xB0) is an invalid conversion: the C library prints the character itself, and the literal 'f' follows.
pub(crate) fn sprintf_fixed(digit: u8, value: f64, percent: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if digit.is_ascii_digit() {
        let prec = (digit - b'0') as usize;
        let s = if value.is_nan() {
            "nan".to_string()
        } else if value.is_infinite() {
            if value < 0.0 { "-inf".to_string() } else { "inf".to_string() }
        } else {
            format!("{value:.prec$}")
        };
        out.extend_from_slice(s.as_bytes());
    } else {
        out.push(digit);
        out.push(b'f');
    }
    if percent {
        out.push(b'%');
    }
    out
}

/// Returns the font system service, looked up with `GetSystemService(543635808, 6764896)`; this is the font system interface.
pub fn fo() -> Option<Rc<dyn FontSysInterface>> {
    services::font_sys()
}

/// Acquires the font with `FontAcquire(name, 0, size, 0, true)` on the font system, then the fallback name; this is what every `LoadDefaultFonts` does. The second argument is the font id and the third the size; the core trait names its parameters differently, but the values are passed in order.
pub(crate) fn acquire_default_font(name: &str, fallback: &str, size: u32) -> Option<Rc<dyn FontInterface>> {
    let fs = fo()?;
    if let Some(f) = fs.font_acquire(name, 0, size, 0, true) {
        return Some(f);
    }
    fs.font_acquire(fallback, 0, size, 0, true)
}

/// The colour argument the draw calls get for a stored font colour.
#[inline]
pub(crate) fn text_color(stored: u32) -> u32 {
    if stored == COLOR_UNSET { TEXT_DEFAULT } else { stored }
}

/// What the interface lookup (`IID_IGZGRAPH`) hands out: the GraphInterface interface of
/// the most derived object.
pub struct GraphIface {
    this: Weak<dyn GraphInterface>,
}

impl GraphIface {
    pub fn get(&self) -> Option<Rc<dyn GraphInterface>> {
        self.this.upgrade()
    }
}

/// The GraphInterface interface of a window (the interface lookup (47129425)).
pub fn query_graph(w: &dyn WinInterface) -> Option<Rc<dyn GraphInterface>> {
    let this = w.win().this()?;
    crate::win::typed_face(&this, this.clone().as_graph())
}

/// The WinGraph data of any graph window (the base struct or one of the
/// derived graphs of this module).
pub fn as_graph(w: &dyn WinInterface) -> Option<&WinGraph> {
    match w.win_class()? {
        WinClass::Graph(g) => Some(g),
        WinClass::LineGraph(g) => Some(&g.graph),
        WinClass::BarGraph(g) => Some(&g.graph),
        WinClass::ScatterGraph(g) => Some(&g.graph),
        WinClass::PieGraph(g) => Some(&g.graph),
        _ => None,
    }
}

/// Second half of construction for any graph type: registers the window
/// ([`win::finish_new`]) and binds its GraphInterface interface object.
pub fn finish_new_graph<T: GraphInterface>(obj: T) -> Rc<T> {
    let rc = win::finish_new(obj);
    let dynrc: Rc<dyn GraphInterface> = rc.clone();
    let _ = rc.graph().iface.set(GraphIface { this: Rc::downgrade(&dynrc) });
    rc
}

/// Implements [`GraphInterface::graph`] and [`GraphInterface::as_graph_dyn`] for a type
/// whose WinGraph data is at the given field path.
#[macro_export]
macro_rules! impl_graph_plumbing {
    ($($field:ident).*) => {
        fn graph(&self) -> &$crate::controls::graph::WinGraph {
            &self$(.$field)*
        }
        fn as_graph_dyn(&self) -> &dyn $crate::controls::graph::GraphInterface {
            self
        }
    };
}

/// The WinInterface slots WinGraph overrides and no derived graph overrides again
/// (`SetArea`, `Paint`, OnMouseDownL/UpL/Move), for the `impl WinInterface` of
/// every graph type.
#[macro_export]
macro_rules! impl_graph_win_slots {
    () => {
        fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
            $crate::controls::graph::base::set_area(self, l, t, r, b)
        }
        fn on_paint(&self) -> bool {
            $crate::controls::graph::base::on_paint(self)
        }
        fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
            $crate::controls::graph::base::on_mouse_down_l(self, x, y, flags)
        }
        fn on_mouse_up_l(&self, x: i32, y: i32, flags: u32) -> bool {
            $crate::controls::graph::base::on_mouse_up_l(self, x, y, flags)
        }
        fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool {
            $crate::controls::graph::base::on_mouse_move(self, x, y, flags)
        }
    };
}

/// The `WinGraph` data.
pub struct WinGraph {
    pub win: Window,
    iface: OnceCell<GraphIface>,
    /// Set to 1 on construction; nothing reads it.
    pub field_158: Cell<i32>,
    /// The area the graph is drawn in. Its left edge is [`AUTO_POS`] until default values are
    /// committed.
    pub graph_area: Cell<Rect>,
    /// Set once the default fonts have been loaded. Shutdown clears it.
    pub fonts_loaded: Cell<bool>,
    /// The title text.
    pub title: RefCell<String>,
    /// The title rectangle. A left edge of [`AUTO_POS`] means it is computed automatically.
    pub title_rect: Cell<Rect>,
    /// The font used for the title.
    pub title_font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// Title font colour ([`COLOR_UNSET`]).
    pub title_color: Cell<u32>,
    /// Title height (32).
    pub title_height: Cell<i32>,
    /// Title text alignment (1).
    pub title_align: Cell<i32>,
    /// Background fill colour (0xFFFFFFFF).
    pub background_fill_color: Cell<u32>,
    /// Whether to fill the background (true).
    pub background_fill: Cell<bool>,
    /// Whether to outline the background (true).
    pub background_outline: Cell<bool>,
    /// Background outline colour (0).
    pub background_outline_color: Cell<u32>,
    /// Whether to fill the graph area (false).
    pub graph_area_fill: Cell<bool>,
    /// Graph area fill colour (0x12345678).
    pub graph_area_fill_color: Cell<u32>,
    /// Whether to outline the graph area (true).
    pub graph_area_outline: Cell<bool>,
    /// Graph area outline colour (0).
    pub graph_area_outline_color: Cell<u32>,
    /// The background pattern.
    pub background_pattern: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// The pattern used for the graph area.
    pub graph_background_pattern: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Whether axis lines are drawn; defaults to false and nothing sets it.
    pub draw_axes: Cell<bool>,
    /// Whether major ticks are used on each axis (true, true).
    pub major_tick_usage: [Cell<bool>; 2],
    /// Whether minor ticks are used on each axis (false, false).
    pub minor_tick_usage: [Cell<bool>; 2],
    /// Whether major ticks span the graph area as grid lines (true, true).
    pub major_tick_grid: [Cell<bool>; 2],
    /// Minor grid lines per axis (false, false).
    pub minor_tick_grid: [Cell<bool>; 2],
    /// Whether tick text is drawn on each axis (x false, y true).
    pub tick_text_drawing: [Cell<bool>; 2],
    /// Axis line colour (0).
    pub axis_line_color: Cell<u32>,
    /// Minimum value on each axis ([`AUTO_VALUE`]).
    pub axis_min: [Cell<f32>; 2],
    /// Maximum value on each axis ([`AUTO_VALUE`]).
    pub axis_max: [Cell<f32>; 2],
    /// Spacing between major ticks ([`AUTO_VALUE`]).
    pub major_tick_spacing: [Cell<f32>; 2],
    /// Spacing between minor ticks ([`AUTO_VALUE`]).
    pub minor_tick_spacing: [Cell<f32>; 2],
    /// Decimal places in tick text ([`AUTO_DECIMALS`]).
    pub tick_decimal_places: [Cell<u8>; 2],
    /// Length of major ticks (4).
    pub major_tick_length: [Cell<i32>; 2],
    /// Length of minor ticks (2).
    pub minor_tick_length: [Cell<i32>; 2],
    /// Tick colour (0).
    pub tick_color: Cell<u32>,
    /// Tick text alignment (x 1, y 2).
    pub tick_text_align: [Cell<i32>; 2],
    /// Pixel position of the value 0 on each axis ([`AUTO_POS`] until computed).
    pub axis_zero_position: [Cell<i32>; 2],
    /// Text of the axis labels.
    pub axis_label: [RefCell<String>; 2],
    /// Rectangles of the axis labels. A left edge of [`AUTO_POS`] means automatic.
    pub axis_label_rect: [Cell<Rect>; 2],
    /// Axis label alignment (x 1, y 0).
    pub axis_label_align: [Cell<i32>; 2],
    /// Fonts used for the axis labels.
    pub axis_label_font: [RefCell<Option<Rc<dyn FontInterface>>>; 2],
    /// Axis label colours ([`COLOR_UNSET`]).
    pub axis_label_color: [Cell<u32>; 2],
    /// Tick text fonts.
    pub axis_tick_font: [RefCell<Option<Rc<dyn FontInterface>>>; 2],
    /// Tick text colours ([`COLOR_UNSET`]).
    pub axis_tick_color: [Cell<u32>; 2],
    /// Rotation (0); only the y label is drawn rotated.
    pub axis_label_rotation: [Cell<i32>; 2],
    /// Set in the constructor to RGB (255, 0, 255) converted to the native colour format:
    /// the transparent colour of the rotated label buffer.
    pub transparent_color: Cell<u32>,
    /// Buffer allocated by `AllocateHitTestData`.
    pub hit_test_result_data: RefCell<Option<Vec<u8>>>,
    /// Size of `hit_test_result_data`.
    pub hit_test_result_size: Cell<u32>,
    /// A list of `DynamicGraphObject` pointers.
    pub dynamic_objects: RefCell<Vec<Rc<dyn DynamicGraphObject>>>,
}

impl WinGraph {
    /// The data with its defaults; not yet a window, see [`WinGraph::new`].
    pub fn new_data() -> WinGraph {
        let auto = Rect::new(AUTO_POS, AUTO_POS, AUTO_POS, AUTO_POS);
        // The ctor ends with GS()->ConvertRGBValueToNative(255, 0, 255);
        // without a graphic system the original would call through null.
        let magenta = services::gs().map_or(0, |g| g.convert_rgb_value_to_native(255, 0, 255));
        WinGraph {
            win: Window::new(),
            iface: OnceCell::new(),
            field_158: Cell::new(1),
            graph_area: Cell::new(auto),
            fonts_loaded: Cell::new(false),
            title: RefCell::new(String::new()),
            title_rect: Cell::new(auto),
            title_font: RefCell::new(None),
            title_color: Cell::new(COLOR_UNSET),
            title_height: Cell::new(DEFAULT_TITLE_HEIGHT),
            title_align: Cell::new(ALIGN_CENTER),
            background_fill_color: Cell::new(DEFAULT_BACKGROUND_FILL_COLOR),
            background_fill: Cell::new(true),
            background_outline: Cell::new(true),
            background_outline_color: Cell::new(0),
            graph_area_fill: Cell::new(false),
            graph_area_fill_color: Cell::new(DEFAULT_GRAPH_AREA_FILL_COLOR),
            graph_area_outline: Cell::new(true),
            graph_area_outline_color: Cell::new(0),
            background_pattern: RefCell::new(None),
            graph_background_pattern: RefCell::new(None),
            draw_axes: Cell::new(false),
            major_tick_usage: [Cell::new(true), Cell::new(true)],
            minor_tick_usage: [Cell::new(false), Cell::new(false)],
            major_tick_grid: [Cell::new(true), Cell::new(true)],
            minor_tick_grid: [Cell::new(false), Cell::new(false)],
            tick_text_drawing: [Cell::new(false), Cell::new(true)],
            axis_line_color: Cell::new(0),
            axis_min: [Cell::new(AUTO_VALUE), Cell::new(AUTO_VALUE)],
            axis_max: [Cell::new(AUTO_VALUE), Cell::new(AUTO_VALUE)],
            major_tick_spacing: [Cell::new(AUTO_VALUE), Cell::new(AUTO_VALUE)],
            minor_tick_spacing: [Cell::new(AUTO_VALUE), Cell::new(AUTO_VALUE)],
            tick_decimal_places: [Cell::new(AUTO_DECIMALS), Cell::new(AUTO_DECIMALS)],
            major_tick_length: [Cell::new(DEFAULT_MAJOR_TICK_LENGTH), Cell::new(DEFAULT_MAJOR_TICK_LENGTH)],
            minor_tick_length: [Cell::new(DEFAULT_MINOR_TICK_LENGTH), Cell::new(DEFAULT_MINOR_TICK_LENGTH)],
            tick_color: Cell::new(0),
            tick_text_align: [Cell::new(ALIGN_CENTER), Cell::new(ALIGN_RIGHT)],
            axis_zero_position: [Cell::new(AUTO_POS), Cell::new(AUTO_POS)],
            axis_label: [RefCell::new(String::new()), RefCell::new(String::new())],
            axis_label_rect: [Cell::new(auto), Cell::new(auto)],
            axis_label_align: [Cell::new(ALIGN_CENTER), Cell::new(ALIGN_LEFT)],
            axis_label_font: [RefCell::new(None), RefCell::new(None)],
            axis_label_color: [Cell::new(COLOR_UNSET), Cell::new(COLOR_UNSET)],
            axis_tick_font: [RefCell::new(None), RefCell::new(None)],
            axis_tick_color: [Cell::new(COLOR_UNSET), Cell::new(COLOR_UNSET)],
            axis_label_rotation: [Cell::new(ROTATION_NONE), Cell::new(ROTATION_NONE)],
            transparent_color: Cell::new(magenta),
            hit_test_result_data: RefCell::new(None),
            hit_test_result_size: Cell::new(0),
            dynamic_objects: RefCell::new(Vec::new()),
        }
    }

    /// `new WinGraph()`.
    pub fn new() -> Rc<WinGraph> {
        finish_new_graph(WinGraph::new_data())
    }

    /// The interface object (None before [`finish_new_graph`]).
    pub fn iface(&self) -> Option<&GraphIface> {
        self.iface.get()
    }
}

impl Drop for WinGraph {
    /// Runs [`shutdown`], then the list and strings are released; the window's own drop follows.
    fn drop(&mut self) {
        base::shutdown(&*self);
        let objs = std::mem::take(&mut *self.dynamic_objects.borrow_mut());
        drop(objs);
    }
}

impl WinInterface for WinGraph {
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::Graph(self))
    }
    crate::impl_win_plumbing!(win);
    crate::impl_graph_win_slots!();

    // The interface lookup: GraphInterface (the interface object bound by finish_new_graph), then Window's.
    crate::win_interface_ids! { WinGraph { dyn GraphInterface } }
    fn as_graph(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn GraphInterface>> {
        let o = &self;
        o.iface().and_then(GraphIface::get)
    }
    fn init(&self) -> bool {
        base::init(self)
    }
    fn shutdown(&self) -> bool {
        base::shutdown(self)
    }
}

impl GraphInterface for WinGraph {
    crate::impl_graph_plumbing!();
}

/// GraphInterface and the other virtuals of WinGraph.
pub trait GraphInterface: WinInterface {
    /// The WinGraph part of the object.
    fn graph(&self) -> &WinGraph;
    fn as_graph_dyn(&self) -> &dyn GraphInterface;

    // ---- GraphInterface (interface slot [class vtable slot]) ----

    fn set_background_fill(&self, on: bool) {
        self.graph().background_fill.set(on);
    }
    fn set_background_outline(&self, on: bool) {
        self.graph().background_outline.set(on);
    }
    fn set_background_fill_color(&self, color: u32) {
        self.graph().background_fill_color.set(color);
    }
    fn set_background_outline_color(&self, color: u32) {
        self.graph().background_outline_color.set(color);
    }
    fn set_background_pattern(&self, pattern: Option<Rc<dyn BufferInterface>>) {
        *self.graph().background_pattern.borrow_mut() = pattern;
    }
    fn set_graph_area_outline_and_fill(&self, outline: bool, fill: bool) {
        self.graph().graph_area_outline.set(outline);
        self.graph().graph_area_fill.set(fill);
    }
    fn set_graph_area_outline_color(&self, color: u32) {
        self.graph().graph_area_outline_color.set(color);
    }
    fn set_graph_area_fill_color(&self, color: u32) {
        self.graph().graph_area_fill_color.set(color);
    }
    fn set_graph_background_pattern(&self, pattern: Option<Rc<dyn BufferInterface>>) {
        *self.graph().graph_background_pattern.borrow_mut() = pattern;
    }
    fn set_graph_area(&self, r: &Rect) {
        self.graph().graph_area.set(*r);
    }
    fn get_graph_area(&self) -> Rect {
        self.graph().graph_area.get()
    }
    /// `None` draws into the window's buffer.
    fn complete_redraw(&self, buf: Option<&Rc<dyn BufferInterface>>) {
        base::complete_redraw(self.as_graph_dyn(), buf);
    }
    fn set_axis_min_value(&self, axis: u32, v: f32) {
        if let Some(i) = ax(axis) {
            self.graph().axis_min[i].set(v);
        }
    }
    fn set_axis_max_value(&self, axis: u32, v: f32) {
        if let Some(i) = ax(axis) {
            self.graph().axis_max[i].set(v);
        }
    }
    fn set_axis_zero_position(&self, axis: u32, px: i32) {
        if let Some(i) = ax(axis) {
            self.graph().axis_zero_position[i].set(px);
        }
    }
    fn set_axis_line_color(&self, color: u32) {
        self.graph().axis_line_color.set(color);
    }
    /// `automatic` resets the label rect to automatic.
    fn set_axis_label(&self, axis: u32, text: &str, automatic: bool) {
        if let Some(i) = ax(axis) {
            *self.graph().axis_label[i].borrow_mut() = text.to_string();
            if automatic {
                let mut r = self.graph().axis_label_rect[i].get();
                r.left = AUTO_POS;
                self.graph().axis_label_rect[i].set(r);
            }
        }
    }
    fn set_axis_label_position(&self, axis: u32, r: &Rect) {
        if let Some(i) = ax(axis) {
            self.graph().axis_label_rect[i].set(*r);
        }
    }
    fn set_axis_label_font(&self, axis: u32, font: Option<Rc<dyn FontInterface>>, color: u32) {
        if let Some(i) = ax(axis) {
            let g = self.graph();
            base::store_font(&g.axis_label_font[i], font);
            if color != COLOR_UNSET {
                g.axis_label_color[i].set(color);
            }
        }
    }
    fn set_axis_label_rotation(&self, axis: u32, rotation: i32) {
        if let Some(i) = ax(axis) {
            self.graph().axis_label_rotation[i].set(rotation);
        }
    }
    /// `usage != 0`.
    fn set_major_tick_usage(&self, axis: u32, usage: u32) {
        if let Some(i) = ax(axis) {
            self.graph().major_tick_usage[i].set(usage != 0);
        }
    }
    fn set_major_tick_spacing(&self, axis: u32, v: f32) {
        if let Some(i) = ax(axis) {
            self.graph().major_tick_spacing[i].set(v);
        }
    }
    fn set_major_tick_divisions(&self, axis: u32, divisions: u32, whole_pixels: bool) {
        base::set_major_tick_divisions(self.as_graph_dyn(), axis, divisions, whole_pixels);
    }
    /// `usage != 0`.
    fn set_major_tick_grid_usage(&self, axis: u32, usage: u32) {
        if let Some(i) = ax(axis) {
            self.graph().major_tick_grid[i].set(usage != 0);
        }
    }
    /// Clamped to 0 … 9.
    fn set_major_tick_decimal_places(&self, axis: u32, places: i32) {
        if let Some(i) = ax(axis) {
            let mut v = if places < 9 { places.trunc::<u8>() } else { 9 };
            if places <= 0 {
                v = 0;
            }
            self.graph().tick_decimal_places[i].set(v);
        }
    }
    fn set_major_tick_length(&self, axis: u32, len: i32) {
        if let Some(i) = ax(axis) {
            self.graph().major_tick_length[i].set(len);
        }
    }
    fn set_axis_tick_font(&self, axis: u32, font: Option<Rc<dyn FontInterface>>, color: u32) {
        if let Some(i) = ax(axis) {
            let g = self.graph();
            base::store_font(&g.axis_tick_font[i], font);
            if color != COLOR_UNSET {
                g.axis_tick_color[i].set(color);
            }
        }
    }
    /// `usage != 0`.
    fn set_axis_tick_text_drawing(&self, axis: u32, usage: u32) {
        if let Some(i) = ax(axis) {
            self.graph().tick_text_drawing[i].set(usage != 0);
        }
    }
    fn set_tick_color(&self, color: u32) {
        self.graph().tick_color.set(color);
    }
    /// `usage == 1`.
    fn set_minor_tick_usage(&self, axis: u32, usage: u32) {
        if let Some(i) = ax(axis) {
            self.graph().minor_tick_usage[i].set(usage == 1);
        }
    }
    fn set_minor_tick_spacing(&self, axis: u32, v: f32) {
        if let Some(i) = ax(axis) {
            self.graph().minor_tick_spacing[i].set(v);
        }
    }
    fn set_minor_tick_divisions(&self, axis: u32, divisions: u32, whole_pixels: bool) {
        base::set_minor_tick_divisions(self.as_graph_dyn(), axis, divisions, whole_pixels);
    }
    /// Sets whether an axis uses minor tick grid lines. Grid lines are used when `usage == 1`.
    fn set_minor_tick_grid_usage(&self, axis: u32, usage: u32) {
        if let Some(i) = ax(axis) {
            self.graph().minor_tick_grid[i].set(usage == 1);
        }
    }
    /// Sets the minor tick length for an axis.
    fn set_minor_tick_length(&self, axis: u32, len: i32) {
        if let Some(i) = ax(axis) {
            self.graph().minor_tick_length[i].set(len);
        }
    }
    /// Sets the title from a string, with an `automatic` flag.
    fn set_title(&self, text: &str, automatic: bool) {
        let g = self.graph();
        *g.title.borrow_mut() = text.to_string();
        if automatic {
            let mut r = g.title_rect.get();
            r.left = AUTO_POS;
            g.title_rect.set(r);
        }
    }
    /// Sets the title position from a rectangle.
    fn set_title_position(&self, r: &Rect) {
        self.graph().title_rect.set(*r);
    }
    /// Sets the title font (a font object) and color.
    fn set_title_font(&self, font: Option<Rc<dyn FontInterface>>, color: u32) {
        let g = self.graph();
        base::store_font(&g.title_font, font);
        if color != COLOR_UNSET {
            g.title_color.set(color);
        }
    }
    /// Hit testing finds nothing on this graph.
    fn do_hit_test(&self, _pt: &Point, _result: &mut u32) -> bool {
        false
    }
    /// Allocates hit test data of the given size.
    fn allocate_hit_test_data(&self, size: u32) -> bool {
        base::allocate_hit_test_data(self.graph(), size)
    }
    /// Returns a copy of the hit test result bytes.
    fn get_hit_test_result_data(&self) -> Option<Vec<u8>> {
        self.graph().hit_test_result_data.borrow().clone()
    }
    /// Draws a line from (x1, y1) to (x2, y2) on a buffer, with a color and thickness.
    #[allow(clippy::too_many_arguments)]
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
    /// Draws a rectangle outline on a buffer, with a color and thickness.
    fn draw_rectangle_outline(&self, buf: &Rc<dyn BufferInterface>, r: &Rect, color: u32, thickness: u32) -> bool {
        rzdraw::draw_rectangle_outline(buf.as_ref(), r, color, thickness)
    }
    /// Fills a rectangle on a buffer with a color.
    /// The alpha value is not used.
    fn fill(&self, buf: &Rc<dyn BufferInterface>, color: u32, r: &Rect, _alpha: f32) -> bool {
        base::fill(buf, color, r)
    }
    /// Copies the source rectangle from one buffer into the destination rectangle of another buffer.
    fn blt(
        &self,
        src: &Rc<dyn BufferInterface>,
        dst: &Rc<dyn BufferInterface>,
        src_rect: &Rect,
        dst_rect: &Rect,
    ) -> bool {
        base::blt(src, dst, src_rect, dst_rect)
    }
    /// Appends the object to the end of the dynamic objects list.
    fn add_dynamic_graph_object(&self, obj: Rc<dyn DynamicGraphObject>) {
        self.graph().dynamic_objects.borrow_mut().push(obj);
    }
    /// Removes every entry holding the object from the list.
    /// The object is not deleted.
    fn remove_dynamic_graph_object(&self, obj: &Rc<dyn DynamicGraphObject>) {
        self.graph().dynamic_objects.borrow_mut().retain(|o| !same_rc(o, obj));
    }
    fn add_misc_graph_text_info(&self) -> Rc<MiscGraphTextInfo> {
        let o = Rc::new(MiscGraphTextInfo::new());
        self.add_dynamic_graph_object(o.clone());
        o
    }
    fn add_misc_graph_line(&self) -> Rc<MiscGraphLine> {
        let o = Rc::new(MiscGraphLine::new());
        self.add_dynamic_graph_object(o.clone());
        o
    }
    fn add_misc_graph_rect(&self) -> Rc<MiscGraphRect> {
        let o = Rc::new(MiscGraphRect::new());
        self.add_dynamic_graph_object(o.clone());
        o
    }
    fn add_misc_graph_arrow(&self) -> Rc<MiscGraphArrow> {
        let o = Rc::new(MiscGraphArrow::new());
        self.add_dynamic_graph_object(o.clone());
        o
    }
    fn add_misc_graph_picture(&self) -> Rc<MiscGraphPicture> {
        let o = Rc::new(MiscGraphPicture::new());
        self.add_dynamic_graph_object(o.clone());
        o
    }
    /// Returns this object as a window.
    fn as_igz_win(&self) -> Option<WinRef> {
        self.graph().win.this()
    }

    // ---- WinGraph virtuals outside GraphInterface ----

    fn load_default_fonts(&self) {
        base::load_default_fonts(self.as_graph_dyn());
    }
    fn draw_background(&self, buf: &Rc<dyn BufferInterface>) {
        base::draw_background(self.as_graph_dyn(), buf);
    }
    fn draw_graph_area_background(&self, buf: &Rc<dyn BufferInterface>) {
        base::draw_graph_area_background(self.as_graph_dyn(), buf);
    }
    fn draw_axes(&self, buf: &Rc<dyn BufferInterface>) {
        base::draw_axes(self.as_graph_dyn(), buf);
    }
    /// Draws ticks for the axes in the mask.
    fn draw_ticks(&self, buf: &Rc<dyn BufferInterface>, axes: u32) {
        base::draw_ticks(self.as_graph_dyn(), buf, axes);
    }
    /// Draws tick text for the axes in the mask.
    fn draw_tick_text(&self, buf: &Rc<dyn BufferInterface>, axes: u32) {
        base::draw_tick_text(self.as_graph_dyn(), buf, axes);
    }
    /// This graph draws no data.
    fn draw_graph_data(&self, _buf: &Rc<dyn BufferInterface>) {}
    fn draw_dynamic_objects(&self, buf: &Rc<dyn BufferInterface>) {
        base::draw_dynamic_objects(self.as_graph_dyn(), buf);
    }
    fn draw_titles(&self, buf: &Rc<dyn BufferInterface>) {
        base::draw_titles(self.as_graph_dyn(), buf);
    }
    fn value_to_pixel(&self, axis: u32, v: f32, clamp: bool) -> i32 {
        base::value_to_pixel(self.graph(), axis, v, clamp)
    }
    fn pixel_to_value(&self, axis: u32, px: i32, clamp: bool) -> f32 {
        base::pixel_to_value(self.graph(), axis, px, clamp)
    }
    fn value_amount_to_pixel_amount(&self, axis: u32, v: f32) -> i32 {
        base::value_amount_to_pixel_amount(self.graph(), axis, v)
    }
    fn pixel_amount_to_value_amount(&self, axis: u32, px: i32) -> f32 {
        base::pixel_amount_to_value_amount(self.graph(), axis, px)
    }
    /// This graph returns 90.
    fn get_highest_axis_value(&self, _axis: u32) -> f32 {
        BASE_HIGHEST_AXIS_VALUE
    }
    /// This graph returns 0.
    fn get_lowest_axis_value(&self, _axis: u32) -> f32 {
        BASE_LOWEST_AXIS_VALUE
    }
    fn calculate_axis_zero_position(&self, axis: u32) {
        base::calculate_axis_zero_position(self.as_graph_dyn(), axis);
    }
    fn window_pixel_to_graph_pixel(&self, axis: u32, px: i32) -> i32 {
        base::window_pixel_to_graph_pixel(self.graph(), axis, px)
    }
    fn graph_pixel_to_window_pixel(&self, axis: u32, px: i32) -> i32 {
        base::graph_pixel_to_window_pixel(self.graph(), axis, px)
    }
    fn get_max_tick_length_for_axis(&self, axis: u32) -> i32 {
        base::get_max_tick_length_for_axis(self.graph(), axis)
    }
    fn commit_default_values(&self) {
        base::commit_default_values(self.as_graph_dyn());
    }
    fn get_automatic_title_rect(&self, r: &mut Rect) {
        base::get_automatic_title_rect(self.as_graph_dyn(), r);
    }
    fn get_automatic_graph_area_rect(&self, r: &mut Rect) {
        base::get_automatic_graph_area_rect(self.as_graph_dyn(), r);
    }
    fn get_automatic_axis_label_rect(&self, axis: u32, r: &mut Rect) {
        base::get_automatic_axis_label_rect(self.as_graph_dyn(), axis, r);
    }
    fn get_automatic_axis_min_value(&self, axis: u32, out: &mut f32) {
        base::get_automatic_axis_min_value(self.as_graph_dyn(), axis, out);
    }
    fn get_automatic_axis_max_value(&self, axis: u32, out: &mut f32) {
        base::get_automatic_axis_max_value(self.as_graph_dyn(), axis, out);
    }
    fn get_automatic_axis_major_tick_spacing(&self, axis: u32, out: &mut f32) {
        if let Some(i) = ax(axis) {
            let g = self.graph();
            *out = (g.axis_max[i].get() - g.axis_min[i].get()) * 0.125;
        }
    }
    fn get_automatic_axis_minor_tick_spacing(&self, axis: u32, out: &mut f32) {
        if let Some(i) = ax(axis) {
            *out = self.graph().major_tick_spacing[i].get() * 0.5;
        }
    }
}
framework::interface_id!(dyn GraphInterface = IID_IGZGRAPH);

/// The WinGraph implementations the [`GraphInterface`] defaults and the WinInterface
/// overrides call. `this` is the most derived object.
pub mod base {
    use super::*;

    /// Answers the graph interface, then the window's own interfaces. The IID table of the base's [`win_interface_ids!`](crate::win_interface_ids) list, for the derived types whose query chains to this one.
    pub fn query_interface(iid: u32) -> bool {
        <WinGraph as crate::win::WinInterface>::class_interface_ids().contains(&iid)
    }

    /// The font setters' store: `AddRef` the new font and Release the old one
    /// unless they are the same object.
    pub fn store_font(slot: &RefCell<Option<Rc<dyn FontInterface>>>, font: Option<Rc<dyn FontInterface>>) {
        let same = same_font(slot.borrow().as_ref(), font.as_ref());
        if !same {
            let old = std::mem::replace(&mut *slot.borrow_mut(), font);
            drop(old);
        }
    }

    /// Turns on the private buffer (winflag `0x1_0000`), then initialises the window.
    pub fn init(this: &dyn GraphInterface) -> bool {
        if this.get_flag(flags::INITIALIZED) {
            return true;
        }
        this.set_flag(flags::PRIVATE_BUFFER, true);
        win::base::init(this.as_win())
    }

    /// Deletes the dynamic objects, releases the fonts and patterns, frees the hit test data and clears the fonts-loaded flag, then shuts down the window.
    pub fn shutdown(this: &dyn GraphInterface) -> bool {
        let g = this.graph();
        if !g.dynamic_objects.borrow().is_empty() {
            let objs = std::mem::take(&mut *g.dynamic_objects.borrow_mut());
            drop(objs);
        }
        let f = g.title_font.borrow_mut().take();
        drop(f);
        let p = g.background_pattern.borrow_mut().take();
        drop(p);
        let p = g.graph_background_pattern.borrow_mut().take();
        drop(p);
        for i in 0..2 {
            let f = g.axis_label_font[i].borrow_mut().take();
            drop(f);
            let f = g.axis_tick_font[i].borrow_mut().take();
            drop(f);
        }
        let d = g.hit_test_result_data.borrow_mut().take();
        drop(d);
        g.fonts_loaded.set(false);
        win::base::shutdown(this.as_win())
    }

    /// Loads default fonts: title 24, axis labels 16, tick text 14 ("arial", else "helvetica"), each only when none is set, through the virtual setters with [`COLOR_UNSET`].
    pub fn load_default_fonts(this: &dyn GraphInterface) {
        let g = this.graph();
        if g.title_font.borrow().is_none()
            && let Some(f) = acquire_default_font(FONT_ARIAL, FONT_HELVETICA, TITLE_FONT_SIZE)
        {
            this.set_title_font(Some(f), COLOR_UNSET);
        }
        for axis in 0..2u32 {
            if g.axis_label_font[axis as usize].borrow().is_none()
                && let Some(f) = acquire_default_font(FONT_ARIAL, FONT_HELVETICA, LABEL_FONT_SIZE)
            {
                this.set_axis_label_font(axis, Some(f), COLOR_UNSET);
            }
            if g.axis_tick_font[axis as usize].borrow().is_none()
                && let Some(f) = acquire_default_font(FONT_ARIAL, FONT_HELVETICA, TICK_FONT_SIZE)
            {
                this.set_axis_tick_font(axis, Some(f), COLOR_UNSET);
            }
        }
        g.fonts_loaded.set(true);
    }

    /// Calls `CompleteRedraw(nullptr)` and returns true.
    pub fn on_paint(this: &dyn GraphInterface) -> bool {
        this.complete_redraw(None);
        true
    }

    fn am_capturing(this: &dyn GraphInterface) -> bool {
        // Whether this window is the window manager's current capture.
        match this.win().wm().and_then(|m| m.get_capture()) {
            Some(c) => c.win().handle() == this.win().handle(),
            None => false,
        }
    }

    /// Takes the capture (`SetCapture()`), returns true.
    pub fn on_mouse_down_l(this: &dyn GraphInterface, _x: i32, _y: i32, _flags: u32) -> bool {
        if let Some(m) = this.win().wm() {
            m.set_capture(this.win().this().as_ref());
        }
        true
    }

    /// Releases the capture if this window holds it; returns true.
    pub fn on_mouse_up_l(this: &dyn GraphInterface, _x: i32, _y: i32, _flags: u32) -> bool {
        if !am_capturing(this) {
            return true;
        }
        if let Some(m) = this.win().wm() {
            m.release_capture(this.win().this().as_ref());
        }
        true
    }

    /// While capturing, calls `IsPointInWindowWindowCoordinates` (overridable; result unused); returns true.
    pub fn on_mouse_move(this: &dyn GraphInterface, x: i32, y: i32, _flags: u32) -> bool {
        if !am_capturing(this) {
            return true;
        }
        this.is_point_in_window_window_coordinates(x, y);
        true
    }

    /// Sets the area as the window does, then invalidates this window and its parents.
    pub fn set_area(this: &dyn GraphInterface, l: i32, t: i32, r: i32, b: i32) {
        win::base::set_area(this.as_win(), l, t, r, b);
        this.invalidate_self_and_parents();
    }

    /// spacing = (max - min) / divisions; with `whole_pixels` the spacing is the value of max(4, its pixel amount).
    pub fn set_major_tick_divisions(this: &dyn GraphInterface, axis: u32, divisions: u32, whole_pixels: bool) {
        let Some(i) = ax(axis) else { return };
        let g = this.graph();
        let mut spacing = (g.axis_max[i].get() - g.axis_min[i].get()) / u2f(divisions);
        if whole_pixels {
            let px = this.value_amount_to_pixel_amount(axis, spacing);
            spacing = this.pixel_amount_to_value_amount(axis, if px > 3 { px } else { 4 });
        }
        g.major_tick_spacing[i].set(spacing);
    }

    /// spacing = major / divisions. The old minor spacing is converted to pixels first and that result is unused. With `whole_pixels`, a spacing of at most one pixel becomes two pixels' worth, and minor ticks are switched off when that is more than half the major spacing.
    pub fn set_minor_tick_divisions(this: &dyn GraphInterface, axis: u32, divisions: u32, whole_pixels: bool) {
        let Some(i) = ax(axis) else { return };
        let g = this.graph();
        let spacing = g.major_tick_spacing[i].get() / u2f(divisions);
        let _ = this.value_amount_to_pixel_amount(axis, g.minor_tick_spacing[i].get());
        let mut v = spacing;
        if whole_pixels && this.value_amount_to_pixel_amount(axis, spacing) <= 1 {
            v = this.pixel_amount_to_value_amount(axis, 2);
            if v > g.major_tick_spacing[i].get() * 0.5 {
                g.minor_tick_usage[i].set(false);
            }
        }
        g.minor_tick_spacing[i].set(v);
    }

    pub fn get_max_tick_length_for_axis(g: &WinGraph, axis: u32) -> i32 {
        let Some(i) = ax(axis) else { return 0 };
        let mut v = if g.major_tick_usage[i].get() {
            let l = g.major_tick_length[i].get();
            if l >= 0 { l } else { 0 }
        } else {
            0
        };
        if g.minor_tick_usage[i].get() && v < g.minor_tick_length[i].get() {
            v = g.minor_tick_length[i].get();
        }
        v
    }

    /// Allocates a new block of `size` bytes; the old block is freed only when it was smaller. Returns true.
    pub fn allocate_hit_test_data(g: &WinGraph, size: u32) -> bool {
        g.hit_test_result_size.set(size);
        *g.hit_test_result_data.borrow_mut() = Some(vec![0u8; size as usize]);
        true
    }

    /// Locks the buffer (0x8004) unless it is already locked, draws the line, then unlocks what it locked.
    pub fn draw_line(
        buf: &Rc<dyn BufferInterface>,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        color: u32,
        thickness: u32,
    ) -> bool {
        let locked_here = if buf.is_locked() {
            false
        } else {
            if !buf.lock(lock::LINE) {
                return false;
            }
            true
        };
        let r = buf.draw_line(x1, y1, x2, y2, color, thickness);
        if locked_here {
            buf.unlock(lock::LINE);
        }
        r
    }

    /// Same locking as drawing a line, but with 0x8001; fills the rect with `color`.
    pub fn fill(buf: &Rc<dyn BufferInterface>, color: u32, r: &Rect) -> bool {
        let locked_here = if buf.is_locked() {
            false
        } else {
            if !buf.lock(lock::FILL) {
                return false;
            }
            true
        };
        let res = buf.fill(color, r, None);
        if locked_here {
            buf.unlock(lock::FILL);
        }
        res
    }

    /// Blits `src` into `dst` from `src_rect` to `dst_rect`; `dst` is locked with 0x8010 unless it is already locked.
    pub fn blt(src: &Rc<dyn BufferInterface>, dst: &Rc<dyn BufferInterface>, src_rect: &Rect, dst_rect: &Rect) -> bool {
        let locked_here = if dst.is_locked() {
            false
        } else {
            if !dst.lock(lock::BLT) {
                return false;
            }
            true
        };
        let r = dst.blt(src.as_ref(), src_rect, dst_rect, None);
        if locked_here {
            dst.unlock(lock::BLT);
        }
        r
    }

    /// Resolves every automatic value. Per axis: min ([`get_automatic_axis_min_value`]), max ([`get_automatic_axis_max_value`]; when both were automatic and came out equal, max becomes max / 0.9, or 1 for 0), and tick decimal places from the range. Then the graph area (via the overridable graph-area setter) and title rect. Then per axis the label rect, major and minor spacings, and [`calculate_axis_zero_position`].
    pub fn commit_default_values(this: &dyn GraphInterface) {
        let g = this.graph();
        for axis in 0..2u32 {
            let i = axis as usize;
            let mut auto_min = false;
            if g.axis_min[i].get() == AUTO_VALUE {
                let mut v = 0.0;
                this.get_automatic_axis_min_value(axis, &mut v);
                g.axis_min[i].set(v);
                auto_min = true;
            }
            let mut max = g.axis_max[i].get();
            if max == AUTO_VALUE {
                let mut v = 0.0;
                this.get_automatic_axis_max_value(axis, &mut v);
                g.axis_max[i].set(v);
                max = v;
                if auto_min && g.axis_min[i].get() == max {
                    // cmpneqss: the division result unless max == 0 (NaN counts as "not equal").
                    max = if max != 0.0 || max.is_nan() { max / 0.9 } else { 1.0 };
                    g.axis_max[i].set(max);
                }
            }
            if g.tick_decimal_places[i].get() == AUTO_DECIMALS {
                let range = max - g.axis_min[i].get();
                let places = if !(10.0 > range) {
                    0
                } else if 0.0001 > range {
                    5
                } else if 0.001 > range {
                    4
                } else if 0.01 > range {
                    3
                } else {
                    u8::from(0.1 > range) + 1
                };
                g.tick_decimal_places[i].set(places);
            }
        }
        if g.graph_area.get().left == AUTO_POS {
            let mut r = Rect::new(0, 0, 0, 0);
            this.get_automatic_graph_area_rect(&mut r);
            this.set_graph_area(&r);
        }
        if g.title_rect.get().left == AUTO_POS {
            let mut r = Rect::new(0, 0, 0, 0);
            this.get_automatic_title_rect(&mut r);
            g.title_rect.set(r);
        }
        for axis in 0..2u32 {
            let i = axis as usize;
            if g.axis_label_rect[i].get().left == AUTO_POS {
                let mut r = Rect::new(0, 0, 0, 0);
                this.get_automatic_axis_label_rect(axis, &mut r);
                g.axis_label_rect[i].set(r);
            }
            if g.major_tick_spacing[i].get() == AUTO_VALUE {
                let mut v = 0.0;
                this.get_automatic_axis_major_tick_spacing(axis, &mut v);
                g.major_tick_spacing[i].set(v);
            }
            if g.minor_tick_spacing[i].get() == AUTO_VALUE {
                let mut v = 0.0;
                this.get_automatic_axis_minor_tick_spacing(axis, &mut v);
                g.minor_tick_spacing[i].set(v);
            }
            this.calculate_axis_zero_position(axis);
        }
    }

    /// The automatic title rect is (4, 4, `GetW()` - 4, title height + 4).
    pub fn get_automatic_title_rect(this: &dyn GraphInterface, r: &mut Rect) {
        let w = this.get_w();
        *r = Rect::new(4, 4, w.wrapping_sub(4), this.graph().title_height.get().wrapping_add(4));
    }

    /// The tick text extent `GetAutomaticGraphAreaRect` / `GetAutomaticAxisLabelRect`
    /// reserve: 0 without tick text, 16 without a font, the font's char height
    /// for x, the width of the formatted maximum for y.
    fn tick_text_extent(g: &WinGraph, i: usize) -> i32 {
        if !g.tick_text_drawing[i].get() {
            return 0;
        }
        let font = g.axis_tick_font[i].borrow().clone();
        let Some(font) = font else { return NO_FONT_EXTENT };
        if i == 0 {
            return font.char_height(&[]);
        }
        let s = sprintf_fixed(g.tick_decimal_places[i].get().wrapping_add(b'0'), f64::from(g.axis_max[i].get()), false);
        font.get_string_width(&s)
    }

    /// The automatic graph area is (16, 16, w - 16, h - 16). The top moves below an automatic title, the bottom above the x ticks, tick text and label when the x label is automatic, and the left moves right of the y ticks, tick text and label when the y label is automatic.
    pub fn get_automatic_graph_area_rect(this: &dyn GraphInterface, r: &mut Rect) {
        let g = this.graph();
        let mut tick_len = [0i32; 2];
        let mut tick_text = [0i32; 2];
        let mut label = [0i32; 2];
        for i in 0..2usize {
            tick_len[i] = if g.major_tick_usage[i].get() { g.major_tick_length[i].get() } else { 0 };
            tick_text[i] = tick_text_extent(g, i);
            label[i] = if g.axis_label[i].borrow().is_empty() {
                0
            } else {
                let font = g.axis_label_font[i].borrow().clone();
                match font {
                    None => NO_FONT_EXTENT,
                    Some(f) => f.char_height(&[]),
                }
            };
        }
        let w = this.get_w().wrapping_sub(16);
        let h = this.get_h().wrapping_sub(16);
        *r = Rect::new(16, 16, w, h);
        if g.title_rect.get().left == AUTO_POS {
            r.top = g.title_height.get().wrapping_add(4);
        }
        if g.axis_label_rect[0].get().left == AUTO_POS {
            r.bottom = this
                .get_h()
                .wrapping_sub(4)
                .wrapping_sub(tick_len[0])
                .wrapping_sub(tick_text[0])
                .wrapping_sub(label[0]);
        }
        if g.axis_label_rect[1].get().left == AUTO_POS {
            r.left = label[1].wrapping_add(tick_len[1].wrapping_add(tick_text[1])).wrapping_add(4);
        }
    }

    /// For x, the label is centred under the tick text; for y, it sits left of the tick text (height and width swap for rotations 1 and 3). Other axes leave the rect unchanged.
    pub fn get_automatic_axis_label_rect(this: &dyn GraphInterface, axis: u32, r: &mut Rect) {
        let g = this.graph();
        let Some(i) = ax(axis) else { return };
        let tick_len = if g.major_tick_usage[i].get() { g.major_tick_length[i].get() } else { 0 };
        let tick_text = tick_text_extent(g, i);
        let text = g.axis_label[i].borrow().clone();
        let (label_h, label_w) = if text.is_empty() {
            (0, 0)
        } else {
            let font = g.axis_label_font[i].borrow().clone();
            match font {
                None => {
                    let a = g.graph_area.get();
                    (NO_FONT_EXTENT, a.right.wrapping_sub(a.left))
                }
                Some(f) => {
                    let h = f.char_height(&[]);
                    (h, f.get_string_width(text.as_bytes()))
                }
            }
        };
        let a = g.graph_area.get();
        if i == 0 {
            let mid = a.right.wrapping_sub(a.left) / 2 + a.left;
            let half = label_w / 2;
            let top = tick_text.wrapping_add(tick_len).wrapping_add(a.bottom);
            *r = Rect::new(
                mid.wrapping_sub(half),
                top,
                half.wrapping_add(mid).wrapping_add(1),
                label_h.wrapping_add(top),
            );
        } else {
            let right = a.left.wrapping_sub(tick_len).wrapping_sub(tick_text);
            let mid = a.bottom.wrapping_sub(a.top) / 2 + a.top;
            let (across, along) =
                if g.axis_label_rotation[i].get() | 2 == 2 { (label_w, label_h) } else { (label_h, label_w) };
            let half = along / 2;
            *r = Rect::new(
                right.wrapping_sub(across),
                mid.wrapping_sub(half),
                right,
                half.wrapping_add(mid).wrapping_add(1),
            );
        }
    }

    /// The automatic minimum is the lowest value / 0.9 when that is negative (or NaN), otherwise 0.
    pub fn get_automatic_axis_min_value(this: &dyn GraphInterface, axis: u32, out: &mut f32) {
        let v = this.get_lowest_axis_value(axis);
        *out = if 0.0 <= v { 0.0 } else { v / 0.9 };
    }

    /// The automatic maximum is the highest value / 0.9 when that is positive (or NaN), otherwise 0.
    pub fn get_automatic_axis_max_value(this: &dyn GraphInterface, axis: u32, out: &mut f32) {
        let v = this.get_highest_axis_value(axis);
        *out = if v <= 0.0 { 0.0 } else { v / 0.9 };
    }

    /// Where zero falls on the axis: if min is 0, the left or bottom edge; if max is 0, the right or top edge; otherwise the max edge moved by its pixel amount. Any axis other than 0 is treated as y.
    pub fn calculate_axis_zero_position(this: &dyn GraphInterface, axis: u32) {
        let g = this.graph();
        let Some(i) = ax(axis) else { return };
        let a = g.graph_area.get();
        let pos = if g.axis_min[i].get() == 0.0 {
            if axis == 0 { a.left } else { a.bottom }
        } else {
            let max = g.axis_max[i].get();
            if max == 0.0 {
                if axis == 0 { a.right } else { a.top }
            } else {
                let px = this.value_amount_to_pixel_amount(axis, max);
                let a = g.graph_area.get();
                if axis == 0 { a.right.wrapping_sub(px) } else { px.wrapping_add(a.top) }
            }
        };
        g.axis_zero_position[i].set(pos);
    }

    /// Full redraw: loads fonts on first use, commits default values, resets both zero positions, then draws the background, graph area, axes, ticks (7), tick text (7), data, dynamic objects and titles, each step through `GraphInterface`.
    pub fn complete_redraw(this: &dyn GraphInterface, buf: Option<&Rc<dyn BufferInterface>>) {
        let buf = match buf {
            Some(b) => b.clone(),
            None => match this.win().buffer_to_draw_to_ref() {
                Some(b) => b,
                None => return,
            },
        };
        if !this.graph().fonts_loaded.get() {
            this.load_default_fonts();
        }
        this.commit_default_values();
        for axis in 0..2 {
            this.calculate_axis_zero_position(axis);
        }
        this.draw_background(&buf);
        this.draw_graph_area_background(&buf);
        this.draw_axes(&buf);
        this.draw_ticks(&buf, AXES_ALL);
        this.draw_tick_text(&buf, AXES_ALL);
        this.draw_graph_data(&buf);
        this.draw_dynamic_objects(&buf);
        this.draw_titles(&buf);
    }

    /// Draws the background over (0, 0, w, h) of the target area: the pattern (blitted) or the fill (`Fill(color, clip)`), then the outline (`DrawRectangleOutline`).
    pub fn draw_background(this: &dyn GraphInterface, buf: &Rc<dyn BufferInterface>) {
        let g = this.graph();
        let a = this.win().area_to_draw_to();
        let rect = Rect::new(0, 0, a.right.wrapping_sub(a.left), a.bottom.wrapping_sub(a.top));
        let pattern = g.background_pattern.borrow().clone();
        if let Some(p) = pattern {
            let src = rect;
            if buf.lock(lock::BLT) {
                this.blt(&p, buf, &src, &rect);
                buf.unlock(lock::BLT);
            }
            return;
        }
        if g.background_fill.get() && buf.lock(lock::FILL) {
            buf.fill_all(g.background_fill_color.get(), Some(&rect));
            buf.unlock(lock::FILL);
        }
        if !g.background_outline.get() {
            return;
        }
        if !buf.lock(lock::OUTLINE) {
            return;
        }
        this.draw_rectangle_outline(buf, &rect, g.background_outline_color.get(), 1);
        buf.unlock(lock::OUTLINE);
    }

    /// Draws the graph area's background the same way as `draw_background`; the pattern's source rect is the area moved to (0, 0).
    pub fn draw_graph_area_background(this: &dyn GraphInterface, buf: &Rc<dyn BufferInterface>) {
        let g = this.graph();
        let area = g.graph_area.get();
        let pattern = g.graph_background_pattern.borrow().clone();
        if let Some(p) = pattern {
            let src = Rect::new(0, 0, area.right.wrapping_sub(area.left), area.bottom.wrapping_sub(area.top));
            if buf.lock(lock::BLT) {
                this.blt(&p, buf, &src, &area);
                buf.unlock(lock::BLT);
            }
            return;
        }
        if g.graph_area_fill.get() && buf.lock(lock::FILL) {
            buf.fill_all(g.graph_area_fill_color.get(), Some(&area));
            buf.unlock(lock::FILL);
        }
        if !g.graph_area_outline.get() {
            return;
        }
        if !buf.lock(lock::OUTLINE) {
            return;
        }
        this.draw_rectangle_outline(buf, &area, g.graph_area_outline_color.get(), 1);
        buf.unlock(lock::OUTLINE);
    }

    /// Draws the left and bottom edges of the graph area when the axes flag is set.
    pub fn draw_axes(this: &dyn GraphInterface, buf: &Rc<dyn BufferInterface>) {
        let g = this.graph();
        if !g.draw_axes.get() {
            return;
        }
        if !buf.lock(lock::LINE) {
            return;
        }
        let a = g.graph_area.get();
        this.draw_line(buf, a.left, a.top, a.left, a.bottom, g.axis_line_color.get(), 1);
        let a = g.graph_area.get();
        this.draw_line(buf, a.left, a.bottom, a.right, a.bottom, g.axis_line_color.get(), 1);
        buf.unlock(lock::LINE);
    }

    /// Draws major ticks from min to max + spacing / 100 every major spacing, with minor ticks between them. X ticks hang below the bottom edge (from the top edge when a grid is shown); y ticks sit left of the left edge (running to the right edge with a grid). Draws nothing unless one axis has major ticks.
    pub fn draw_ticks(this: &dyn GraphInterface, buf: &Rc<dyn BufferInterface>, axes: u32) {
        let g = this.graph();
        if !g.major_tick_usage[0].get() && !g.major_tick_usage[1].get() {
            return;
        }
        if !buf.lock(lock::LINE) {
            return;
        }
        if axes & 1 != 0 && g.major_tick_usage[0].get() {
            let a = g.graph_area.get();
            let major_y2 = a.bottom.wrapping_add(g.major_tick_length[0].get());
            let major_y1 = if g.major_tick_grid[0].get() { a.top } else { a.bottom };
            let (mut minor_y1, mut minor_y2) = (0, 0);
            if g.minor_tick_usage[0].get() {
                minor_y2 = a.bottom.wrapping_add(g.minor_tick_length[0].get());
                minor_y1 = if g.minor_tick_grid[0].get() { a.top } else { a.bottom };
            }
            let mut v = g.axis_min[0].get();
            if g.major_tick_spacing[0].get() / 100.0 + g.axis_max[0].get() >= v {
                loop {
                    let px = this.value_to_pixel(0, v, false);
                    this.draw_line(buf, px, major_y1, px, major_y2, g.tick_color.get(), 1);
                    if g.minor_tick_usage[0].get() {
                        let mut m = g.minor_tick_spacing[0].get() + v;
                        while v + g.major_tick_spacing[0].get() > m {
                            let mpx = this.value_to_pixel(0, m, false);
                            this.draw_line(buf, mpx, minor_y1, mpx, minor_y2, g.tick_color.get(), 1);
                            m += g.minor_tick_spacing[0].get();
                        }
                    }
                    let sp = g.major_tick_spacing[0].get();
                    v += sp;
                    if !(sp / 100.0 + g.axis_max[0].get() >= v) {
                        break;
                    }
                }
            }
        }
        if axes & 2 != 0 && g.major_tick_usage[1].get() {
            let a = g.graph_area.get();
            let major_x1 = a.left.wrapping_sub(g.major_tick_length[1].get());
            let major_x2 = if g.major_tick_grid[1].get() { a.right } else { a.left };
            let (mut minor_x1, mut minor_x2) = (0, 0);
            if g.minor_tick_usage[1].get() {
                minor_x1 = a.left.wrapping_sub(g.minor_tick_length[1].get());
                minor_x2 = if g.minor_tick_grid[1].get() { a.right } else { a.left };
            }
            let mut v = g.axis_min[1].get();
            if g.major_tick_spacing[1].get() / 100.0 + g.axis_max[1].get() >= v {
                loop {
                    let py = this.value_to_pixel(1, v, false);
                    this.draw_line(buf, major_x1, py, major_x2, py, g.tick_color.get(), 1);
                    if g.minor_tick_usage[1].get() {
                        let mut m = g.minor_tick_spacing[1].get() + v;
                        while v + g.major_tick_spacing[1].get() > m {
                            let mpy = this.value_to_pixel(1, m, false);
                            this.draw_line(buf, minor_x1, mpy, minor_x2, mpy, g.tick_color.get(), 1);
                            m += g.minor_tick_spacing[1].get();
                        }
                    }
                    let sp = g.major_tick_spacing[1].get();
                    v += sp;
                    if !(sp / 100.0 + g.axis_max[1].get() >= v) {
                        break;
                    }
                }
            }
        }
        buf.unlock(lock::LINE);
    }

    /// Draws the value of each major tick ("%.Nf" using the axis's decimal places) via `DrawTextParagraph`. X labels go below the major ticks, aligned by the x alignment, up to max + spacing / 4; y labels are right-aligned left of the ticks, up to max + spacing / 100.
    pub fn draw_tick_text(this: &dyn GraphInterface, buf: &Rc<dyn BufferInterface>, axes: u32) {
        let g = this.graph();
        if axes & 1 != 0 && g.tick_text_drawing[0].get() {
            let font = g.axis_tick_font[0].borrow().clone();
            if let Some(font) = font {
                let h = font.char_height(&[]);
                let a = g.graph_area.get();
                let base_y = a.bottom.wrapping_add(g.major_tick_length[0].get());
                let top = base_y.wrapping_add(2);
                let bottom = h.wrapping_add(base_y).wrapping_add(4);
                let mut v = g.axis_min[0].get();
                if g.major_tick_spacing[0].get() * 0.25 + g.axis_max[0].get() >= v {
                    loop {
                        let s = sprintf_fixed(g.tick_decimal_places[0].get().wrapping_add(b'0'), f64::from(v), false);
                        let w = font.get_string_width(&s);
                        let px = this.value_to_pixel(0, v, false);
                        let align = g.tick_text_align[0].get();
                        let (l, r) = if align == 1 {
                            let half = w / 2;
                            (px.wrapping_sub(half).wrapping_sub(1), half.wrapping_add(px).wrapping_add(1))
                        } else if align == 0 {
                            (px, w.wrapping_add(px).wrapping_add(2))
                        } else {
                            ((-2i32).wrapping_sub(w).wrapping_add(px), px)
                        };
                        let rect = Rect::new(l, top, r, bottom);
                        let color = text_color(g.axis_tick_color[0].get());
                        font.draw_text_paragraph(buf, &rect, &s, align, color, TEXT_DEFAULT, None, None);
                        v += g.major_tick_spacing[0].get();
                        if !(g.major_tick_spacing[0].get() * 0.25 + g.axis_max[0].get() >= v) {
                            break;
                        }
                    }
                }
            }
        }
        if axes & 2 != 0 && g.tick_text_drawing[1].get() {
            let font = g.axis_tick_font[1].borrow().clone();
            if let Some(font) = font {
                let h = font.char_height(&[]);
                let a = g.graph_area.get();
                let right = a.left.wrapping_sub(2).wrapping_sub(g.major_tick_length[1].get());
                let mut v = g.axis_min[1].get();
                if g.major_tick_spacing[1].get() / 100.0 + g.axis_max[1].get() >= v {
                    let half = h / 2;
                    loop {
                        let s = sprintf_fixed(g.tick_decimal_places[1].get().wrapping_add(b'0'), f64::from(v), false);
                        let w = font.get_string_width(&s);
                        let left = right.wrapping_sub(w);
                        let py = this.value_to_pixel(1, v, false);
                        let rect = Rect::new(left, py.wrapping_sub(half), right, half.wrapping_add(2).wrapping_add(py));
                        let color = text_color(g.axis_tick_color[1].get());
                        font.draw_text_paragraph(
                            buf,
                            &rect,
                            &s,
                            g.tick_text_align[1].get(),
                            color,
                            TEXT_DEFAULT,
                            None,
                            None,
                        );
                        v += g.major_tick_spacing[1].get();
                        if !(g.major_tick_spacing[1].get() / 100.0 + g.axis_max[1].get() >= v) {
                            break;
                        }
                    }
                }
            }
        }
    }

    /// Calls `DrawSelf` on every dynamic object in list order, passing this graph's `GraphInterface`.
    pub fn draw_dynamic_objects(this: &dyn GraphInterface, buf: &Rc<dyn BufferInterface>) {
        let objs: Vec<Rc<dyn DynamicGraphObject>> = this.graph().dynamic_objects.borrow().clone();
        for o in &objs {
            o.draw_self(this, buf);
        }
    }

    /// Draws the x label, the y label (rotated via a temporary buffer when its rotation is not 0) and the title, each with `DrawTextParagraph` in its rect.
    pub fn draw_titles(this: &dyn GraphInterface, buf: &Rc<dyn BufferInterface>) {
        let g = this.graph();
        let x_label = g.axis_label[0].borrow().clone();
        let x_font = g.axis_label_font[0].borrow().clone();
        if let (false, Some(font)) = (x_label.is_empty(), x_font) {
            let color = text_color(g.axis_label_color[0].get());
            font.draw_text_paragraph(
                buf,
                &g.axis_label_rect[0].get(),
                x_label.as_bytes(),
                g.axis_label_align[0].get(),
                color,
                TEXT_DEFAULT,
                None,
                None,
            );
        }
        let y_label = g.axis_label[1].borrow().clone();
        let y_font = g.axis_label_font[1].borrow().clone();
        if let (false, Some(font)) = (y_label.is_empty(), y_font) {
            if g.axis_label_rotation[1].get() == 0 {
                let color = text_color(g.axis_label_color[1].get());
                font.draw_text_paragraph(
                    buf,
                    &g.axis_label_rect[1].get(),
                    y_label.as_bytes(),
                    g.axis_label_align[1].get(),
                    color,
                    TEXT_DEFAULT,
                    None,
                    None,
                );
            } else {
                draw_rotated_y_label(this, buf, y_label.as_bytes());
            }
        }
        let title = g.title.borrow().clone();
        let title_font = g.title_font.borrow().clone();
        if let (false, Some(font)) = (title.is_empty(), title_font) {
            let color = text_color(g.title_color.get());
            font.draw_text_paragraph(
                buf,
                &g.title_rect.get(),
                title.as_bytes(),
                g.title_align.get(),
                color,
                TEXT_DEFAULT,
                None,
                None,
            );
        }
    }

    /// The rotated y label of `DrawTitles`: `GS()->CreateBuffer`, Init(w, h,
    /// colour type {3, 16 bpp}) with the label rect's size (+4, swapped for
    /// rotations 1 and 3), filled with the transparent colour, the text drawn
    /// in it, `SetTransparency`; then the destination (0x8020) and the
    /// temporary buffer (0x8040) are locked and the pixels copied rotated.
    ///
    /// The copy only runs when the destination's `GetBytesPerPixel()` is 8 or 16
    /// — the original compares bytes with bit counts, so with PixelBuffer
    /// (1, 2 or 4 bytes) it never copies anything. Where it runs, the
    /// original walks the colour surfaces; here the same pixel mapping is done
    /// with GetPixel/SetPixel (8 or 16 low bits), skipping the transparent
    /// colour when the temporary buffer has one. Without a graphic system or
    /// buffer the original would call through null; the label is skipped.
    fn draw_rotated_y_label(this: &dyn GraphInterface, buf: &Rc<dyn BufferInterface>, text: &[u8]) {
        let g = this.graph();
        let Some(gs) = services::gs() else { return };
        let Some(tmp) = gs.create_buffer() else { return };
        let lr = g.axis_label_rect[1].get();
        let rot = g.axis_label_rotation[1].get();
        let (w, h) = if rot | 2 == 2 {
            (lr.right.wrapping_add(4).wrapping_sub(lr.left), lr.bottom.wrapping_sub(lr.top).wrapping_add(4))
        } else {
            (lr.bottom.wrapping_add(4).wrapping_sub(lr.top), lr.right.wrapping_sub(lr.left).wrapping_add(4))
        };
        let trect = Rect::new(0, 0, w, h);
        // Init(w - l, h - t, BufferColorType{3, 16}).
        tmp.init(w.cast_unsigned(), h.cast_unsigned(), 3);
        if tmp.lock(lock::FILL) {
            tmp.fill(g.transparent_color.get(), &trect, None);
            tmp.unlock(lock::FILL);
        }
        let font = g.axis_label_font[1].borrow().clone();
        if let Some(font) = font {
            let color = text_color(g.axis_label_color[1].get());
            font.draw_text_paragraph(&tmp, &trect, text, g.axis_label_align[1].get(), color, TEXT_DEFAULT, None, None);
        }
        tmp.set_transparency(g.transparent_color.get());
        if buf.lock(lock::RAW_DST) {
            let dst_top = g.axis_label_rect[1].get().top;
            let angle = if rot == 1 {
                90
            } else if rot == 2 {
                180
            } else {
                270
            };
            let dst_left = g.axis_label_rect[1].get().left;
            if tmp.lock(lock::RAW_SRC) {
                let bpp = buf.get_bytes_per_pixel();
                if bpp == 8 || bpp == 16 {
                    let mask = if bpp == 16 { 0xFFFF } else { 0xFF };
                    let key = if tmp.get_transparency() { tmp.get_transparent_color().map(|k| k & mask) } else { None };
                    for sy in 0..h.max(0) {
                        for sx in 0..w.max(0) {
                            let v = tmp.get_pixel(sx.cast_unsigned(), sy.cast_unsigned()) & mask;
                            if key == Some(v) {
                                continue;
                            }
                            let (dx, dy) = match angle {
                                180 => (
                                    dst_left.wrapping_add(w).wrapping_sub(1).wrapping_sub(sx),
                                    dst_top.wrapping_add(h).wrapping_sub(1).wrapping_sub(sy),
                                ),
                                90 => (
                                    dst_left.wrapping_add(sy),
                                    dst_top.wrapping_add(w).wrapping_sub(1).wrapping_sub(sx),
                                ),
                                _ => (
                                    dst_left.wrapping_add(h).wrapping_sub(1).wrapping_sub(sy),
                                    dst_top.wrapping_add(sx),
                                ),
                            };
                            buf.set_pixel(dx.cast_unsigned(), dy.cast_unsigned(), v);
                        }
                    }
                }
                tmp.unlock(lock::RAW_SRC);
            }
            buf.unlock(lock::RAW_DST);
        }
        drop(tmp);
    }

    /// Converts a value to a pixel: x = v / ((max - min) / width) + zero; y = zero - v / ((max - min) / height). Clamped to the graph area when requested; other axes return 0.
    pub fn value_to_pixel(g: &WinGraph, axis: u32, v: f32, clamp: bool) -> i32 {
        let a = g.graph_area.get();
        let (px, lo, hi) = match axis {
            0 => {
                let scale = (g.axis_max[0].get() - g.axis_min[0].get()) / (a.right.wrapping_sub(a.left).to_f32_lossy());
                (cvtt(v / scale).wrapping_add(g.axis_zero_position[0].get()), a.left, a.right)
            }
            1 => {
                let scale = (g.axis_max[1].get() - g.axis_min[1].get()) / (a.bottom.wrapping_sub(a.top).to_f32_lossy());
                (g.axis_zero_position[1].get().wrapping_sub(cvtt(v / scale)), a.top, a.bottom)
            }
            _ => return 0,
        };
        if !clamp {
            return px;
        }
        let p = if px < lo { lo } else { px };
        if p > hi { hi } else { p }
    }

    /// Inverse of `value_to_pixel`; clamped to min … max when requested; other axes return 0.
    pub fn pixel_to_value(g: &WinGraph, axis: u32, px: i32, clamp: bool) -> f32 {
        let a = g.graph_area.get();
        let i = match axis {
            0 | 1 => axis as usize,
            _ => return 0.0,
        };
        let (max, min) = (g.axis_max[i].get(), g.axis_min[i].get());
        let span = if i == 0 { a.right.wrapping_sub(a.left) } else { a.bottom.wrapping_sub(a.top) };
        let scale = (max - min) / (span.to_f32_lossy());
        let d = if i == 0 {
            px.wrapping_sub(g.axis_zero_position[0].get())
        } else {
            g.axis_zero_position[1].get().wrapping_sub(px)
        };
        let v = (d.to_f32_lossy()) * scale;
        if !clamp {
            return v;
        }
        let v = maxss(min, v);
        if v > max { max } else { v }
    }

    /// Converts a value amount to pixels: `v / ((max - min) / span)`; other axes divide by 0.
    pub fn value_amount_to_pixel_amount(g: &WinGraph, axis: u32, v: f32) -> i32 {
        let a = g.graph_area.get();
        let scale = match axis {
            0 => (g.axis_max[0].get() - g.axis_min[0].get()) / (a.right.wrapping_sub(a.left).to_f32_lossy()),
            1 => (g.axis_max[1].get() - g.axis_min[1].get()) / (a.bottom.wrapping_sub(a.top).to_f32_lossy()),
            _ => 0.0,
        };
        cvtt(v / scale)
    }

    /// Converts a pixel amount to a value amount: `px * ((max - min) / span)`; other axes multiply by 0.
    pub fn pixel_amount_to_value_amount(g: &WinGraph, axis: u32, px: i32) -> f32 {
        let a = g.graph_area.get();
        let scale = match axis {
            0 => (g.axis_max[0].get() - g.axis_min[0].get()) / (a.right.wrapping_sub(a.left).to_f32_lossy()),
            1 => (g.axis_max[1].get() - g.axis_min[1].get()) / (a.bottom.wrapping_sub(a.top).to_f32_lossy()),
            _ => 0.0,
        };
        (px.to_f32_lossy()) * scale
    }

    /// Subtracts the graph area's left / top from a window pixel.
    pub fn window_pixel_to_graph_pixel(g: &WinGraph, axis: u32, px: i32) -> i32 {
        let a = g.graph_area.get();
        match axis {
            0 => px.wrapping_sub(a.left),
            1 => px.wrapping_sub(a.top),
            _ => 0,
        }
    }

    /// Adds the graph area's left / top to a graph pixel.
    pub fn graph_pixel_to_window_pixel(g: &WinGraph, axis: u32, px: i32) -> i32 {
        let a = g.graph_area.get();
        match axis {
            0 => px.wrapping_add(a.left),
            1 => px.wrapping_add(a.top),
            _ => 0,
        }
    }
}

/// `DynamicGraphObject`: something drawn over the graph after its data
/// Implementations provide `draw_self`, which draws the object.
pub trait DynamicGraphObject {
    /// Draws the object over the graph, into the buffer.
    fn draw_self(&self, graph: &dyn GraphInterface, buf: &Rc<dyn BufferInterface>);
}

/// `MiscGraphLine` (`AddMiscGraphLine`, 40 bytes). The ctor sets only colour and
/// thickness; the end points are the caller's (uninitialised in the
/// original, 0 here).
pub struct MiscGraphLine {
    pub x1: Cell<i32>,
    pub y1: Cell<i32>,
    pub x2: Cell<i32>,
    pub y2: Cell<i32>,
    /// Defaults to 0.
    pub color: Cell<u32>,
    /// Defaults to 1.
    pub thickness: Cell<u32>,
}

impl MiscGraphLine {
    pub fn new() -> Self {
        MiscGraphLine {
            x1: Cell::new(0),
            y1: Cell::new(0),
            x2: Cell::new(0),
            y2: Cell::new(0),
            color: Cell::new(0),
            thickness: Cell::new(1),
        }
    }
}

impl Default for MiscGraphLine {
    fn default() -> Self {
        Self::new()
    }
}

impl DynamicGraphObject for MiscGraphLine {
    /// `MiscGraphLine::DrawSelf`: Lock(0x8004), graph `DrawLine`, Unlock.
    fn draw_self(&self, graph: &dyn GraphInterface, buf: &Rc<dyn BufferInterface>) {
        if !buf.lock(lock::LINE) {
            return;
        }
        graph.draw_line(
            buf,
            self.x1.get(),
            self.y1.get(),
            self.x2.get(),
            self.y2.get(),
            self.color.get(),
            self.thickness.get(),
        );
        buf.unlock(lock::LINE);
    }
}

/// `MiscGraphArrow` (`AddMiscGraphArrow`, 48 bytes). `DrawSelf` draws only the
/// shaft; the arrow-head fields are stored but not drawn.
pub struct MiscGraphArrow {
    pub x1: Cell<i32>,
    pub y1: Cell<i32>,
    pub x2: Cell<i32>,
    pub y2: Cell<i32>,
    /// Defaults to 0.
    pub color: Cell<u32>,
    /// Defaults to 1.
    pub thickness: Cell<u32>,
    /// Defaults to true.
    pub head_at_start: Cell<bool>,
    /// Defaults to false.
    pub head_at_end: Cell<bool>,
    /// Defaults to 8.
    pub head_length: Cell<i32>,
    /// Defaults to 0x3F490FF9, which is 0.785398 rad.
    pub head_angle: Cell<f32>,
}

/// Sets the default arrow head length and angle in one 64-bit write.
pub const MISC_ARROW_HEAD_LENGTH: i32 = 8;
pub const MISC_ARROW_HEAD_ANGLE: f32 = f32::from_bits(0x3F49_0FF9);

impl MiscGraphArrow {
    pub fn new() -> Self {
        MiscGraphArrow {
            x1: Cell::new(0),
            y1: Cell::new(0),
            x2: Cell::new(0),
            y2: Cell::new(0),
            color: Cell::new(0),
            thickness: Cell::new(1),
            head_at_start: Cell::new(true),
            head_at_end: Cell::new(false),
            head_length: Cell::new(MISC_ARROW_HEAD_LENGTH),
            head_angle: Cell::new(MISC_ARROW_HEAD_ANGLE),
        }
    }
}

impl Default for MiscGraphArrow {
    fn default() -> Self {
        Self::new()
    }
}

impl DynamicGraphObject for MiscGraphArrow {
    /// `MiscGraphArrow::DrawSelf`: Lock(0x8004), graph `DrawLine`; then, with a
    /// head and a zero-length shaft, x2 becomes x1 + 1 (after drawing); Unlock.
    fn draw_self(&self, graph: &dyn GraphInterface, buf: &Rc<dyn BufferInterface>) {
        if !buf.lock(lock::LINE) {
            return;
        }
        graph.draw_line(
            buf,
            self.x1.get(),
            self.y1.get(),
            self.x2.get(),
            self.y2.get(),
            self.color.get(),
            self.thickness.get(),
        );
        if (self.head_at_start.get() || self.head_at_end.get())
            && self.x1.get() == self.x2.get()
            && self.y1.get() == self.y2.get()
        {
            self.x2.set(self.x1.get().wrapping_add(1));
        }
        buf.unlock(lock::LINE);
    }
}

/// `MiscGraphRect` (`AddMiscGraphRect`, 48 bytes).
pub struct MiscGraphRect {
    /// Taken from the caller; zero here.
    pub rect: Cell<Rect>,
    /// Defaults to true.
    pub outline: Cell<bool>,
    /// Defaults to 1.
    pub thickness: Cell<u32>,
    /// Defaults to 0.
    pub outline_color: Cell<u32>,
    /// Defaults to false.
    pub fill: Cell<bool>,
    /// Defaults to 0xFFFFFFFF.
    pub fill_color: Cell<u32>,
}

impl MiscGraphRect {
    pub fn new() -> Self {
        MiscGraphRect {
            rect: Cell::new(Rect::new(0, 0, 0, 0)),
            outline: Cell::new(true),
            thickness: Cell::new(1),
            outline_color: Cell::new(0),
            fill: Cell::new(false),
            fill_color: Cell::new(0xFFFF_FFFF),
        }
    }
}

impl Default for MiscGraphRect {
    fn default() -> Self {
        Self::new()
    }
}

impl DynamicGraphObject for MiscGraphRect {
    /// `MiscGraphRect::DrawSelf`: fill (0x8001, buffer Fill(color, clip)), then
    /// outline (0x8008, DrawRectangleOutline(colour, thickness)).
    fn draw_self(&self, _graph: &dyn GraphInterface, buf: &Rc<dyn BufferInterface>) {
        let r = self.rect.get();
        if self.fill.get() && buf.lock(lock::FILL) {
            buf.fill_all(self.fill_color.get(), Some(&r));
            buf.unlock(lock::FILL);
        }
        if !self.outline.get() {
            return;
        }
        if !buf.lock(lock::OUTLINE) {
            return;
        }
        rzdraw::draw_rectangle_outline(buf.as_ref(), &r, self.outline_color.get(), self.thickness.get());
        buf.unlock(lock::OUTLINE);
    }
}

/// `MiscGraphTextInfo` (`AddMiscGraphTextInfo`, 112 bytes).
pub struct MiscGraphTextInfo {
    /// A string holding the text.
    pub text: RefCell<String>,
    /// Taken from the caller; zero here.
    pub rect: Cell<Rect>,
    /// Defaults to 0.
    pub align: Cell<i32>,
    /// Defaults to false.
    pub outline: Cell<bool>,
    /// Defaults to 0.
    pub outline_color: Cell<u32>,
    /// Defaults to false.
    pub fill: Cell<bool>,
    /// Defaults to 0xFFFFFFFF.
    pub fill_color: Cell<u32>,
    /// Optional font handle.
    pub font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// Defaults to [`COLOR_UNSET`].
    pub font_color: Cell<u32>,
}

impl MiscGraphTextInfo {
    pub fn new() -> Self {
        MiscGraphTextInfo {
            text: RefCell::new(String::new()),
            rect: Cell::new(Rect::new(0, 0, 0, 0)),
            align: Cell::new(0),
            outline: Cell::new(false),
            outline_color: Cell::new(0),
            fill: Cell::new(false),
            fill_color: Cell::new(0xFFFF_FFFF),
            font: RefCell::new(None),
            font_color: Cell::new(COLOR_UNSET),
        }
    }

    /// Acquires "arial" 12 (else "helvetica" 12) when no font
    /// is set; true when it has a font.
    pub fn init(&self) -> bool {
        if self.font.borrow().is_some() {
            return true;
        }
        if fo().is_none() {
            return false;
        }
        let f = acquire_default_font(FONT_ARIAL, FONT_HELVETICA, MISC_TEXT_FONT_SIZE);
        *self.font.borrow_mut() = f;
        self.font.borrow().is_some()
    }

    /// Sets the font and colour. The original tests the stored
    /// colour instead of the argument: the colour is only replaced when the
    /// stored one is not [`COLOR_UNSET`] (so never from the default).
    pub fn set_font(&self, font: Option<Rc<dyn FontInterface>>, color: u32) {
        base::store_font(&self.font, font);
        if self.font_color.get() == COLOR_UNSET {
            return;
        }
        self.font_color.set(color);
    }
}

impl Default for MiscGraphTextInfo {
    fn default() -> Self {
        Self::new()
    }
}

impl DynamicGraphObject for MiscGraphTextInfo {
    /// `MiscGraphTextInfo::DrawSelf`: fill (0x8001), outline (0x8008,
    /// thickness 1), then the text with `DrawTextParagraph` (unlocked).
    fn draw_self(&self, _graph: &dyn GraphInterface, buf: &Rc<dyn BufferInterface>) {
        let r = self.rect.get();
        if self.fill.get() && buf.lock(lock::FILL) {
            buf.fill_all(self.fill_color.get(), Some(&r));
            buf.unlock(lock::FILL);
        }
        if self.outline.get() && buf.lock(lock::OUTLINE) {
            rzdraw::draw_rectangle_outline(buf.as_ref(), &r, self.outline_color.get(), 1);
            buf.unlock(lock::OUTLINE);
        }
        let font = self.font.borrow().clone();
        let Some(font) = font else { return };
        let text = self.text.borrow().clone();
        font.draw_text_paragraph(
            buf,
            &r,
            text.as_bytes(),
            self.align.get(),
            text_color(self.font_color.get()),
            TEXT_DEFAULT,
            None,
            None,
        );
    }
}

/// `MiscGraphPicture` (`AddMiscGraphPicture`, 40 bytes).
pub struct MiscGraphPicture {
    /// Holds the picture.
    pub buffer: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Top-left corner.
    pub x: Cell<i32>,
    pub y: Cell<i32>,
    /// Relative to the graph area (false)
    pub relative_to_graph_area: Cell<bool>,
}

impl MiscGraphPicture {
    pub fn new() -> Self {
        MiscGraphPicture {
            buffer: RefCell::new(None),
            x: Cell::new(0),
            y: Cell::new(0),
            relative_to_graph_area: Cell::new(false),
        }
    }

    /// Always returns true.
    pub fn init(&self) -> bool {
        true
    }

    pub fn set_buffer(&self, b: Option<Rc<dyn BufferInterface>>) {
        *self.buffer.borrow_mut() = b;
    }
}

impl Default for MiscGraphPicture {
    fn default() -> Self {
        Self::new()
    }
}

impl DynamicGraphObject for MiscGraphPicture {
    /// `MiscGraphPicture::DrawSelf`: the buffer's area blitted at (x, y)
    /// (moved by the graph area's top-left when relative), Lock(0x8010),
    /// graph Blt. The original does not check for a missing buffer (it would
    /// call through null); nothing is drawn then.
    fn draw_self(&self, graph: &dyn GraphInterface, buf: &Rc<dyn BufferInterface>) {
        let pic = self.buffer.borrow().clone();
        let Some(pic) = pic else { return };
        let src = pic.get_buffer_area();
        let (x, y) = (self.x.get(), self.y.get());
        let mut dst = Rect::new(
            x,
            y,
            src.right.wrapping_add(x).wrapping_sub(src.left),
            src.bottom.wrapping_add(y).wrapping_sub(src.top),
        );
        if self.relative_to_graph_area.get() {
            let a = graph.get_graph_area();
            dst = Rect::new(
                dst.left.wrapping_add(a.left),
                dst.top.wrapping_add(a.top),
                dst.right.wrapping_add(a.left),
                dst.bottom.wrapping_add(a.top),
            );
        }
        if !buf.lock(lock::BLT) {
            return;
        }
        graph.blt(&pic, buf, &src, &dst);
        buf.unlock(lock::BLT);
    }
}

/// WinCOMDirector registers no graph class (game code creates graphs with
/// `new`): nothing to add.
pub fn register() {}
