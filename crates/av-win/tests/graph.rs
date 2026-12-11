//! Checks the graph and its chart windows: constructor defaults, the interface lookup, automatic axis ranges, value/pixel mapping, tick placement, the bar hit test, and the buffer and font call sequence of `CompleteRedraw`. The expected numbers are worked out in the comments below.

use framework::cast::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::controls::graph::bar::{self, BarGraphInterface, WinBarGraph};
use av_win::controls::graph::line::{self, LineGraphInterface, LineGraphSeriesInfo, WinLineGraph};
use av_win::controls::graph::pie::{self, PieGraphInterface, WinPieGraph};
use av_win::controls::graph::rzdraw::{self, DrawSupport};
use av_win::controls::graph::scatter::{self, Point2F, ScatterGraphInterface, WinScatterGraph};
use av_win::controls::graph::{self, DynamicGraphObject, GraphInterface, WinGraph};
use av_win::draw::{BufferInterface, FontInterface, FontSysInterface};
use av_win::message::{Message, msg};
use av_win::testing::{self, MemBuffer};
use av_win::types::{Point, Rect};
use av_win::win::{WinInterface, WinRef};
use av_win::{ids, services};

type Log = Rc<RefCell<Vec<String>>>;

fn new_log() -> Log {
    Rc::new(RefCell::new(Vec::new()))
}

fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

fn r(l: i32, t: i32, rr: i32, b: i32) -> Rect {
    Rect::new(l, t, rr, b)
}

fn rect_str(x: &Rect) -> String {
    format!("{},{},{},{}", x.left, x.top, x.right, x.bottom)
}

/// A BufferInterface over a `MemBuffer` that records every drawing call.
struct LogBuffer {
    inner: Rc<MemBuffer>,
    log: Log,
    bytes_per_pixel: Cell<u32>,
}

impl LogBuffer {
    fn new(w: u32, h: u32, log: &Log) -> Rc<LogBuffer> {
        Rc::new(LogBuffer { inner: MemBuffer::new(w, h), log: log.clone(), bytes_per_pixel: Cell::new(4) })
    }
    fn rec(&self, s: String) {
        self.log.borrow_mut().push(s);
    }
}

impl BufferInterface for LogBuffer {
    fn init(&self, width: u32, height: u32, color_type: u32) -> bool {
        self.rec(format!("Init({width},{height},{color_type})"));
        self.inner.init(width, height, color_type)
    }
    framework::delegate! { to self.inner;
        fn shutdown(&self) -> bool;
        fn uninitialize(&self) -> bool;
    }
    fn lock(&self, flags: u32) -> bool {
        self.rec(format!("Lock({flags:#x})"));
        self.inner.lock(flags)
    }
    fn unlock(&self, flags: u32) -> bool {
        self.rec(format!("Unlock({flags:#x})"));
        self.inner.unlock(flags)
    }
    framework::delegate! { to self.inner;
        fn is_locked(&self) -> bool;
        fn width(&self) -> u32;
        fn height(&self) -> u32;
        fn get_buffer_area(&self) -> Rect;
        fn get_color_type(&self) -> u32;
    }
    fn get_bits_per_pixel(&self) -> u32 {
        self.bytes_per_pixel.get() * 8
    }
    fn get_bytes_per_pixel(&self) -> u32 {
        self.bytes_per_pixel.get()
    }
    fn fill(&self, color: u32, rect: &Rect, clip: Option<&Rect>) -> bool {
        self.rec(format!("Fill({color:#x},{})", rect_str(rect)));
        self.inner.fill(color, rect, clip)
    }
    fn fill_all(&self, color: u32, clip: Option<&Rect>) -> bool {
        self.rec(format!("FillAll({color:#x},{})", clip.map(rect_str).unwrap_or_default()));
        self.inner.fill_all(color, clip)
    }
    framework::delegate! { to self.inner;
        fn get_pixel(&self, x: u32, y: u32) -> u32;
        fn set_pixel(&self, x: u32, y: u32, value: u32);
    }
    fn set_transparency(&self, color: u32) {
        self.rec(format!("SetTransparency({color:#x})"));
        self.inner.set_transparency(color);
    }
    framework::delegate! { to self.inner;
        fn get_transparency(&self) -> bool;
        fn is_pixel_transparent(&self, x: u32, y: u32) -> bool;
        fn get_transparent_color(&self) -> Option<u32>;
        fn remove_transparency(&self);
    }
    fn draw_line(&self, x1: i32, y1: i32, x2: i32, y2: i32, color: u32, thickness: u32) -> bool {
        self.rec(format!("DrawLine({x1},{y1},{x2},{y2},{color:#x},{thickness})"));
        self.inner.draw_line(x1, y1, x2, y2, color, thickness)
    }
    fn blt(&self, src: &dyn BufferInterface, src_rect: &Rect, dst_rect: &Rect, clip: Option<&Rect>) -> bool {
        self.rec(format!("Blt({} -> {})", rect_str(src_rect), rect_str(dst_rect)));
        self.inner.blt(src, src_rect, dst_rect, clip)
    }
    framework::delegate! { to self.inner;
        fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> u32;
        fn convert_native_value_to_rgb(&self, value: u32) -> (u8, u8, u8);
        fn convert_rgba_value_to_native(&self, r: u8, g: u8, b: u8, a: u8) -> u32;
        fn convert_native_value_to_rgba(&self, value: u32) -> (u8, u8, u8, u8);
    }
    fn is_ready(&self) -> bool {
        true
    }
}

/// A fixed-metric font (6 x 10 pixels per character) that records its
/// drawing calls in the shared log, tagged with name and size.
struct LogFont {
    tag: String,
    size: Cell<u32>,
    color: Cell<u32>,
    log: Log,
}

impl LogFont {
    fn new(name: &str, size: u32, log: &Log) -> Rc<LogFont> {
        Rc::new(LogFont {
            tag: format!("{name}{size}"),
            size: Cell::new(size),
            color: Cell::new(0xFFFF_FFFF),
            log: log.clone(),
        })
    }
    fn rec(&self, s: String) {
        self.log.borrow_mut().push(s);
    }
}

impl FontInterface for LogFont {
    fn get_name(&self) -> String {
        self.tag.clone()
    }
    fn get_style(&self) -> u32 {
        0
    }
    fn get_style_bit(&self, _bit: i32) -> bool {
        false
    }
    fn set_style(&self, _bit: i32, _on: bool) {}
    fn get_size(&self) -> u32 {
        self.size.get()
    }
    fn set_size(&self, size: u32) {
        self.size.set(size);
    }
    fn get_font_color(&self) -> u32 {
        self.color.get()
    }
    fn get_font_background_color(&self) -> u32 {
        0
    }
    fn set_font_color(&self, fg: u32, bg: u32) {
        self.rec(format!("SetFontColor[{}]({fg:#x},{bg:#x})", self.tag));
        self.color.set(fg);
    }
    fn get_antialiasing(&self) -> i32 {
        0
    }
    fn set_antialiasing(&self, _mode: i32) {}
    fn get_code_page(&self) -> i32 {
        1252
    }
    fn get_line_height(&self) -> i32 {
        10
    }
    fn char_width(&self, _text: &[u8]) -> i32 {
        6
    }
    fn char_height(&self, _text: &[u8]) -> i32 {
        10
    }
    fn get_size_above_baseline(&self) -> i32 {
        8
    }
    fn get_size_below_baseline(&self) -> i32 {
        2
    }
    fn get_advance_width(&self, _text: &[u8]) -> i32 {
        6
    }
    fn calculate_words_to_fit_in_width(&self, text: &[u8], width: u32, out_width: &mut u32, _mode: u32) -> u32 {
        let n = (width / 6).min(text.len().trunc::<u32>());
        *out_width = n * 6;
        n
    }
    fn calculate_chars_to_fit_in_width(&self, text: &[u8], width: u32, out_width: &mut u32) -> u32 {
        self.calculate_words_to_fit_in_width(text, width, out_width, 0)
    }
    fn calculate_number_of_lines(&self, _text: &[u8], _width: u32) -> u32 {
        1
    }
    fn calculate_width_of_lines(&self, text: &[u8], _width: u32) -> u32 {
        text.len().trunc::<u32>() * 6
    }
    fn calculate_text_area(&self, text: &[u8], rect: &mut Rect, _a: bool, _b: bool) -> bool {
        rect.right = rect.left + text.len().trunc::<i32>() * 6;
        rect.bottom = rect.top + 10;
        true
    }
    fn calculate_text_area_ex(&self, text: &[u8], rect: &mut Rect, _a: i32, _b: i32, _c: i32) -> bool {
        self.calculate_text_area(text, rect, false, false)
    }
    fn text_area(&self, text: &[u8], rect: &mut Rect) -> bool {
        self.calculate_text_area(text, rect, false, false)
    }
    fn get_string_width(&self, text: &[u8]) -> i32 {
        text.len().trunc::<i32>() * 6
    }
    fn get_string_visible_width(&self, text: &[u8], out: &mut u32) -> i32 {
        let n = text.iter().rposition(|&c| c != b' ').map_or(0, |p| p + 1);
        *out = n.trunc::<u32>();
        n.trunc::<i32>() * 6
    }
    fn format_for_ellipsis(&self, out: &mut Vec<u8>, input: &[u8], _rect: &Rect, _flag: bool) -> bool {
        out.clear();
        out.extend_from_slice(input);
        false
    }
    fn draw_text_line(
        &self,
        _target: &Rc<dyn BufferInterface>,
        x: i32,
        y: i32,
        text: &[u8],
        color: u32,
        flags: u32,
        _clip: Option<&Rect>,
        _out_end: Option<&mut Point>,
    ) -> bool {
        self.rec(format!(
            "TextLine[{}]({x},{y},\"{}\",{color:#x},{flags:#x})",
            self.tag,
            String::from_utf8_lossy(text)
        ));
        true
    }
    fn draw_text_paragraph(
        &self,
        _target: &Rc<dyn BufferInterface>,
        rect: &Rect,
        text: &[u8],
        align: i32,
        color: u32,
        flags: u32,
        _clip: Option<&Rect>,
        _out_end: Option<&mut Point>,
    ) -> bool {
        self.rec(format!(
            "Text[{}]({},\"{}\",{align},{color:#x},{flags:#x})",
            self.tag,
            rect_str(rect),
            String::from_utf8_lossy(text)
        ));
        true
    }
    fn lock_surface_for_font_use(&self, _target: &Rc<dyn BufferInterface>) -> bool {
        self.rec(format!("LockSurface[{}]", self.tag));
        true
    }
    fn unlock_surface_for_font_use(&self, _target: &Rc<dyn BufferInterface>) -> bool {
        self.rec(format!("UnlockSurface[{}]", self.tag));
        true
    }
}

/// `FO()` for the tests: acquisitions go to their own log; only the listed
/// names exist.
struct TestFontSys {
    draw_log: Log,
    acquired: Log,
    available: Vec<&'static str>,
}

impl FontSysInterface for TestFontSys {
    fn font_acquire(
        &self,
        name: &str,
        a: i32,
        size: u32,
        code_page: i32,
        allow_fallback: bool,
    ) -> Option<Rc<dyn FontInterface>> {
        self.acquired.borrow_mut().push(format!("FontAcquire({name},{a},{size},{code_page},{allow_fallback})"));
        if self.available.contains(&name) {
            Some(LogFont::new(name, size, &self.draw_log) as Rc<dyn FontInterface>)
        } else {
            None
        }
    }
    fn font_acquire_by_id(
        &self,
        _id: i32,
        _size: u32,
        _a: i32,
        _style: u32,
        _flag: bool,
    ) -> Option<Rc<dyn FontInterface>> {
        None
    }
    fn font_release(&self, _font: &Rc<dyn FontInterface>) -> bool {
        true
    }
}

fn install_fonts(draw_log: &Log, available: Vec<&'static str>) -> Log {
    let acquired = new_log();
    services::set_font_sys(Some(Rc::new(TestFontSys {
        draw_log: draw_log.clone(),
        acquired: acquired.clone(),
        available,
    })));
    acquired
}

/// Records the Graphic routines (`FillEllipse`, `DrawFloodFill`, …).
struct RecDraw {
    log: Log,
}

impl DrawSupport for RecDraw {
    fn fill_ellipse(&self, _buf: &Rc<dyn BufferInterface>, l: i32, t: i32, r: i32, b: i32, color: u32) -> bool {
        self.log.borrow_mut().push(format!("FillEllipse({l},{t},{r},{b},{color:#x})"));
        true
    }
    fn flood_fill(&self, _buf: &Rc<dyn BufferInterface>, x: i32, y: i32, color: u32) -> bool {
        self.log.borrow_mut().push(format!("FloodFill({x},{y},{color:#x})"));
        true
    }
    fn draw_circle(
        &self,
        _buf: &Rc<dyn BufferInterface>,
        l: i32,
        t: i32,
        r: i32,
        b: i32,
        color: u32,
        thickness: u32,
    ) -> bool {
        self.log.borrow_mut().push(format!("DrawCircle({l},{t},{r},{b},{color:#x},{thickness})"));
        true
    }
    fn blt_tiled(
        &self,
        _dst: &Rc<dyn BufferInterface>,
        _src: &Rc<dyn BufferInterface>,
        src_rect: &Rect,
        dst_rect: &Rect,
        ox: i32,
        oy: i32,
        _clip: Option<&Rect>,
    ) -> bool {
        self.log.borrow_mut().push(format!("BltTiled({} -> {},{ox},{oy})", rect_str(src_rect), rect_str(dst_rect)));
        true
    }
}

/// The test environment: clears the thread-local services before the
/// thread exits (the registry holds the manager, whose windows reach the
/// registry again while they are dropped; the other test files do the same).
struct Env(Rc<av_win::WindowManager>);

impl Drop for Env {
    fn drop(&mut self) {
        rzdraw::set_rz_draw_support(None);
        services::clear_all();
    }
}

impl std::ops::Deref for Env {
    type Target = av_win::WindowManager;
    fn deref(&self) -> &av_win::WindowManager {
        &self.0
    }
}

fn setup() -> Env {
    let (wm, _gs) = testing::setup(640, 480);
    rzdraw::set_rz_draw_support(None);
    Env(wm)
}

fn as_buf(b: &Rc<LogBuffer>) -> Rc<dyn BufferInterface> {
    b.clone()
}

/// Every field set by the graph constructor.
#[test]
fn base_constructor_defaults() {
    let _wm = setup();
    let g = WinGraph::new();
    let auto = r(i32::MAX, i32::MAX, i32::MAX, i32::MAX);
    assert_eq!(g.field_158.get(), 1); // movups {1, MAX, MAX, MAX} at +0x158
    assert_eq!(g.graph_area.get(), auto);
    assert!(!g.fonts_loaded.get());
    assert_eq!(*g.title.borrow(), "");
    assert_eq!(g.title_rect.get(), auto);
    assert!(g.title_font.borrow().is_none());
    assert_eq!(g.title_color.get(), 0x8000_0000); // movabsq $0x2080000000 → +0x1B0
    assert_eq!(g.title_height.get(), 32); //          … and 0x20 at +0x1B4
    assert_eq!(g.title_align.get(), 1); // movabsq $-0xffffffff → +0x1B8 = 1, +0x1BC = -1
    assert_eq!(g.background_fill_color.get(), 0xFFFF_FFFF);
    assert!(g.background_fill.get() && g.background_outline.get()); // movw $0x101 at +0x1C0
    assert_eq!(g.background_outline_color.get(), 0);
    assert!(!g.graph_area_fill.get());
    assert_eq!(g.graph_area_fill_color.get(), 0x1234_5678);
    assert!(g.graph_area_outline.get());
    assert_eq!(g.graph_area_outline_color.get(), 0);
    assert!(g.background_pattern.borrow().is_none() && g.graph_background_pattern.borrow().is_none());
    assert!(!g.draw_axes.get());
    for i in 0..2 {
        assert!(g.major_tick_usage[i].get());
        assert!(!g.minor_tick_usage[i].get());
        assert!(g.major_tick_grid[i].get());
        assert!(!g.minor_tick_grid[i].get());
        assert_eq!(g.axis_min[i].get().to_bits(), 0x0080_0000);
        assert_eq!(g.axis_max[i].get().to_bits(), 0x0080_0000);
        assert_eq!(g.major_tick_spacing[i].get().to_bits(), 0x0080_0000);
        assert_eq!(g.minor_tick_spacing[i].get().to_bits(), 0x0080_0000);
        assert_eq!(g.tick_decimal_places[i].get(), 0x80);
        assert_eq!(g.major_tick_length[i].get(), 4);
        assert_eq!(g.minor_tick_length[i].get(), 2);
        assert_eq!(g.axis_zero_position[i].get(), i32::MAX);
        assert_eq!(g.axis_label_rect[i].get(), auto);
        assert_eq!(g.axis_label_color[i].get(), 0x8000_0000);
        assert_eq!(g.axis_tick_color[i].get(), 0x8000_0000);
        assert_eq!(g.axis_label_rotation[i].get(), 0);
    }
    // No x tick text, y tick text.
    assert!(!g.tick_text_drawing[0].get());
    assert!(g.tick_text_drawing[1].get());
    assert_eq!((g.tick_text_align[0].get(), g.tick_text_align[1].get()), (1, 2));
    assert_eq!((g.axis_label_align[0].get(), g.axis_label_align[1].get()), (1, 0));
    assert_eq!(g.axis_line_color.get(), 0);
    assert_eq!(g.tick_color.get(), 0);
    // GS()->ConvertRGBValueToNative(255, 0, 255) (test graphic system: packed RGB).
    assert_eq!(g.transparent_color.get(), 0xFF00FF);
    assert!(g.hit_test_result_data.borrow().is_none());
    assert_eq!(g.hit_test_result_size.get(), 0);
    assert!(g.dynamic_objects.borrow().is_empty());
    assert_eq!(graph::AUTO_VALUE, f32::MIN_POSITIVE);
}

/// The constructors of the derived graph types.
#[test]
fn derived_constructor_defaults() {
    let _wm = setup();
    let lg = WinLineGraph::new();
    let g = &lg.graph;
    assert_eq!((g.major_tick_usage[0].get(), g.major_tick_usage[1].get()), (false, true));
    assert_eq!((g.major_tick_grid[0].get(), g.major_tick_grid[1].get()), (false, true));
    assert_eq!(lg.orientation.get(), 0);
    assert!(lg.data.borrow().is_empty() && lg.series_info.borrow().is_empty() && lg.category_names.borrow().is_empty());
    assert!(lg.symbol_font.borrow().is_none());
    assert_eq!(lg.symbol_font_color.get(), 0x8000_0000);

    let bg = WinBarGraph::new();
    let g = &bg.graph;
    assert_eq!((g.major_tick_usage[0].get(), g.major_tick_usage[1].get()), (false, true));
    assert_eq!((g.major_tick_grid[0].get(), g.major_tick_grid[1].get()), (false, true));
    assert_eq!((g.tick_text_drawing[0].get(), g.tick_text_drawing[1].get()), (true, true));
    assert_eq!((bg.bar_graph_type.get(), bg.orientation.get()), (0, 0));
    assert_eq!((bg.bar_width.get(), bg.bar_spacing.get(), bg.bar_width_percentage.get()), (1.0, 1.0, 0.75));

    let sg = WinScatterGraph::new();
    let g = &sg.graph;
    assert_eq!((g.tick_text_drawing[0].get(), g.tick_text_drawing[1].get()), (true, true)); // movw $0x101
    assert!(sg.same_axis_range.get());
    assert_eq!(sg.symbol_font_color.get(), 0x8000_0000);

    let pg = WinPieGraph::new();
    let g = &pg.graph;
    assert!(!g.draw_axes.get());
    for i in 0..2 {
        assert!(!g.major_tick_usage[i].get() && !g.minor_tick_usage[i].get());
        assert!(!g.major_tick_grid[i].get() && !g.minor_tick_grid[i].get());
        assert!(!g.tick_text_drawing[i].get());
    }
    assert_eq!(pg.view_type.get(), 0);
    assert!(pg.draw_percentages.get()); // movb $1 at +0x32C
    assert_eq!(pg.percent_decimal_places.get(), 0);
    assert_eq!(pg.min_percentage_to_display.get(), 0.0);
    assert_eq!(pg.percent_font_color.get(), 0x8000_0000);
    assert_eq!(pg.disk_rect.get(), r(i32::MAX, i32::MAX, i32::MIN, i32::MIN));
    assert_eq!(pg.mask_rect.get(), r(0, 0, 0, 0));
    assert_eq!(pg.depth.get(), 0);

    // The default series infos (vector(n) constructors / InsertSeries).
    assert_eq!(
        LineGraphSeriesInfo::default(),
        LineGraphSeriesInfo {
            use_symbol: true,
            symbol_char: b'A',
            symbol_size: 12,
            draw_line: true,
            color: 0,
            line_thickness: 1,
            name: String::new()
        }
    );
    let b = bar::BarGraphSeriesInfo::default();
    assert!(b.use_outline && b.use_fill && b.outline_color == 0 && b.fill_color == 0xFFFF_FFFF && b.pattern.is_none());
    let s = scatter::ScatterGraphSeriesInfo::default();
    assert_eq!((s.symbol_char, s.symbol_size, s.color), (b'A', 12, 0));
    let p = pie::PieGraphSeriesInfo::default();
    assert_eq!((p.color, p.text_color), (0, 0x8000_0000));
}

/// The interface lookup of every class (cmpl immediates 0x2CF2351, 0x12CF2351, …).
#[test]
fn query_interface_iids() {
    let _wm = setup();
    assert_eq!(graph::IID_IGZGRAPH, 47129425);
    assert_eq!(graph::IID_IGZLINEGRAPH, 315564881);
    assert_eq!(graph::IID_IGZBARGRAPH, 584000337);
    assert_eq!(graph::IID_IGZSCATTERGRAPH, 852435793);
    assert_eq!(graph::IID_IGZPIEGRAPH, 1120871249);
    let wins: Vec<(WinRef, u32)> = vec![
        (WinGraph::new(), 0),
        (WinLineGraph::new(), graph::IID_IGZLINEGRAPH),
        (WinBarGraph::new(), graph::IID_IGZBARGRAPH),
        (WinScatterGraph::new(), graph::IID_IGZSCATTERGRAPH),
        (WinPieGraph::new(), graph::IID_IGZPIEGRAPH),
    ];
    let all = [graph::IID_IGZLINEGRAPH, graph::IID_IGZBARGRAPH, graph::IID_IGZSCATTERGRAPH, graph::IID_IGZPIEGRAPH];
    for (w, own) in &wins {
        assert!(w.query_interface(graph::IID_IGZGRAPH));
        assert!(w.query_interface(ids::IID_IGZWIN));
        assert!(w.query_interface(ids::IID_IGZUNKNOWN));
        for iid in all {
            assert_eq!(w.query_interface(iid), iid == *own);
        }
        // The GraphInterface interface resolves to the same window.
        let gi = graph::query_graph(&**w).expect("cIGZGraph");
        assert_eq!(gi.win().handle(), w.win().handle());
        assert!(graph::as_graph(&**w).is_some());
    }
    assert!(line::query_line_graph(&*wins[1].0).is_some());
    assert!(bar::query_bar_graph(&*wins[2].0).is_some());
    assert!(scatter::query_scatter_graph(&*wins[3].0).is_some());
    assert!(pie::query_pie_graph(&*wins[4].0).is_some());
    assert!(line::query_line_graph(&*wins[2].0).is_none());
    // AsGraph / AsWin.
    let lg = line::as_line_graph(&*wins[1].0).unwrap();
    assert_eq!(lg.as_igz_graph().unwrap().win().handle(), wins[1].0.win().handle());
    assert_eq!(lg.as_igz_win().unwrap().win().handle(), wins[1].0.win().handle());
}

/// The per-axis setters (byte stores via setne/sete, the clamp of
/// `SetMajorTickDecimalPlaces`, the font setters' `INT_MIN` colour).
#[test]
fn setters() {
    let _wm = setup();
    let g = WinGraph::new();
    g.set_major_tick_usage(0, 2); // != 0
    assert!(g.major_tick_usage[0].get());
    g.set_minor_tick_usage(0, 2); // == 1 only
    assert!(!g.minor_tick_usage[0].get());
    g.set_minor_tick_usage(0, 1);
    assert!(g.minor_tick_usage[0].get());
    g.set_minor_tick_grid_usage(1, 3);
    assert!(!g.minor_tick_grid[1].get());
    g.set_major_tick_grid_usage(1, 0);
    assert!(!g.major_tick_grid[1].get());
    g.set_axis_tick_text_drawing(0, 5);
    assert!(g.tick_text_drawing[0].get());
    for (v, want) in [(-3, 0u8), (0, 0), (4, 4), (9, 9), (12, 9)] {
        g.set_major_tick_decimal_places(1, v);
        assert_eq!(g.tick_decimal_places[1].get(), want);
    }
    // Axis 2 is outside the arrays: ignored.
    g.set_axis_min_value(2, 5.0);
    g.set_axis_label_position(0, &r(1, 2, 3, 4));
    g.set_axis_label(0, "x", false);
    assert_eq!(g.axis_label_rect[0].get(), r(1, 2, 3, 4));
    g.set_axis_label(0, "x", true);
    assert_eq!(g.axis_label_rect[0].get(), r(i32::MAX, 2, 3, 4));
    g.set_title_position(&r(5, 6, 7, 8));
    g.set_title("t", true);
    assert_eq!(g.title_rect.get(), r(i32::MAX, 6, 7, 8));
    let log = new_log();
    let f: Rc<dyn FontInterface> = LogFont::new("f", 10, &log);
    g.set_title_font(Some(f.clone()), 0x123);
    assert_eq!(g.title_color.get(), 0x123);
    g.set_title_font(Some(f.clone()), graph::COLOR_UNSET);
    assert_eq!(g.title_color.get(), 0x123);
    g.set_axis_tick_font(1, Some(f.clone()), 0x456);
    assert_eq!(g.axis_tick_color[1].get(), 0x456);
    g.set_axis_label_font(0, None, graph::COLOR_UNSET);
    assert_eq!(g.axis_label_color[0].get(), 0x8000_0000);
    g.set_graph_area_outline_and_fill(false, true);
    assert!(!g.graph_area_outline.get() && g.graph_area_fill.get());
    // Maximum tick length for an axis.
    g.set_major_tick_length(0, 4);
    g.set_minor_tick_length(0, 7);
    assert_eq!(g.get_max_tick_length_for_axis(0), 7);
    g.set_minor_tick_usage(0, 0);
    g.set_major_tick_length(0, -3);
    assert_eq!(g.get_max_tick_length_for_axis(0), 0);
    g.set_major_tick_usage(0, 0);
    assert_eq!(g.get_max_tick_length_for_axis(0), 0);
}

/// Value/pixel conversions (`ValueToPixel`, `PixelToValue`, `ValueAmountToPixelAmount`, `PixelAmountToValueAmount`) and `CalculateAxisZeroPosition`.
#[test]
fn value_pixel_mapping() {
    let _wm = setup();
    let g = WinGraph::new();
    g.set_graph_area(&r(10, 20, 110, 120)); // 100 x 100
    g.set_axis_min_value(0, 0.0);
    g.set_axis_max_value(0, 50.0); // x scale = 50 / 100 = 0.5
    g.set_axis_min_value(1, 0.0);
    g.set_axis_max_value(1, 100.0); // y scale = 100 / 100 = 1
    g.calculate_axis_zero_position(0);
    g.calculate_axis_zero_position(1);
    // min == 0: x zero at the left edge, y zero at the bottom edge.
    assert_eq!(g.axis_zero_position[0].get(), 10);
    assert_eq!(g.axis_zero_position[1].get(), 120);
    // x: v / 0.5 + 10; y: 120 - v / 1.
    assert_eq!(g.value_to_pixel(0, 30.0, false), 70);
    assert_eq!(g.value_to_pixel(1, 25.0, false), 95);
    assert_eq!(g.value_to_pixel(1, 150.0, false), -30);
    assert_eq!(g.value_to_pixel(1, 150.0, true), 20); // clamped to the top
    assert_eq!(g.value_to_pixel(0, -40.0, true), 10);
    assert_eq!(g.value_to_pixel(0, 12.75, false), 35); // cvtt(25.5) + 10
    assert_eq!(g.value_to_pixel(2, 1.0, false), 0);
    assert_eq!(g.pixel_to_value(0, 70, false), 30.0);
    assert_eq!(g.pixel_to_value(1, 95, false), 25.0);
    assert_eq!(g.pixel_to_value(1, 0, true), 100.0); // 120 → clamped to max
    assert_eq!(g.pixel_to_value(1, 200, true), 0.0); // -80 → clamped to min
    assert_eq!(g.pixel_to_value(2, 5, true), 0.0);
    assert_eq!(g.value_amount_to_pixel_amount(1, 30.0), 30);
    assert_eq!(g.value_amount_to_pixel_amount(0, 7.0), 14);
    assert_eq!(g.value_amount_to_pixel_amount(2, 1.0), i32::MIN); // v / 0 → cvttss2si's 0x80000000
    assert_eq!(g.pixel_amount_to_value_amount(0, 10), 5.0);
    assert_eq!(g.pixel_amount_to_value_amount(2, 10), 0.0);
    assert_eq!(g.window_pixel_to_graph_pixel(0, 15), 5);
    assert_eq!(g.window_pixel_to_graph_pixel(1, 25), 5);
    assert_eq!(g.graph_pixel_to_window_pixel(1, 5), 25);
    assert_eq!(g.graph_pixel_to_window_pixel(3, 5), 0);
    // Both ends non-zero: x zero = right - pixels(max), y zero = top + pixels(max).
    g.set_axis_min_value(0, -25.0);
    g.set_axis_max_value(0, 75.0); // scale 1 → pixels(75) = 75 → 110 - 75
    g.set_axis_min_value(1, -50.0);
    g.set_axis_max_value(1, 50.0); // pixels(50) = 50 → 20 + 50
    g.calculate_axis_zero_position(0);
    g.calculate_axis_zero_position(1);
    assert_eq!(g.axis_zero_position[0].get(), 35);
    assert_eq!(g.axis_zero_position[1].get(), 70);
    assert_eq!(g.value_to_pixel(0, 0.0, false), 35);
    assert_eq!(g.value_to_pixel(1, -20.0, false), 90);
    // max == 0: x zero at the right edge, y zero at the top edge.
    g.set_axis_max_value(0, 0.0);
    g.set_axis_max_value(1, 0.0);
    g.calculate_axis_zero_position(0);
    g.calculate_axis_zero_position(1);
    assert_eq!((g.axis_zero_position[0].get(), g.axis_zero_position[1].get()), (110, 20));
}

/// Setting major and minor tick divisions via `SetMajorTickDivisions` and `SetMinorTickDivisions`.
#[test]
fn tick_divisions() {
    let _wm = setup();
    let g = WinGraph::new();
    g.set_graph_area(&r(0, 0, 100, 100));
    g.set_axis_min_value(1, 0.0);
    g.set_axis_max_value(1, 100.0);
    g.set_major_tick_divisions(1, 4, false);
    assert_eq!(g.major_tick_spacing[1].get(), 25.0);
    g.set_major_tick_divisions(1, 4, true); // 25 px > 3: back to 25
    assert_eq!(g.major_tick_spacing[1].get(), 25.0);
    g.set_major_tick_divisions(1, 64, false);
    assert_eq!(g.major_tick_spacing[1].get(), 1.5625);
    g.set_major_tick_divisions(1, 64, true); // cvtt(1.5625) = 1 px → 4 px → 4.0
    assert_eq!(g.major_tick_spacing[1].get(), 4.0);
    g.set_major_tick_spacing(1, 25.0);
    g.set_minor_tick_divisions(1, 5, true); // 5 px > 1: kept
    assert_eq!(g.minor_tick_spacing[1].get(), 5.0);
    g.set_minor_tick_usage(1, 1);
    g.set_minor_tick_divisions(1, 50, true); // 0.5 → 0 px → two pixels' worth = 2.0 ≤ 12.5
    assert_eq!(g.minor_tick_spacing[1].get(), 2.0);
    assert!(g.minor_tick_usage[1].get());
    g.set_major_tick_spacing(1, 3.0);
    g.set_minor_tick_divisions(1, 10, true); // 2.0 > 1.5: minors off
    assert_eq!(g.minor_tick_spacing[1].get(), 2.0);
    assert!(!g.minor_tick_usage[1].get());
    g.set_minor_tick_divisions(1, 10, false);
    assert_eq!(g.minor_tick_spacing[1].get(), 0.3);
}

/// `CommitDefaultValues` with the automatic ranges of a line graph: min = lowest / 0.9 when negative else 0, max = highest / 0.9 when positive else 0, max 1 when both came out 0; decimal places by range; the automatic graph area, title and label rects; spacings; zero positions.
#[test]
fn commit_default_values_line() {
    let _wm = setup();
    let lg = WinLineGraph::new();
    lg.set_area(0, 0, 200, 150);
    lg.set_series_count(1);
    lg.set_data_vec(&[1.0, 9.0], 0);
    lg.commit_default_values();
    let g = &lg.graph;
    // Highest 9 → 9 / 0.9 = 10 (both axes: the line graph ignores the axis).
    assert_eq!(g.axis_max[1].get(), 9.0f32 / 0.9f32);
    assert_eq!(g.axis_max[1].get(), 10.0);
    assert_eq!(g.axis_min[1].get(), 0.0);
    assert_eq!(g.axis_max[0].get(), 10.0);
    // Range 10: !(10 > 10) → 0 decimals.
    assert_eq!(g.tick_decimal_places[1].get(), 0);
    // Graph area: (16, 16, 184, 134); title automatic → top 32 + 4; x label
    // automatic → bottom 150 - 4 - 0 (no x major ticks) - 0 (no x tick text)
    // - 0; y label automatic → left 0 + (4 + 16 (tick text, no font)) + 4.
    assert_eq!(g.graph_area.get(), r(24, 36, 184, 146));
    assert_eq!(g.title_rect.get(), r(4, 4, 196, 36));
    // x label: centred at (184 - 24) / 2 + 24 = 104, empty → zero width, top 146.
    assert_eq!(g.axis_label_rect[0].get(), r(104, 146, 105, 146));
    // y label: right = 24 - 4 - 16 = 4, centred at (146 - 36) / 2 + 36 = 91.
    assert_eq!(g.axis_label_rect[1].get(), r(4, 91, 4, 92));
    assert_eq!(g.major_tick_spacing[1].get(), 10.0 * 0.125);
    assert_eq!(g.minor_tick_spacing[1].get(), 10.0 * 0.125 * 0.5);
    assert_eq!((g.axis_zero_position[0].get(), g.axis_zero_position[1].get()), (24, 146));

    // Negative data: min = -4 / 0.9, max = 2 / 0.9, range ≈ 6.7 → 1 decimal.
    let lg = WinLineGraph::new();
    lg.set_area(0, 0, 200, 150);
    lg.set_series_count(1);
    lg.set_data_vec(&[-4.0, 2.0], 0);
    lg.commit_default_values();
    assert_eq!(lg.graph.axis_min[1].get(), -4.0f32 / 0.9f32);
    assert_eq!(lg.graph.axis_max[1].get(), 2.0f32 / 0.9f32);
    assert_eq!(lg.graph.tick_decimal_places[1].get(), 1);

    // All zero: min = max = 0 → max = 1 (cmpneqss false → 1.0); range 1 → 1 decimal.
    let lg = WinLineGraph::new();
    lg.set_area(0, 0, 200, 150);
    lg.set_series_count(1);
    lg.set_data_vec(&[0.0, 0.0], 0);
    lg.commit_default_values();
    assert_eq!((lg.graph.axis_min[1].get(), lg.graph.axis_max[1].get()), (0.0, 1.0));
    assert_eq!(lg.graph.tick_decimal_places[1].get(), 1);

    // No data: highest -FLT_MAX → max 0, lowest FLT_MAX → min 0 → max 1.
    let lg = WinLineGraph::new();
    lg.set_area(0, 0, 200, 150);
    lg.commit_default_values();
    assert_eq!((lg.graph.axis_min[1].get(), lg.graph.axis_max[1].get()), (0.0, 1.0));
}

/// The decimal-place thresholds of `CommitDefaultValues` (10, 0.0001, 0.001,
/// 0.01, 0.1) with explicit ranges.
#[test]
fn commit_decimal_places() {
    let _wm = setup();
    for (max, want) in [(10.0f32, 0u8), (5.0, 1), (0.05, 2), (0.005, 3), (0.0005, 4), (0.00005, 5), (0.1, 1), (0.09, 2)]
    {
        let g = WinGraph::new();
        g.set_area(0, 0, 100, 100);
        g.set_axis_min_value(1, 0.0);
        g.set_axis_max_value(1, max);
        g.commit_default_values();
        assert_eq!(g.tick_decimal_places[1].get(), want, "range {max}");
    }
    // An explicit value is kept.
    let g = WinGraph::new();
    g.set_area(0, 0, 100, 100);
    g.set_major_tick_decimal_places(1, 3);
    g.commit_default_values();
    assert_eq!(g.tick_decimal_places[1].get(), 3);
    // WinGraph's own GetHighest/LowestAxisValue: 90 and 0 → max 100.
    assert_eq!(g.axis_max[1].get(), 90.0f32 / 0.9f32);
    assert_eq!(g.axis_min[1].get(), 0.0);
}

/// `DrawTicks`: y major ticks every 25 from the left edge minus the tick length to the right edge (grid), minor ticks every 12.5 from left - 2 to left; the last minor tick lands past max (100 + 12.5).
#[test]
fn draw_ticks_base() {
    let _wm = setup();
    let log = new_log();
    let g = WinGraph::new();
    g.set_graph_area(&r(10, 20, 110, 120));
    g.set_axis_min_value(1, 0.0);
    g.set_axis_max_value(1, 100.0);
    g.set_major_tick_spacing(1, 25.0);
    g.set_minor_tick_spacing(1, 12.5);
    g.set_minor_tick_usage(1, 1);
    g.set_major_tick_usage(0, 0);
    g.calculate_axis_zero_position(1);
    let buf = LogBuffer::new(120, 130, &log);
    g.draw_ticks(&as_buf(&buf), 7);
    let mut want = vec!["Lock(0x8004)".to_string()];
    for (major, minor) in [(120, 108), (95, 83), (70, 58), (45, 33), (20, 8)] {
        want.push(format!("DrawLine(6,{major},110,{major},0x0,1)"));
        want.push(format!("DrawLine(8,{minor},10,{minor},0x0,1)"));
    }
    want.push("Unlock(0x8004)".into());
    assert_eq!(take(&log), want);

    // x: majors every 10 over [0, 50] (px = 10 + 2v), from the top (grid) to
    // bottom + 4; up to max + spacing / 100.
    let g = WinGraph::new();
    g.set_graph_area(&r(10, 20, 110, 120));
    g.set_axis_min_value(0, 0.0);
    g.set_axis_max_value(0, 50.0);
    g.set_major_tick_spacing(0, 10.0);
    g.calculate_axis_zero_position(0);
    g.draw_ticks(&as_buf(&buf), 1);
    let mut want = vec!["Lock(0x8004)".to_string()];
    for px in [10, 30, 50, 70, 90, 110] {
        want.push(format!("DrawLine({px},20,{px},124,0x0,1)"));
    }
    want.push("Unlock(0x8004)".into());
    assert_eq!(take(&log), want);

    // No major ticks on either axis: nothing at all (not even the lock).
    g.set_major_tick_usage(0, 0);
    g.set_major_tick_usage(1, 0);
    g.set_minor_tick_usage(0, 1);
    g.draw_ticks(&as_buf(&buf), 7);
    assert!(take(&log).is_empty());
}

/// `DrawTickText`: "%.Nf" values with `DrawTextParagraph`; y right-aligned left of the ticks up to max + spacing / 100, x laid out by alignment up to max + spacing / 4.
#[test]
fn draw_tick_text_base() {
    let _wm = setup();
    let log = new_log();
    let g = WinGraph::new();
    g.set_graph_area(&r(10, 20, 110, 120));
    g.set_axis_min_value(1, 0.0);
    g.set_axis_max_value(1, 1.0);
    g.set_major_tick_spacing(1, 0.5);
    g.set_major_tick_decimal_places(1, 1);
    g.calculate_axis_zero_position(1);
    g.set_axis_tick_font(1, Some(LogFont::new("t", 14, &log)), 0x777);
    let buf = LogBuffer::new(120, 130, &log);
    g.draw_tick_text(&as_buf(&buf), 7);
    // right = 10 - 2 - 4 = 4; half height 5; py = 120 - v * 100.
    assert_eq!(
        take(&log),
        vec![
            "Text[t14](-14,115,4,127,\"0.0\",2,0x777,0x8000000)".to_string(),
            "Text[t14](-14,65,4,77,\"0.5\",2,0x777,0x8000000)".to_string(),
            "Text[t14](-14,15,4,27,\"1.0\",2,0x777,0x8000000)".to_string(),
        ]
    );

    // x, all three alignments: values 0 and 20 over [0, 40], spacing 20 →
    // loop up to 40 + 5. Top = 120 + 4 + 2, bottom = 120 + 4 + 10 + 4.
    let g = WinGraph::new();
    g.set_graph_area(&r(10, 20, 110, 120));
    g.set_axis_min_value(0, 0.0);
    g.set_axis_max_value(0, 40.0); // px = 10 + 2.5 v
    g.set_major_tick_spacing(0, 20.0);
    g.set_major_tick_decimal_places(0, 0);
    g.set_axis_tick_text_drawing(0, 1);
    g.calculate_axis_zero_position(0);
    g.set_axis_tick_font(0, Some(LogFont::new("x", 14, &log)), graph::COLOR_UNSET);
    g.set_axis_tick_text_drawing(1, 0);
    for (align, rects) in [
        // Half-width is `w / 2` (signed); left = px + ~half, right = half + px + 1.
        (1, ["6,126,14,138", "53,126,67,138", "103,126,117,138"]),
        (0, ["10,126,18,138", "60,126,74,138", "110,126,124,138"]), // px … px + w + 2
        (2, ["2,126,10,138", "46,126,60,138", "96,126,110,138"]),   // px - 2 - w … px
    ] {
        g.tick_text_align[0].set(align);
        g.draw_tick_text(&as_buf(&buf), 1);
        let texts = ["0", "20", "40"];
        let want: Vec<String> = rects
            .iter()
            .zip(texts)
            .map(|(rc, t)| format!("Text[x14]({rc},\"{t}\",{align},0x8000000,0x8000000)"))
            .collect();
        assert_eq!(take(&log), want);
    }
}

/// `CompleteRedraw` on a line graph and its overrides: font loading, then the full buffer and font call sequence.
#[test]
fn line_graph_paint_sequence() {
    let _wm = setup();
    let log = new_log();
    let acquired = install_fonts(&log, vec!["arial", "windings"]);
    let lg = WinLineGraph::new();
    lg.set_area(0, 0, 120, 100);
    lg.set_graph_area(&r(10, 10, 110, 90));
    lg.set_axis_min_value(1, 0.0);
    lg.set_axis_max_value(1, 40.0);
    lg.set_major_tick_spacing(1, 20.0);
    lg.set_series_count(1);
    lg.set_data_vec(&[10.0, 30.0, 20.0], 0);
    for n in ["a", "b", "c"] {
        lg.insert_category_name(n, u32::MAX);
    }
    lg.set_axis_tick_text_drawing(0, 1);
    lg.set_title("T", true);
    let ml = lg.add_misc_graph_line();
    ml.x1.set(1);
    ml.y1.set(2);
    ml.x2.set(3);
    ml.y2.set(4);
    ml.color.set(5);
    let buf = LogBuffer::new(120, 100, &log);
    lg.complete_redraw(Some(&as_buf(&buf)));
    assert_eq!(
        take(&acquired),
        vec![
            "FontAcquire(windings,0,12,0,true)",
            "FontAcquire(arial,0,24,0,true)",
            "FontAcquire(arial,0,16,0,true)",
            "FontAcquire(arial,0,14,0,true)",
            "FontAcquire(arial,0,16,0,true)",
            "FontAcquire(arial,0,14,0,true)",
        ]
    );
    let want: Vec<&str> = vec![
        // DrawBackground: (0, 0, 120, 100) filled and outlined.
        "Lock(0x8001)",
        "FillAll(0xffffffff,0,0,120,100)",
        "Unlock(0x8001)",
        "Lock(0x8008)",
        "DrawLine(0,0,119,0,0x0,1)",
        "DrawLine(0,99,119,99,0x0,1)",
        "DrawLine(119,0,119,99,0x0,1)",
        "DrawLine(0,0,0,99,0x0,1)",
        "Unlock(0x8008)",
        // DrawGraphAreaBackground: outline only.
        "Lock(0x8008)",
        "DrawLine(10,10,109,10,0x0,1)",
        "DrawLine(10,89,109,89,0x0,1)",
        "DrawLine(109,10,109,89,0x0,1)",
        "DrawLine(10,10,10,89,0x0,1)",
        "Unlock(0x8008)",
        // `DrawTicks` on a line graph: the y axis via the base `DrawTicks(2)` (scale 40 / 80: py = 90 - 2v), then the category part, which locks and finds no x ticks.
        "Lock(0x8004)",
        "DrawLine(6,90,110,90,0x0,1)",
        "DrawLine(6,50,110,50,0x0,1)",
        "DrawLine(6,10,110,10,0x0,1)",
        "Unlock(0x8004)",
        "Lock(0x8004)",
        "Unlock(0x8004)",
        // `DrawTickText` on a line graph: y values, then the category names at points 10, 60, 110 kept inside the graph area.
        "Text[arial14](-2,85,4,97,\"0\",2,0x8000000,0x8000000)",
        "Text[arial14](-8,45,4,57,\"20\",2,0x8000000,0x8000000)",
        "Text[arial14](-8,5,4,17,\"40\",2,0x8000000,0x8000000)",
        "Text[arial14](10,90,18,100,\"a\",1,0x8000000,0x8000000)",
        "Text[arial14](56,90,64,100,\"b\",1,0x8000000,0x8000000)",
        "Text[arial14](102,90,110,100,\"c\",1,0x8000000,0x8000000)",
        // `DrawGraphData` on a line graph: two segments, then the symbols with the series colour (0) set around each `DrawTextLine`.
        "Lock(0x8004)",
        "DrawLine(10,70,60,30,0x0,1)",
        "DrawLine(60,30,110,50,0x0,1)",
        "Unlock(0x8004)",
        "LockSurface[windings12]",
        "SetFontColor[windings12](0x0,0x8000000)",
        "TextLine[windings12](7,65,\"A\",0x8000000,0x8000000)",
        "SetFontColor[windings12](0xffffffff,0x8000000)",
        "SetFontColor[windings12](0x0,0x8000000)",
        "TextLine[windings12](57,25,\"A\",0x8000000,0x8000000)",
        "SetFontColor[windings12](0xffffffff,0x8000000)",
        "SetFontColor[windings12](0x0,0x8000000)",
        "TextLine[windings12](107,45,\"A\",0x8000000,0x8000000)",
        "SetFontColor[windings12](0xffffffff,0x8000000)",
        "UnlockSurface[windings12]",
        // DrawDynamicObjects: MiscGraphLine::DrawSelf.
        "Lock(0x8004)",
        "DrawLine(1,2,3,4,0x5,1)",
        "Unlock(0x8004)",
        // DrawTitles: the automatic title rect (4, 4, 116, 36).
        "Text[arial24](4,4,116,36,\"T\",1,0x8000000,0x8000000)",
    ];
    assert_eq!(take(&log), want);
    assert!(lg.graph.fonts_loaded.get());
    // A second redraw does not load fonts again.
    lg.complete_redraw(Some(&as_buf(&buf)));
    assert!(take(&acquired).is_empty());
}

/// `LoadDefaultFonts` falls back to "helvetica" / "dingbats".
#[test]
fn default_font_fallback() {
    let _wm = setup();
    let log = new_log();
    let acquired = install_fonts(&log, vec!["helvetica", "dingbats"]);
    let sg = WinScatterGraph::new();
    sg.load_default_fonts();
    assert_eq!(
        take(&acquired),
        vec![
            "FontAcquire(windings,0,12,0,true)",
            "FontAcquire(dingbats,0,12,0,true)",
            "FontAcquire(arial,0,24,0,true)",
            "FontAcquire(helvetica,0,24,0,true)",
            "FontAcquire(arial,0,16,0,true)",
            "FontAcquire(helvetica,0,16,0,true)",
            "FontAcquire(arial,0,14,0,true)",
            "FontAcquire(helvetica,0,14,0,true)",
            "FontAcquire(arial,0,16,0,true)",
            "FontAcquire(helvetica,0,16,0,true)",
            "FontAcquire(arial,0,14,0,true)",
            "FontAcquire(helvetica,0,14,0,true)",
        ]
    );
    assert_eq!(sg.symbol_font.borrow().as_ref().unwrap().get_name(), "dingbats12");
    assert_eq!(sg.graph.title_font.borrow().as_ref().unwrap().get_name(), "helvetica24");
    // Shutdown releases the fonts and clears the flag.
    sg.shutdown();
    assert!(sg.symbol_font.borrow().is_none() && sg.graph.title_font.borrow().is_none());
    assert!(!sg.graph.fonts_loaded.get());
}

/// `GetCenterOfDataPoint` and the orientation-1 quirk of `DrawGraphData` (the segment rect is (p1, c0, p0, c1)).
#[test]
fn line_graph_points() {
    let _wm = setup();
    let lg = WinLineGraph::new();
    lg.set_graph_area(&r(10, 20, 110, 120));
    lg.set_series_count(1);
    lg.set_data_vec(&[1.0, 2.0, 3.0, 4.0, 5.0], 0);
    // denominator max(5, 2) - 1 = 4: x = cvtt(100 i / 4) + 10.
    let xs: Vec<i32> = (0..5).map(|i| lg.get_center_of_data_point(i)).collect();
    assert_eq!(xs, vec![10, 35, 60, 85, 110]);
    lg.set_graph_orientation(1);
    let ys: Vec<i32> = (0..5).map(|i| lg.get_center_of_data_point(i)).collect();
    assert_eq!(ys, vec![120, 95, 70, 45, 20]);
    // One point: denominator max(1, 2) - 1 = 1.
    lg.set_data_vec(&[7.0], 0);
    lg.set_graph_orientation(0);
    assert_eq!(lg.get_center_of_data_point(1), 110);
    // No series: denominator 1.0.
    lg.remove_all_series();
    assert_eq!(lg.get_center_of_data_point(1), 110);

    let _wm = setup();
    let log = new_log();
    let lg = WinLineGraph::new();
    lg.set_graph_area(&r(10, 20, 110, 120));
    lg.set_axis_min_value(0, 0.0);
    lg.set_axis_max_value(0, 100.0);
    lg.calculate_axis_zero_position(0);
    lg.set_series_count(1);
    lg.set_data_vec(&[10.0, 30.0], 0);
    lg.set_symbol_use(0, 1, u32::MAX);
    lg.set_graph_orientation(1);
    let buf = LogBuffer::new(120, 130, &log);
    lg.draw_graph_data(&as_buf(&buf));
    // c0 = 120, c1 = 20 (vertical points); p0 = 10 + 10, p1 = 10 + 30.
    assert_eq!(take(&log), vec!["Lock(0x8004)", "DrawLine(40,120,20,20,0x0,1)", "Unlock(0x8004)"]);
}

/// WinLineGraph series and data management.
#[test]
fn line_graph_series_management() {
    let _wm = setup();
    let lg = WinLineGraph::new();
    lg.set_series_count(3);
    assert_eq!(lg.series_info.borrow().len(), 3);
    lg.set_series_color(0x10, 1);
    lg.set_symbol_character(b'x', u32::MAX);
    assert!(lg.series_info.borrow().iter().all(|i| i.symbol_char == b'x'));
    lg.insert_series(1);
    assert_eq!(lg.data.borrow().len(), 4);
    assert_eq!(lg.series_info.borrow()[1], LineGraphSeriesInfo::default());
    assert_eq!(lg.series_info.borrow()[2].color, 0x10);
    lg.insert_series(9); // past the end: nothing
    assert_eq!(lg.data.borrow().len(), 4);
    lg.remove_series(0);
    assert_eq!(lg.data.borrow().len(), 3);
    // SetSeriesCount resets every info.
    lg.set_series_count(3);
    assert!(lg.series_info.borrow().iter().all(|i| *i == LineGraphSeriesInfo::default()));
    // InsertData: series -1 is series 0 only when there is one series.
    lg.insert_data(1.0, u32::MAX, u32::MAX);
    assert!(lg.data.borrow().iter().all(std::vec::Vec::is_empty));
    lg.insert_data(1.0, 2, u32::MAX);
    lg.insert_data(3.0, 2, u32::MAX);
    lg.insert_data(2.0, 2, 1);
    assert_eq!(lg.data.borrow()[2], vec![1.0, 2.0, 3.0]);
    lg.set_data(9.0, 0, 2); // (value, index, series)
    lg.set_data(4.0, u32::MAX, 2);
    assert_eq!(lg.data.borrow()[2], vec![9.0, 2.0, 3.0, 4.0]);
    lg.remove_data(1, 2); // (index, series)
    assert_eq!(lg.data.borrow()[2], vec![9.0, 3.0, 4.0]);
    lg.append_data(&[5.0], 2);
    assert_eq!(lg.data.borrow()[2], vec![9.0, 3.0, 4.0, 5.0]);
    assert_eq!(lg.get_highest_axis_value(1), 9.0);
    assert_eq!(lg.get_lowest_axis_value(0), 3.0);
    lg.remove_all_series();
    assert!(lg.data.borrow().is_empty() && lg.series_info.borrow().is_empty());
    lg.insert_series(u32::MAX);
    lg.insert_data(6.0, u32::MAX, u32::MAX); // one series now
    assert_eq!(lg.data.borrow()[0], vec![6.0]);
    // Category names grow on demand; RemoveCategoryName empties.
    lg.insert_category_name("e", 4);
    assert_eq!(lg.category_names.borrow().len(), 5);
    lg.remove_category_name(u32::MAX);
    assert_eq!(*lg.category_names.borrow(), vec!["", "", "", "", ""]);
    lg.insert_category_name("f", u32::MAX);
    assert_eq!(lg.category_names.borrow()[5], "f");
    lg.remove_category_names();
    assert!(lg.category_names.borrow().is_empty());
    // Series infos.
    let info = LineGraphSeriesInfo { color: 7, name: "n".into(), ..LineGraphSeriesInfo::default() };
    let d = LineGraphSeriesInfo::default();
    // -1: push_back, then -1 >= size, so no second insert.
    lg.insert_series_info(&info, u32::MAX);
    assert_eq!(*lg.series_info.borrow(), vec![d.clone(), info.clone()]);
    lg.insert_series_info(&info, 0);
    lg.insert_series_info(&info, 9); // past the end: nothing
    lg.set_series_info(&d, 0);
    lg.set_series_info(&info, 9);
    assert_eq!(*lg.series_info.borrow(), vec![d.clone(), d.clone(), info.clone()]);
    lg.remove_series_info(1);
    assert_eq!(*lg.series_info.borrow(), vec![d.clone(), info.clone()]);
    lg.remove_series_info(u32::MAX); // the last one
    assert_eq!(*lg.series_info.borrow(), vec![d]);
}

/// Bar graph: `CalculateBarWidthAndSpacing`, `GetLeftOfBar` / `GetRightOfBar` / `GetCenterOfBar` / `GetRectOfBar`, `DoHitTest`, `DrawAllBars`.
#[test]
fn bar_graph_layout_and_hit_test() {
    let _wm = setup();
    let log = new_log();
    let bg = WinBarGraph::new();
    bg.set_area(0, 0, 140, 130);
    bg.set_graph_area(&r(10, 20, 130, 120)); // 120 wide
    bg.set_bar_graph_type(1);
    bg.set_series_count(2);
    bg.set_data_vec(&[40.0, 20.0, 60.0], 0);
    bg.set_data_vec(&[10.0, 50.0, 30.0], 1);
    bg.set_axis_min_value(1, 0.0);
    bg.set_axis_max_value(1, 100.0);
    bg.set_bar_fill_color(0xFF0000, 0);
    bg.set_bar_fill_color(0x00FF00, 1);
    bg.calculate_bar_width_and_spacing();
    // 120 * 0.75 / (2 series * 3 categories) = 15; (120 - 3 * 15 * 2) / 4 = 7.5.
    assert_eq!((bg.bar_width.get(), bg.bar_spacing.get()), (15.0, 7.5));
    // (c + 1) * 7.5 + 10 + c * 15 * 2 + s * 15.
    let lefts: Vec<i32> =
        (0..3).flat_map(|c| (0..2).map(move |s| (c, s))).map(|(c, s)| bg.get_left_of_bar(c, s)).collect();
    assert_eq!(lefts, vec![17, 32, 55, 70, 92, 107]);
    assert_eq!(bg.get_right_of_bar(0, 0), 32);
    assert_eq!(bg.get_center_of_bar(0, 0), 24); // cvtt(7.5 + 17)
    assert_eq!(bg.get_center_of_bar(2, 1), 114);
    bg.calculate_axis_zero_position(1); // min 0 → bottom 120
    assert_eq!(bg.rect_of_bar(0, 0), Some(r(17, 80, 32, 120)));
    assert_eq!(bg.rect_of_bar(3, 0), None);
    assert_eq!(bg.rect_of_bars_in_category(1), Some(r(55, 70, 85, 120))); // (55, 100, 70, 120) ∪ (70, 70, 85, 120)
    // DoHitTest: series by series, edges included.
    let mut code = 0;
    assert!(bg.do_hit_test(&Point::new(32, 115), &mut code)); // right edge of s0 c0 first
    assert_eq!(code, 0x3E9);
    let d = bg.get_hit_test_result_data().unwrap();
    assert_eq!(d.len(), 12);
    assert_eq!(
        (u32::from_le_bytes(d[4..8].try_into().unwrap()), u32::from_le_bytes(d[8..12].try_into().unwrap())),
        (0, 0)
    );
    assert!(bg.do_hit_test(&Point::new(75, 75), &mut code));
    let d = bg.get_hit_test_result_data().unwrap();
    assert_eq!(
        (u32::from_le_bytes(d[4..8].try_into().unwrap()), u32::from_le_bytes(d[8..12].try_into().unwrap())),
        (1, 1)
    );
    code = 0;
    assert!(!bg.do_hit_test(&Point::new(40, 85), &mut code));
    assert_eq!(code, 0);

    // DrawAllBars side by side: pos from 17.5 by 15, +7.5 per category.
    let buf = LogBuffer::new(140, 130, &log);
    bg.draw_all_bars(&as_buf(&buf));
    let lines = take(&log);
    let fills: Vec<&String> = lines.iter().filter(|l| l.starts_with("Fill")).collect();
    assert_eq!(
        fills,
        vec![
            "Fill(0xff0000,17,80,32,120)",
            "Fill(0xff00,32,110,47,120)",
            "Fill(0xff0000,55,100,70,120)",
            "Fill(0xff00,70,70,85,120)",
            "Fill(0xff0000,92,60,107,120)",
            "Fill(0xff00,107,90,122,120)",
        ]
    );
    // The full DrawBar sequence of the first bar.
    assert_eq!(
        lines[..9].to_vec(),
        vec![
            "Lock(0x8001)",
            "Fill(0xff0000,17,80,32,120)",
            "Unlock(0x8001)",
            "Lock(0x8008)",
            "DrawLine(17,80,31,80,0x0,1)",
            "DrawLine(17,119,31,119,0x0,1)",
            "DrawLine(31,80,31,119,0x0,1)",
            "DrawLine(17,80,17,119,0x0,1)",
            "Unlock(0x8008)",
        ]
    );
    // A pattern replaces fill and outline: DrawBltTiled of the whole pattern.
    rzdraw::set_rz_draw_support(Some(Rc::new(RecDraw { log: log.clone() })));
    bg.set_bar_pattern(Some(MemBuffer::new(4, 3)), 0);
    bg.draw_bar(&as_buf(&buf), &r(1, 2, 3, 4), 0, 0);
    assert_eq!(take(&log), vec!["Lock(0x8010)", "BltTiled(0,0,4,3 -> 1,2,3,4,0,0)", "Unlock(0x8010)"]);
    rzdraw::set_rz_draw_support(None);
}

/// Stacked bars: `DrawAllBars` stacks the series of a category; `GetRectOfBar`
/// stacks the categories of one series (the original's quirk); the
/// stacked highest / lowest values are per-category sums.
#[test]
fn bar_graph_stacked() {
    let _wm = setup();
    let log = new_log();
    let bg = WinBarGraph::new();
    bg.set_graph_area(&r(10, 20, 130, 120));
    bg.set_series_count(2);
    bg.set_data_vec(&[30.0, 20.0, -10.0], 0);
    bg.set_data_vec(&[20.0, 0.0], 1);
    bg.set_axis_min_value(1, 0.0);
    bg.set_axis_max_value(1, 100.0);
    bg.calculate_axis_zero_position(1);
    bg.calculate_bar_width_and_spacing();
    // 120 * 0.75 / 3 = 30; (120 - 90) / 4 = 7.5.
    assert_eq!((bg.bar_width.get(), bg.bar_spacing.get()), (30.0, 7.5));
    assert_eq!((bg.get_left_of_bar(0, 1), bg.get_left_of_bar(1, 0), bg.get_left_of_bar(2, 0)), (17, 55, 92));
    // 30 then 20 of series 0: 120 → 90 → 70
    assert_eq!(bg.rect_of_bar(1, 0), Some(r(55, 70, 85, 90)));
    // -10 below the zero: 120 … 130
    assert_eq!(bg.rect_of_bar(2, 0), Some(r(92, 120, 122, 130)));
    assert_eq!(bg.get_highest_axis_value(0), 50.0); // max(30 + 20, 20 + 0, 0)
    assert_eq!(bg.get_lowest_axis_value(0), -10.0);
    let buf = LogBuffer::new(140, 130, &log);
    bg.draw_all_bars(&as_buf(&buf));
    let fills: Vec<String> = take(&log).into_iter().filter(|l| l.starts_with("Fill")).collect();
    assert_eq!(
        fills,
        vec![
            "Fill(0xffffffff,17,90,47,120)",   // s0 c0: 30
            "Fill(0xffffffff,17,70,47,90)",    // s1 c0: 20 on top
            "Fill(0xffffffff,55,100,85,120)",  // s0 c1: 20 (s1 c1 is 0: no bar)
            "Fill(0xffffffff,92,120,122,130)", // s0 c2: -10
        ]
    );
    // Without data a stacked graph reports 100 for both.
    let bg = WinBarGraph::new();
    assert_eq!((bg.get_highest_axis_value(1), bg.get_lowest_axis_value(1)), (100.0, 100.0));
    bg.set_bar_graph_type(1);
    assert_eq!((bg.get_highest_axis_value(1), bg.get_lowest_axis_value(1)), (-f32::MAX, f32::MAX));
    // SetBarWidthPercentage clamps to 0.1 … 1.
    bg.set_bar_width_percentage(0.05);
    assert_eq!(bg.bar_width_percentage.get(), 0.1);
    bg.set_bar_width_percentage(2.0);
    assert_eq!(bg.bar_width_percentage.get(), 1.0);
}

/// Scatter graph: square automatic area, shared automatic range and the `DrawGraphData` sequence (`DrawLine` locks for the joining line).
#[test]
fn scatter_graph() {
    let _wm = setup();
    let sg = WinScatterGraph::new();
    sg.set_area(0, 0, 200, 150);
    let mut rc = r(0, 0, 0, 0);
    // WinGraph: (24, 36, 184, 126) (tick text 16 and ticks 4 on both axes);
    // 160 x 90 → right = 24 + 90.
    sg.get_automatic_graph_area_rect(&mut rc);
    assert_eq!(rc, r(24, 36, 114, 126));
    sg.set_series_count(1);
    sg.set_data_vec(&[Point2F::new(1.0, 2.0), Point2F::new(3.0, -4.0)], 0);
    let mut v = 0.0;
    sg.get_automatic_axis_max_value(0, &mut v); // max(3, 2) / 0.9
    assert_eq!(v, 3.0f32 / 0.9f32);
    sg.get_automatic_axis_min_value(1, &mut v); // min(0, -4) / 0.9
    assert_eq!(v, -4.0f32 / 0.9f32);
    sg.same_axis_range.set(false);
    sg.get_automatic_axis_min_value(0, &mut v); // lowest x 1 → 0
    assert_eq!(v, 0.0);
    assert_eq!(sg.get_highest_axis_value(5), -f32::MAX);

    let log = new_log();
    let sg = WinScatterGraph::new();
    sg.set_graph_area(&r(0, 0, 100, 100));
    for a in 0..2 {
        sg.set_axis_min_value(a, 0.0);
        sg.set_axis_max_value(a, 100.0);
        sg.calculate_axis_zero_position(a);
    }
    sg.set_series_count(1);
    sg.set_data_xy(10.0, 20.0, u32::MAX, 0);
    sg.insert_data_xy(30.0, 60.0, u32::MAX, u32::MAX);
    sg.set_series_line_drawing(true, 0);
    sg.set_symbol_font(Some(LogFont::new("s", 12, &log)), graph::COLOR_UNSET);
    let buf = LogBuffer::new(100, 100, &log);
    sg.draw_graph_data(&as_buf(&buf));
    assert_eq!(
        take(&log),
        vec![
            "LockSurface[s12]",
            "SetFontColor[s12](0x0,0x8000000)",
            "TextLine[s12](7,75,\"A\",0x8000000,0x8000000)",
            "SetFontColor[s12](0xffffffff,0x8000000)",
            "Lock(0x8004)",
            "DrawLine(10,80,30,40,0x0,1)",
            "Unlock(0x8004)",
            "SetFontColor[s12](0x0,0x8000000)",
            "TextLine[s12](27,35,\"A\",0x8000000,0x8000000)",
            "SetFontColor[s12](0xffffffff,0x8000000)",
            "UnlockSurface[s12]",
        ]
    );
    // A series colour of INT_MIN draws with the font's own colour.
    sg.set_series_color(graph::COLOR_UNSET, u32::MAX);
    sg.set_series_line_drawing(false, u32::MAX);
    sg.draw_graph_data(&as_buf(&buf));
    assert_eq!(
        take(&log),
        vec![
            "LockSurface[s12]",
            "TextLine[s12](7,75,\"A\",0x8000000,0x8000000)",
            "TextLine[s12](27,35,\"A\",0x8000000,0x8000000)",
            "UnlockSurface[s12]",
        ]
    );
}

/// WinPieGraph: the disk geometry (`GetLineFromCenterOfDiskToEdge`,
/// `GetPositionForPercentageText`, `MakeNormalizedDataArray`) and the setters.
#[test]
fn pie_graph_geometry() {
    let _wm = setup();
    let pg = WinPieGraph::new();
    pg.disk_rect.set(r(10, 10, 110, 110));
    let (mut c, mut e) = (Point::new(0, 0), Point::new(0, 0));
    pg.get_line_from_center_of_disk_to_edge(0.0, &mut c, &mut e); // π/2: straight up
    assert_eq!((c, e), (Point::new(60, 60), Point::new(60, 10)));
    pg.get_line_from_center_of_disk_to_edge(0.25, &mut c, &mut e); // π: left
    assert_eq!(e, Point::new(10, 60));
    pg.get_line_from_center_of_disk_to_edge(0.5, &mut c, &mut e); // 3π/2: down
    assert_eq!(e, Point::new(60, 110));
    let mut pt = Point::new(0, 0);
    // Middle 0.25 → edge (10, 60); width 0.5 > 0.1 → 0.6 of the radius.
    pg.get_position_for_percentage_text_range(0.0, 0.5, &mut pt);
    assert_eq!(pt, Point::new(30, 60));
    // Width 0.05 → 0.8: middle 0.025 → edge near the top.
    pg.get_position_for_percentage_text_range(0.0, 0.05, &mut pt);
    let mut e2 = Point::new(0, 0);
    pg.get_line_from_center_of_disk_to_edge(0.025, &mut c, &mut e2);
    assert_eq!(
        pt,
        Point::new(
            ((e2.x - 60).to_f32_lossy() * 0.8).trunc_sat::<i32>() + 60,
            ((e2.y - 60).to_f32_lossy() * 0.8).trunc_sat::<i32>() + 60
        )
    );
    let mut out = Vec::new();
    pg.make_normalized_data_array(&[1.0, -3.0], &mut out);
    assert_eq!(out, vec![0.25, 0.75]);
    out.clear();
    pg.make_normalized_data_array(&[0.0, 0.0], &mut out); // 1 / max(0.0001, 0)
    assert_eq!(out, vec![0.0, 0.0]);
    // By series index: data [1, 1, 2] → shares 0.25, 0.25, 0.5.
    pg.set_series_count(3);
    pg.set_data(1.0, 0);
    pg.set_data(1.0, 1);
    pg.set_data(2.0, 2);
    pg.get_position_for_percentage_text(1, &mut pt); // slice 0.25 … 0.5
    let mut pt2 = Point::new(0, 0);
    pg.get_position_for_percentage_text_range(0.25, 0.5, &mut pt2);
    assert_eq!(pt, pt2);
    // View 1: the vertical part scaled by height / width.
    pg.set_view_type(1);
    pg.disk_rect.set(r(0, 0, 100, 50));
    pg.get_line_from_center_of_disk_to_edge(0.0, &mut c, &mut e);
    assert_eq!((c, e), (Point::new(50, 25), Point::new(50, 0)));
    // Setters.
    pg.set_min_percentage_to_display(50.0);
    assert_eq!(pg.min_percentage_to_display.get(), 0.5);
    pg.set_min_percentage_to_display(0.3);
    assert_eq!(pg.min_percentage_to_display.get(), 0.3);
    pg.set_min_percentage_to_display(-1.0);
    assert_eq!(pg.min_percentage_to_display.get(), 0.0);
    pg.set_min_percentage_to_display(500.0);
    assert_eq!(pg.min_percentage_to_display.get(), 1.0);
    pg.set_percentage_text_decimal_places(12);
    assert_eq!(pg.percent_decimal_places.get(), 9);
    // InsertData(-1) grows by one (SetSeriesCount when the infos are short);
    // an existing index is overwritten.
    let pg = WinPieGraph::new();
    pg.insert_data(5.0, u32::MAX);
    assert_eq!((pg.data.borrow().clone(), pg.series_info.borrow().len()), (vec![5.0], 1));
    pg.insert_data(6.0, 0);
    assert_eq!(*pg.data.borrow(), vec![6.0]);
    pg.insert_series(u32::MAX);
    assert_eq!(*pg.data.borrow(), vec![6.0, 1.0]);
    pg.remove_data(u32::MAX); // two values: -1 is out of range
    assert_eq!(pg.data.borrow().len(), 2);
    pg.remove_data(0);
    assert_eq!(*pg.data.borrow(), vec![1.0]);
    pg.set_data(4.0, u32::MAX); // one value: -1 is index 0
    assert_eq!(*pg.data.borrow(), vec![4.0]);
}

/// `DrawGraphData` of the pie graph, flat view: `FillEllipse`, the slices with flood fills, the circle, the outline radii and the percentages.
#[test]
fn pie_graph_paint_sequence() {
    let _wm = setup();
    let log = new_log();
    let acquired = install_fonts(&log, vec!["arial"]);
    rzdraw::set_rz_draw_support(Some(Rc::new(RecDraw { log: log.clone() })));
    let pg = WinPieGraph::new();
    pg.set_area(0, 0, 100, 100);
    pg.set_graph_area(&r(0, 0, 100, 100));
    pg.set_background_fill(false);
    pg.set_background_outline(false);
    pg.set_graph_area_outline_and_fill(false, false);
    pg.set_series_count(2);
    pg.set_data(1.0, 0);
    pg.set_data(3.0, 1);
    pg.set_series_color(0x111111, 0, 0x222222);
    pg.set_series_color(0x333333, 1, 0x444444);
    let buf = LogBuffer::new(100, 100, &log);
    pg.complete_redraw(Some(&as_buf(&buf)));
    assert_eq!(take(&acquired)[0], "FontAcquire(arial,0,12,0,true)");
    // Disk (1, 1, 99, 99): centre (50, 50), radius 49. Shares 0.25 / 0.75;
    // edges at 0 → (50, 1), 0.25 → (1, 50); text points (30, 30), (70, 70).
    let want: Vec<&str> = vec![
        "Lock(0x8100)",
        "FillEllipse(1,1,99,99,0xeeeeeeee)",
        "Unlock(0x8100)",
        "Lock(0x8004)",
        "DrawLine(50,50,50,1,0x111111,1)",
        "DrawLine(50,50,1,50,0x111111,1)",
        "Unlock(0x8004)",
        "Lock(0x8400)",
        "FloodFill(30,30,0x111111)",
        "Unlock(0x8400)",
        "Lock(0x8004)",
        "DrawLine(50,50,1,50,0x333333,1)",
        "DrawLine(50,50,50,1,0x333333,1)",
        "Unlock(0x8004)",
        "Lock(0x8400)",
        "FloodFill(70,70,0x333333)",
        "Unlock(0x8400)",
        "Lock(0x8200)",
        "DrawCircle(1,1,99,99,0x0,1)",
        "Unlock(0x8200)",
        "Lock(0x8004)",
        "DrawLine(50,50,50,1,0x0,1)",
        "DrawLine(50,50,1,50,0x0,1)",
        "Unlock(0x8004)",
        "TextLine[arial12](21,25,\"25%\",0x222222,0x8000000)",
        "Lock(0x8004)",
        "DrawLine(50,50,1,50,0x0,1)",
        "DrawLine(50,50,50,1,0x0,1)",
        "Unlock(0x8004)",
        "TextLine[arial12](61,65,\"75%\",0x444444,0x8000000)",
    ];
    assert_eq!(take(&log), want);
    assert_eq!(pg.disk_rect.get(), r(1, 1, 99, 99));
    // A minimum share above 0.25 hides the first percentage.
    pg.set_min_percentage_to_display(0.3);
    pg.complete_redraw(Some(&as_buf(&buf)));
    let texts: Vec<String> = take(&log).into_iter().filter(|l| l.starts_with("TextLine")).collect();
    assert_eq!(texts, vec!["TextLine[arial12](61,65,\"75%\",0x444444,0x8000000)"]);
    rzdraw::set_rz_draw_support(None);
}

/// `Set3DViewMaskBuffers` and the side blits of the 3D view.
#[test]
fn pie_graph_3d_masks() {
    let _wm = setup();
    let log = new_log();
    rzdraw::set_rz_draw_support(Some(Rc::new(RecDraw { log: log.clone() })));
    let pg = WinPieGraph::new();
    pg.set_graph_area(&r(10, 20, 110, 120));
    assert_eq!(pg.disk_rect.get(), r(10, 20, 10, 20)); // mask rect (0, 0, 0, 0) moved
    let side = MemBuffer::new(10, 6);
    side.set_pixel(2, 1, 0x00FF00);
    side.set_pixel(5, 3, 0x00FF00);
    let top = MemBuffer::new(10, 8);
    pg.set_3d_view_mask_buffers(Some(top.clone()), Some(side.clone()));
    assert_eq!(pg.view_type.get(), 1);
    // Bounds (2, 1) … (5, 3), right / bottom + 1; depth = 8 - 4.
    assert_eq!(pg.mask_rect.get(), r(2, 1, 6, 4));
    assert_eq!(pg.disk_rect.get(), r(12, 21, 16, 24));
    assert_eq!(pg.depth.get(), 4);
    pg.set_graph_area(&r(10, 20, 110, 120));
    assert_eq!(pg.disk_rect.get(), r(12, 21, 16, 24));
    // A side buffer of one colour: disk (0, 0, w, h), depth 0.
    let pg2 = WinPieGraph::new();
    pg2.set_3d_view_mask_buffers(None, Some(MemBuffer::new(7, 5)));
    assert_eq!(pg2.view_type.get(), 0);
    assert_eq!((pg2.disk_rect.get(), pg2.depth.get()), (r(0, 0, 7, 5), 0));
    // The 3D draw starts with depth + 1 blits of the side buffer.
    let buf = LogBuffer::new(140, 140, &log);
    pg.draw_graph_data(&as_buf(&buf));
    let lines = take(&log);
    assert_eq!(
        lines[..7].to_vec(),
        vec![
            "Lock(0x8010)",
            "Blt(0,0,10,6 -> 12,21,16,24)",
            "Blt(0,0,10,6 -> 12,22,16,25)",
            "Blt(0,0,10,6 -> 12,23,16,26)",
            "Blt(0,0,10,6 -> 12,24,16,27)",
            "Blt(0,0,10,6 -> 12,25,16,28)",
            "Unlock(0x8010)",
        ]
    );
    // SaturationMaskBlt locks both buffers with 0x8040; the 32-bit test
    // buffer is not 16 bpp, so nothing else happens.
    assert!(lines.contains(&"Lock(0x8040)".to_string()));
    rzdraw::set_rz_draw_support(None);
}

/// The dynamic objects (`AddMiscGraph`*, `DrawSelf`, `RemoveDynamicGraphObject`).
#[test]
fn dynamic_objects() {
    let _wm = setup();
    let log = new_log();
    let g = WinGraph::new();
    g.set_graph_area(&r(10, 20, 110, 120));
    let buf = LogBuffer::new(120, 130, &log);
    let b = as_buf(&buf);
    // Arrow: only the shaft; a zero-length arrow gets x2 = x1 + 1 afterwards.
    let a = g.add_misc_graph_arrow();
    assert_eq!((a.head_length.get(), a.head_angle.get().to_bits()), (8, 0x3F49_0FF9));
    a.x1.set(5);
    a.x2.set(5);
    a.draw_self(&*g, &b);
    assert_eq!(take(&log), vec!["Lock(0x8004)", "DrawLine(5,0,5,0,0x0,1)", "Unlock(0x8004)"]);
    assert_eq!(a.x2.get(), 6);
    // Rect: fill then outline (colour, thickness).
    let rc = g.add_misc_graph_rect();
    rc.rect.set(r(1, 2, 5, 6));
    rc.fill.set(true);
    rc.fill_color.set(0xABC);
    rc.outline_color.set(0x9);
    rc.draw_self(&*g, &b);
    assert_eq!(
        take(&log),
        vec![
            "Lock(0x8001)",
            "FillAll(0xabc,1,2,5,6)",
            "Unlock(0x8001)",
            "Lock(0x8008)",
            "DrawLine(1,2,4,2,0x9,1)",
            "DrawLine(1,5,4,5,0x9,1)",
            "DrawLine(4,2,4,5,0x9,1)",
            "DrawLine(1,2,1,5,0x9,1)",
            "Unlock(0x8008)",
        ]
    );
    // Picture relative to the graph area: (1, 2) + (10, 20).
    let p = g.add_misc_graph_picture();
    assert!(p.init());
    p.set_buffer(Some(MemBuffer::new(4, 3)));
    p.x.set(1);
    p.y.set(2);
    p.relative_to_graph_area.set(true);
    p.draw_self(&*g, &b);
    assert_eq!(take(&log), vec!["Lock(0x8010)", "Blt(0,0,4,3 -> 11,22,15,25)", "Unlock(0x8010)"]);
    // Text info: Init acquires arial 12; SetFont never replaces the colour
    // while it is INT_MIN (the original tests the stored colour).
    let _acq = install_fonts(&log, vec!["arial"]);
    let t = g.add_misc_graph_text_info();
    assert!(t.init());
    assert_eq!(t.font.borrow().as_ref().unwrap().get_name(), "arial12");
    t.set_font(Some(LogFont::new("m", 9, &log)), 0x55);
    assert_eq!(t.font_color.get(), 0x8000_0000);
    t.font_color.set(1);
    t.set_font(None, 0x66);
    assert_eq!(t.font_color.get(), 0x66);
    t.set_font(Some(LogFont::new("m", 9, &log)), 0x66);
    t.text.replace("hi".into());
    t.rect.set(r(0, 0, 30, 10));
    t.outline.set(true);
    t.draw_self(&*g, &b);
    assert_eq!(
        take(&log),
        vec![
            "Lock(0x8008)",
            "DrawLine(0,0,29,0,0x0,1)",
            "DrawLine(0,9,29,9,0x0,1)",
            "DrawLine(29,0,29,9,0x0,1)",
            "DrawLine(0,0,0,9,0x0,1)",
            "Unlock(0x8008)",
            "Text[m9](0,0,30,10,\"hi\",0,0x66,0x8000000)",
        ]
    );
    assert_eq!(g.dynamic_objects.borrow().len(), 4);
    let obj: Rc<dyn DynamicGraphObject> = rc.clone();
    g.add_dynamic_graph_object(obj.clone());
    g.remove_dynamic_graph_object(&obj); // every node holding it
    assert_eq!(g.dynamic_objects.borrow().len(), 3);
    g.shutdown();
    assert!(g.dynamic_objects.borrow().is_empty());
}

/// `AllocateHitTestData` and `DoHitTest` (always false).
#[test]
fn hit_test_data() {
    let _wm = setup();
    let g = WinGraph::new();
    let mut code = 7;
    assert!(!g.do_hit_test(&Point::new(1, 1), &mut code));
    assert_eq!(code, 7);
    assert!(g.allocate_hit_test_data(12));
    assert_eq!(g.hit_test_result_size.get(), 12);
    assert_eq!(g.get_hit_test_result_data().unwrap().len(), 12);
    g.allocate_hit_test_data(4);
    assert_eq!(g.get_hit_test_result_data().unwrap().len(), 4);
    g.shutdown(); // frees the block, keeps the size
    assert!(g.get_hit_test_result_data().is_none());
    assert_eq!(g.hit_test_result_size.get(), 4);
}

/// Init sets the private buffer flag (`SetFlag(0x1_0000`, true)); `Paint` draws
/// into the private buffer through CompleteRedraw(nullptr); the mouse
/// handlers capture and release.
#[test]
fn window_integration() {
    let wm = setup();
    let lg = WinLineGraph::new();
    lg.set_area(0, 0, 100, 80);
    let w: WinRef = lg.clone();
    let main = wm.get_main_window().unwrap();
    assert!(main.child_add(&w));
    assert!(lg.get_flag(av_win::flags::PRIVATE_BUFFER));
    assert!(lg.get_flag(av_win::flags::INITIALIZED));
    let pb = lg.get_private_buffer().expect("private buffer");
    assert!(lg.on_paint());
    let mb = (&*pb as &dyn std::any::Any).downcast_ref::<MemBuffer>().unwrap();
    assert_eq!(mb.pixel(5, 5), 0xFFFF_FFFF); // background fill
    assert_eq!(mb.pixel(0, 0), 0xFF00_0000); // background outline (colour 0)
    // Mouse: down captures, up releases.
    let mut m = Message::mouse(msg::MOUSE_DOWN_L, 50, 40, 0, 0);
    assert!(wm.process_mouse_message(&mut m));
    assert_eq!(wm.get_capture().map(|c| c.win().handle()), Some(lg.win().handle()));
    let mut m = Message::mouse(msg::MOUSE_MOVE, 60, 45, 0, 0);
    assert!(wm.process_mouse_message(&mut m));
    let mut m = Message::mouse(msg::MOUSE_UP_L, 60, 45, 0, 0);
    assert!(wm.process_mouse_message(&mut m));
    assert!(wm.get_capture().is_none());
    // SetArea invalidates.
    lg.win().set_invalid_raw(false);
    lg.set_area(0, 0, 90, 80);
    assert!(lg.win().is_invalid());
}

/// The rotated y label: a temporary buffer is created, filled with the
/// transparent colour and given the text; with a 4-byte destination the
/// original's bytes-vs-bits test copies nothing.
#[test]
fn rotated_axis_label() {
    let _wm = setup();
    let log = new_log();
    let g = WinGraph::new();
    g.set_axis_label(1, "y", false);
    g.set_axis_label_position(1, &r(0, 10, 12, 30));
    g.set_axis_label_rotation(1, graph::ROTATION_90);
    g.set_axis_label_font(1, Some(LogFont::new("l", 16, &log)), graph::COLOR_UNSET);
    let buf = LogBuffer::new(50, 50, &log);
    g.draw_titles(&as_buf(&buf));
    // Rotation 1: w = 30 + 4 - 10 = 24, h = 12 - 0 + 4 = 16.
    assert_eq!(take(&log), vec!["Text[l16](0,0,24,16,\"y\",0,0x8000000,0x8000000)", "Lock(0x8020)", "Unlock(0x8020)"]);
    // Rotation 0: drawn straight into the label rect.
    g.set_axis_label_rotation(1, 0);
    g.draw_titles(&as_buf(&buf));
    assert_eq!(take(&log), vec!["Text[l16](0,10,12,30,\"y\",0,0x8000000,0x8000000)"]);
}
