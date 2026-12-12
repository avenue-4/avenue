//! Both curve-editing views build on the standard type entry view. The happiness view stores its curve as a map from `i16` to `f32`, and the general view stores it as a vector of `ResponseCurveData`. Each adds a value formatter and its curve data on top of the base.
//! The base has no separate variant field, so the array its `set_value` stores stays in `value` here.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::{c_char, c_int};
use std::rc::Rc;

use av_iface::*;
use av_win::controls::graph::line::{LineGraphInterface, query_line_graph};
use av_win::controls::graph::query_graph;
use av_win::controls::graph::scatter::{ScatterGraphInterface, query_scatter_graph};
use av_win::controls::text::query_text;
use av_win::controls::text_edit::query_text_edit;
use av_win::win::{WinInterface, WinRef, Window};
use framework::string::EngineString;

use crate::property_view::PropertyView;
use crate::standard_type_entry_views::StandardTypeEntryView;
use framework::cast::*;

/// Command code sent by a button press, handled in `gz_on_command`.
pub const WIN_CMD_BUTTON: u32 = 0x2872_59f6;
/// IDs of the child windows created by `init`.
pub const ID_VALUE_LABEL: u32 = 650185274;
pub const ID_ADD_BUTTON: u32 = 650185275;
pub const ID_DELETE_BUTTON: u32 = 650185276;
pub const ID_GRAPH: u32 = 650185277;
pub const ID_X_INPUT: u32 = 650185278;
pub const ID_Y_INPUT: u32 = 650185279;
pub const ID_PREV_BUTTON: u32 = 650185280;
pub const ID_NEXT_BUTTON: u32 = 650185281;

/// Converts the bytes up to the first NUL with the C library's `strtod`.
fn atof_a(s: &[u8]) -> f64 {
    av_core::cstr::atof(s)
}

fn c_atoi(s: &[u8]) -> i32 {
    av_core::cstr::atoi(s)
}

fn buf_to_string(buf: &[c_char], n: c_int) -> String {
    let n = (n.max(0).wrap::<usize>()).min(buf.len() - 1);
    String::from_utf8_lossy(&buf[..n].iter().map(|&c| c.to_ne_bytes()[0]).collect::<Vec<_>>()).into_owned()
}

/// Formats one double through the C library's formatter in the "C" locale, so the decimal point
/// is '.' on every host. `fmt` consumes exactly one double.
fn c_double(fmt: &std::ffi::CStr, v: f64) -> String {
    let mut buf = [0 as c_char; 512];
    // SAFETY: the buffer's length is passed, `fmt` is NUL-terminated and, as every caller's literal, takes one double.
    let n = unsafe { framework::string::c_locale::snprintf_f64(buf.as_mut_ptr(), buf.len(), fmt.as_ptr(), v) };
    buf_to_string(&buf, n)
}

/// Formats `"(%d,%.2f) "` as C's printf does.
fn fmt_int_float(a: i32, b: f64) -> String {
    format!("({a},{}) ", c_double(c"%.2f", b))
}

/// Formats the pair as `"(%.2f,%.2f) "`.
fn fmt_float_float(a: f64, b: f64) -> String {
    format!("({},{}) ", c_double(c"%.2f", a), c_double(c"%.2f", b))
}

/// Formats the value as `"%f"` as C's printf does.
fn fmt_f(a: f64) -> String {
    c_double(c"%f", a)
}

/// Returns the text of the child text-edit window with this ID. Invalid UTF-8 is replaced with U+FFFD. This makes no difference to the integer and float parsing that follows, since both fail on invalid bytes and on U+FFFD alike.
fn text_edit_text(this: &dyn WinInterface, id: u32) -> Option<Vec<u8>> {
    let w = this.get_child_window_from_id(id)?;
    let te = query_text_edit(&*w).unwrap_or_else(|| panic!("InterfaceLookup(cIGZWinTextEdit) of child {id}"));
    Some(te.get_text_string().into_bytes())
}

/// `new VariantValue()`: o seam de `property_view` (falta o VariantInterface concreto no framework).
fn new_variant() -> Rc<dyn VariantInterface> {
    crate::property_view::new_variant()
}

/// The axes passed to the graph by `update_curve_display`, in call order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveAxes {
    /// Major tick spacing for axis 1, computed as `(maxY - minY) / 5.0f`.
    pub tick_y: f32,
    /// SetMajorTickSpacing(0, ..): `(maxX' - minX) / 5.0f`.
    pub tick_x: f32,
    /// Minimum and maximum values of axis 0.
    pub min_x: f32,
    pub max_x: f32,
    /// SetAxisMinValue(1, ..) e SetAxisMaxValue(1, ..).
    pub min_y: f32,
    pub max_y: f32,
}

// ---------------------------------------------------------------------------------------------
// cSCHappinessCurveEntryView
// ---------------------------------------------------------------------------------------------

/// cSCHappinessCurveEntryView (sizeof 0x1a0, CLSID 0x071e971b).
pub struct HappinessCurveEntryView {
    /// The window object, a `Window`.
    pub win: Window,
    /// Fields of the underlying `SCStandardTypeEntryView`.
    pub base: StandardTypeEntryView,
    /// The array of u32 values held by the variant, read by Init.
    pub value: RefCell<Vec<u32>>,
    /// A map from i16 keys to f32 values.
    pub curve: RefCell<BTreeMap<i16, f32>>,
}

impl HappinessCurveEntryView {
    /// Constructor: builds the base view and an empty curve map.
    pub fn new() -> Rc<Self> {
        Self::with_base(Window::default(), StandardTypeEntryView::new())
    }

    /// The constructor's own part over an already-built base.
    pub fn with_base(win: Window, base: StandardTypeEntryView) -> Rc<Self> {
        av_win::win::finish_new(HappinessCurveEntryView {
            win,
            base,
            value: RefCell::new(Vec::new()),
            curve: RefCell::new(BTreeMap::new()),
        })
    }

    /// Forwards to the base `set_value`, which stores the variant. The array of `uint32` that `init` reads is kept there.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        *self.value.borrow_mut() = v.uint32_values();
    }

    /// Add: `x` is parsed from child 650185278, and `y` is parsed from child 650185279 with `AtofEnglishA`, or set to 0.0 if there is no y child. Then `add_point` is called. Without an x child, nothing happens.
    /// Delete: only when the curve has 3 or more points, calls `delete_point(atoi(x))`.
    /// Always returns true.
    pub fn do_button_press(&self, id: u32) -> bool {
        if id == ID_ADD_BUTTON {
            let Some(xs) = text_edit_text(self, ID_X_INPUT) else { return true };
            let x = c_atoi(&xs).trunc::<i16>();
            match text_edit_text(self, ID_Y_INPUT) {
                Some(ys) => {
                    let y = framework::xglobal::parse_float_english(&ys).to_f32_lossy();
                    self.add_point(x, y);
                }
                None => self.add_point(x, 0.0),
            }
        } else if id == ID_DELETE_BUTTON
            && self.curve.borrow().len() >= 3
            && let Some(xs) = text_edit_text(self, ID_X_INPUT)
        {
            self.delete_point(c_atoi(&xs).trunc::<i16>());
        }
        true
    }

    /// The 256 values to insert into the graph, one for each x from 0 to 255. Each is linearly interpolated in f32 between the surrounding points. When x equals the key of the current point, the value of the previous point is used instead. This quirk is kept as-is. Past the last point, the key and value read as 0 and 0.0.
    pub fn curve_values(curve: &BTreeMap<i16, f32>) -> Vec<f32> {
        let nodes: Vec<(i16, f32)> = curve.iter().map(|(&k, &v)| (k, v)).collect();
        let at = |i: usize| -> (i16, f32) { nodes.get(i).copied().unwrap_or((0, 0.0)) };
        let mut prev = 0usize;
        let mut cur = 0usize;
        let mut out = Vec::with_capacity(256);
        for i in 0..256i32 {
            let (ck, cv) = at(cur);
            let (pk, pv) = at(prev);
            let v = if i == i32::from(ck) {
                prev = cur;
                cur += 1;
                pv
            } else {
                ((i - i32::from(pk)).to_f32_lossy()) * (cv - pv) / ((i32::from(ck) - i32::from(pk)).to_f32_lossy()) + pv
            };
            out.push(v);
        }
        out
    }

    /// Updates the value label (child 650185274) with the property value string of a freshly read value. Then redraws the line graph (child 650185277): removes all series, sets one series, inserts the 256 values from `curve_values`, and completes the redraw.
    pub fn update_curve_display(&self) {
        if let Some(w) = self.get_child_window_from_id(ID_VALUE_LABEL) {
            let mut s = EngineString::new();
            let v = new_variant();
            self.get_value(&*v);
            PropertyView::get_property_value_str(self.base.property_id.get(), &*v, &mut s);
            let _t = query_text(&*w).expect("InterfaceLookup(cIGZWinText)");
            w.set_caption(s.as_str());
        }
        let Some(w) = self.get_child_window_from_id(ID_GRAPH) else { return };
        let g = query_line_graph(&*w).expect("InterfaceLookup(cIGZLineGraph)");
        g.remove_all_series();
        g.set_series_count(1);
        g.insert_series(0);
        for v in Self::curve_values(&self.curve.borrow()) {
            g.insert_data(v, 0, u32::MAX);
        }
        g.complete_redraw(None);
    }

    /// Stores the point only if `x` is in 0..=255 (read as unsigned) and `y` is not above 30 or below 0. NaN passes this check. Then updates the curve display.
    pub fn add_point(&self, x: i16, y: f32) {
        let d = f64::from(y);
        if (x.cast_unsigned()) <= 255 && !(d > 30.0) && !(d < 0.0) {
            self.curve.borrow_mut().insert(x, y);
            self.update_curve_display();
        }
    }

    /// Removes the point at `x` if `x` is in 0..=255 (read as unsigned). The curve display is redrawn only if a point was removed.
    pub fn delete_point(&self, x: i16) {
        if (x.cast_unsigned()) <= 255 {
            let removed = self.curve.borrow_mut().remove(&x).is_some();
            if removed {
                self.update_curve_display();
            }
        }
    }

    /// Packs a point into a `u32`. The key goes in the high 16 bits. The low 16 bits hold the value times 100, rounded to the nearest integer with ties to even, using the f32 rounding trick.
    pub fn pack_point(key: i16, v: f32) -> u32 {
        let r = (v * 100.0f32 + 12582912.0f32).to_bits() & 0xffff;
        ((i32::from(key) << 16).cast_unsigned()) | r
    }

    /// Builds a new array of the points in map order, packed with `pack_point`, and passes it to the variant as `uint32`s.
    pub fn get_value(&self, v: &dyn VariantInterface) {
        let a: Vec<u32> = self.curve.borrow().iter().map(|(&k, &f)| Self::pack_point(k, f)).collect();
        v.set_uint32_values(&a);
    }

    /// Reads the `uint32` array from the variant, as set by `set_value`. Each entry gives a key from the signed high 16 bits and a value from the signed low 16 bits divided by 100. Each pair is inserted into the map. A later duplicate key overwrites an earlier one, and entries already in the map are kept.
    pub fn load_curve_from_value(&self) {
        let src = self.value.borrow();
        let mut m = self.curve.borrow_mut();
        for &v in src.iter() {
            m.insert((v >> 16) as i16, f32::from(v.trunc::<i16>()) / 100.0f32);
        }
    }

    /// Returns true if already initialised. Otherwise loads the curve from the value, clears flag 0x800, sets flag `0x1_0000`, and builds the window.
    /// Buttons: "Add" at (5, 5), and "Delete" to its right (+10 px). The entries line starts below the buttons, at their height plus 10 px.
    /// Labels "Bar Value:" and "Weight:" each have a line input 10 px to the right (IDs 650185278 and 650185279). A value label (ID 650185274, empty text) is as wide as the window minus 10 px.
    /// A line graph (ID 650185277) fills the window below the entries with a 5 px margin. Axis labels are "Bar Value" and "Weight", and the weight label is rotated. Axis 0 runs from 0 to 255 and axis 1 from 0 to 30. The major tick spacing on axis 1 is 5.0. Symbol and title fonts are set.
    /// Adds the children, updates the curve display, and returns the result of the base window init, which runs only at the end.
    pub fn init_view(&self) -> bool {
        if self.win().flags() & av_win::flags::INITIALIZED != 0 {
            return true;
        }
        self.load_curve_from_value();
        self.set_flag(2048, false);
        self.set_flag(65536, true);
        let button = |id: u32, caption: &str| -> WinRef {
            PropertyView::create_button(0, 0, id, &EngineString::from(caption))
                .expect("createButton (the original does not test)")
        };
        let b = button(ID_ADD_BUTTON, "Add");
        b.win_move_to(5, 5);
        let w_add = b.get_w();
        self.child_add(&b);
        drop(b);
        let b = button(ID_DELETE_BUTTON, "Delete");
        b.win_move_to(w_add + 10, 5);
        let h_del = b.get_h();
        self.child_add(&b);
        drop(b);
        let color = self.base.colors[0].get();
        let empty = EngineString::new();
        let label = |caption: &str| -> WinRef {
            PropertyView::create_label(&EngineString::from(caption), color, None)
                .expect("createLabel (the original does not test)")
        };
        let l = label("Bar Value:");
        let y_in = h_del + 10;
        l.win_move_to(5, y_in);
        let w_in = l.get_w();
        let h_in = l.get_h();
        self.child_add(&l);
        drop(l);
        PropertyView::create_line_input(w_in + 10, y_in, self, ID_X_INPUT, &empty, color);
        let l = label("Weight:");
        let y_out = h_in + y_in + 5;
        l.win_move_to(5, y_out);
        let w_out = l.get_w();
        self.child_add(&l);
        drop(l);
        PropertyView::create_line_input(w_out + 10, y_out, self, ID_Y_INPUT, &empty, color);
        let l = label("");
        l.set_id(ID_VALUE_LABEL);
        let y_val = y_out + (h_in + 5);
        l.win_move_to(5, y_val);
        l.set_w(self.get_w() - 10);
        let h_val = l.get_h();
        self.child_add(&l);
        drop(l);
        let lg = av_win::controls::graph::line::WinLineGraph::new();
        let gw: WinRef = lg.clone();
        gw.set_id(ID_GRAPH);
        gw.set_area(5, y_val + h_val + 5, self.get_w() - 5, self.get_h() - 5);
        let g = query_graph(&*gw).expect("cIGZGraph");
        g.set_axis_label(0, "Bar Value", false);
        g.set_axis_label(1, "Weight", false);
        g.set_axis_label_rotation(1, 1);
        g.set_axis_min_value(0, 0.0);
        g.set_axis_max_value(0, 255.0);
        g.set_axis_min_value(1, 0.0);
        g.set_axis_max_value(1, 30.0);
        g.set_major_tick_spacing(1, 5.0);
        let wcm = av_win::services::wcm().expect("RZ::WCM()");
        lg.set_symbol_font(wcm.system_font(0x6896_3c4c), 0x8000_0000);
        g.set_title_font(wcm.system_font(0xc896_3c5c_u32.cast_signed()), 0x8000_0000);
        drop(g);
        self.child_add(&gw);
        drop(gw);
        drop(lg);
        self.update_curve_display();
        av_win::win::base::init(self)
    }

    /// Formats each stored `uint32` as `"(%d,%.2f) "`, using the signed high 16 bits as the key and the low 16 bits divided by 100 as the value. Each is appended to the output, which is then sent out. Always returns true.
    pub fn get_property_value_string(&self, _id: u32, v: &dyn VariantInterface, out: &mut EngineString) -> bool {
        let mut acc = String::new();
        for e in v.uint32_values() {
            let f = (e & 0xffff).cast_signed().to_f32_lossy() / 100.0f32;
            acc.push_str(&fmt_int_float((e.cast_signed()) >> 16, f64::from(f)));
        }
        *out = EngineString::from_str(&acc);
        true
    }
}

// Dropping the view releases the curve map along with the base's fields.

impl WinInterface for HappinessCurveEntryView {
    av_win::impl_win_plumbing!(win);

    // The interface lookup forwards to the base view's implementation and then to the window's. `AddRef` and `Release` use the window's defaults.

    fn init(&self) -> bool {
        HappinessCurveEntryView::init_view(self)
    }

    /// Locks the drawing surface. If the lock succeeds, fills the area to draw to, then unlocks. Then runs the window's own paint.
    fn on_paint(&self) -> bool {
        let buf = self.win.buffer_to_draw_to_ref().expect("bufferToDrawTo null");
        if buf.lock(0x8001) {
            let area = self.win.area_to_draw_to();
            buf.fill(0, &area, None);
            buf.unlock(0x8001);
        }
        true
    }

    fn on_command(&self, code: u32, button_id: u64) -> bool {
        if code != WIN_CMD_BUTTON {
            return false;
        }
        self.do_button_press(button_id.trunc::<u32>())
    }
}

// ---------------------------------------------------------------------------------------------
// cSCGeneralResponseCurveEntryView
// ---------------------------------------------------------------------------------------------

/// `cSCGeneralResponseCurveEntryView::ResponseCurveData` (8 B).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResponseCurveData {
    pub x: f32,
    pub y: f32,
}

/// cSCGeneralResponseCurveEntryView.
pub struct GeneralResponseCurveEntryView {
    pub win: Window,
    pub base: StandardTypeEntryView,
    /// The array of f32 values held by the variant.
    pub value: RefCell<Vec<f32>>,
    /// A list of `ResponseCurveData`.
    pub points: RefCell<Vec<ResponseCurveData>>,
}

impl GeneralResponseCurveEntryView {
    /// Constructor: builds the base view and an empty vector.
    pub fn new() -> Rc<Self> {
        Self::with_base(Window::default(), StandardTypeEntryView::new())
    }

    /// Builds the view on top of an already-constructed base.
    pub fn with_base(win: Window, base: StandardTypeEntryView) -> Rc<Self> {
        av_win::win::finish_new(GeneralResponseCurveEntryView {
            win,
            base,
            value: RefCell::new(Vec::new()),
            points: RefCell::new(Vec::new()),
        })
    }

    /// Forwards to the base `set_value`, which stores the variant. The array of `f32` that `init` reads is kept there.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        *self.value.borrow_mut() = v.float32_values();
    }

    /// The axes for the general curve, computed in f32. With no points, max is (1, 1) and min is (0, 0). Otherwise, max and min are found over all points.
    /// If max y equals min y, max y is raised by 1.0. If max x equals min x, max x becomes 1.0 + max x.
    /// Min y becomes 0 if it is above 0, otherwise min y times 1.1. Max y is multiplied by 1.1 when positive and by 0.9 otherwise.
    pub fn curve_axes(points: &[ResponseCurveData]) -> CurveAxes {
        let (mut max_x, mut max_y, mut min_x, mut min_y) = (1.0f32, 1.0f32, 0.0f32, 0.0f32);
        if let Some(p0) = points.first() {
            (max_x, max_y, min_x, min_y) = (p0.x, p0.y, p0.x, p0.y);
            for p in &points[1..] {
                max_x = if p.x > max_x { p.x } else { max_x };
                if min_y > p.y {
                    min_y = p.y;
                }
                max_y = if p.y > max_y { p.y } else { max_y };
                min_x = if p.x < min_x { p.x } else { min_x };
            }
        }
        if max_y == min_y {
            max_y += 1.0f32;
        }
        let max_x2 = if max_x == min_x { 1.0f32 + max_x } else { max_x };
        CurveAxes {
            tick_y: (max_y - min_y) / 5.0f32,
            tick_x: (max_x2 - min_x) / 5.0f32,
            min_x,
            max_x: max_x2,
            min_y: if 0.0f32 < min_y { 0.0 } else { min_y * 1.1f32 },
            max_y: max_y * if max_y > 0.0f32 { 1.1f32 } else { 0.9f32 },
        }
    }

    /// Updates the value label (child 650185274) as the happiness view does. Then redraws the scatter graph (child 650185277): removes all series, inserts one series drawn as a line with '+' symbols in black, sets the axes from `curve_axes`, inserts each point, and completes the redraw.
    pub fn update_curve_display(&self) {
        if let Some(w) = self.get_child_window_from_id(ID_VALUE_LABEL) {
            let mut s = EngineString::new();
            let v = new_variant();
            self.get_value(&*v);
            PropertyView::get_property_value_str(self.base.property_id.get(), &*v, &mut s);
            let _t = query_text(&*w).expect("InterfaceLookup(cIGZWinText)");
            w.set_caption(s.as_str());
        }
        let Some(w) = self.get_child_window_from_id(ID_GRAPH) else { return };
        let sg = query_scatter_graph(&*w).expect("InterfaceLookup(cIGZScatterGraph)");
        let g = query_graph(&*w).expect("InterfaceLookup(cIGZGraph)");
        sg.remove_series(u32::MAX);
        sg.insert_series(u32::MAX);
        sg.set_series_line_drawing(true, u32::MAX);
        sg.set_symbol_character(b'+', u32::MAX);
        let gs = av_win::services::gs().expect("cIGZGraphicSystem (GetSystemService 0x73283c)");
        sg.set_series_color(gs.convert_rgb_value_to_native(0, 0, 0), u32::MAX);
        drop(gs);
        let ax = Self::curve_axes(&self.points.borrow());
        g.set_major_tick_spacing(1, ax.tick_y);
        g.set_major_tick_spacing(0, ax.tick_x);
        g.set_axis_min_value(0, ax.min_x);
        g.set_axis_max_value(0, ax.max_x);
        g.set_axis_min_value(1, ax.min_y);
        g.set_axis_max_value(1, ax.max_y);
        let mut i = 0usize;
        loop {
            let Some(&p) = self.points.borrow().get(i) else { break };
            sg.insert_data_xy(p.x, p.y, u32::MAX, u32::MAX);
            i += 1;
        }
        sg.complete_redraw(None);
    }

    /// Reads the texts of the child inputs and parses them as numbers. A missing y input falls back to the x text. Two x values are equal when they differ by less than 1e-5.
    /// Add/Update (650185275): without an x input, returns false. If the curve is empty, the point is appended. Otherwise the first equal point gets the new y. Failing that, the point is inserted before the first point with a larger x, or appended if there is none. Always updates the curve display and returns true.
    /// Delete (650185276): removes the first equal point and updates the display. If any points remain, sets the current point to the one now at that position, or to the previous one if it was last. Returns true. With no equal point, or no x input, returns false.
    /// Previous/Next (IDs 650185280 and 650185281): the first equal point sets the current point to the previous one (the last, if it was first) or to the next one (the first, if it was last). Returns true. With no equal point, returns false.
    /// Any other ID returns false.
    pub fn do_button_press(&self, id: u32) -> bool {
        let id = id.cast_signed();
        let mut text: Vec<u8> = Vec::new();
        let read = |child: u32, text: &mut Vec<u8>| -> bool {
            match text_edit_text(self, child) {
                Some(t) => {
                    *text = t;
                    true
                }
                None => false,
            }
        };
        let same = |px: f32, x: f32| f64::from((px - x).abs()) < 1e-5;
        if id == ID_ADD_BUTTON.cast_signed() {
            if !read(ID_X_INPUT, &mut text) {
                return false;
            }
            let x = atof_a(&text);
            read(ID_Y_INPUT, &mut text);
            let y = atof_a(&text);
            let (x, y) = (x.to_f32_lossy(), y.to_f32_lossy());
            let p = ResponseCurveData { x, y };
            {
                let mut v = self.points.borrow_mut();
                let mut done = false;
                for i in 0..v.len() {
                    if same(v[i].x, x) {
                        v[i].y = y;
                        done = true;
                        break;
                    }
                    if v[i].x > x {
                        v.insert(i, p);
                        done = true;
                        break;
                    }
                }
                if !done {
                    v.push(p);
                }
            }
            self.update_curve_display();
            true
        } else if id == ID_DELETE_BUTTON.cast_signed() {
            if !read(ID_X_INPUT, &mut text) {
                return false;
            }
            let x = atof_a(&text).to_f32_lossy();
            let n = self.points.borrow().len();
            for i in 0..n {
                if same(self.points.borrow()[i].x, x) {
                    self.points.borrow_mut().remove(i);
                    self.update_curve_display();
                    let cur = {
                        let v = self.points.borrow();
                        if v.is_empty() { None } else { Some(if i == v.len() { v[i - 1] } else { v[i] }) }
                    };
                    if let Some(c) = cur {
                        self.set_current_point(c.x, c.y);
                    }
                    return true;
                }
            }
            false
        } else if (id | 1) == ID_NEXT_BUTTON.cast_signed() {
            if !read(ID_X_INPUT, &mut text) {
                return false;
            }
            let x = atof_a(&text).to_f32_lossy();
            let n = self.points.borrow().len().trunc::<i32>();
            let mut i = 0i32;
            while i < self.points.borrow().len().trunc::<i32>() {
                if !same(self.points.borrow()[i.wrap::<usize>()].x, x) {
                    i += 1;
                    continue;
                }
                let j = if id == ID_PREV_BUTTON.cast_signed() {
                    (if i != 0 { i } else { n }) - 1
                } else if n - 1 != i {
                    i + 1
                } else {
                    0
                };
                if j == -1 {
                    break;
                }
                let p = self.points.borrow()[j.wrap::<usize>()];
                self.set_current_point(p.x, p.y);
                return true;
            }
            false
        } else {
            false
        }
    }

    /// Returns true if already initialised. Otherwise clears flag 0x800, sets flag `0x1_0000`, and runs the base window init first (its result is ignored). The points are loaded from the float array in pairs, and an odd trailing value is ignored.
    /// Buttons: "Add/Update" at (5, 5), "Delete" to its right (+10 px), then "Previous" and "Next" to the right of that (+5 px). The entries line starts below the buttons, at their height plus 10 px.
    /// Labels "Input:" and "Output:" each have a line input 10 px to the right (IDs 650185278 and 650185279). A value label (ID 650185274) is as wide as the window minus 10 px.
    /// A scatter graph (ID 650185277) fills the window below the entries with a 5 px margin. It has axis labels "Input" and "Output", black lines, ticks and outline, and grid and tick settings. It uses system fonts for axis labels, symbols and the title, and has one series.
    /// Adds the children, updates the curve display, and always returns true.
    pub fn init_view(&self) -> bool {
        if self.win().flags() & av_win::flags::INITIALIZED != 0 {
            return true;
        }
        self.set_flag(2048, false);
        self.set_flag(65536, true);
        av_win::win::base::init(self);
        {
            let src = self.value.borrow();
            let mut v = self.points.borrow_mut();
            v.resize(src.len() >> 1, ResponseCurveData { x: 0.0, y: 0.0 });
            for (i, p) in v.iter_mut().enumerate() {
                p.x = src[2 * i];
                p.y = src[2 * i + 1];
            }
        }
        let button = |id: u32, caption: &str| -> WinRef {
            PropertyView::create_button(0, 0, id, &EngineString::from(caption))
                .expect("createButton (the original does not test)")
        };
        let b = button(ID_ADD_BUTTON, "Add/Update");
        b.win_move_to(5, 5);
        let w_add = b.get_w();
        self.child_add(&b);
        let b = button(ID_DELETE_BUTTON, "Delete");
        b.win_move_to(w_add + 10, 5);
        self.child_add(&b);
        let w_del = b.get_w();
        let b = button(ID_PREV_BUTTON, "Previous");
        let x_prev = w_del + w_add + 15;
        b.win_move_to(x_prev, 5);
        self.child_add(&b);
        let w_prev = b.get_w();
        let b = button(ID_NEXT_BUTTON, "Next");
        b.win_move_to(x_prev + w_prev + 5, 5);
        self.child_add(&b);
        let h_next = b.get_h();
        drop(b);
        let white = av_win::services::gs()
            .expect("cIGZGraphicSystem (GetSystemService 0x73283c)")
            .convert_rgb_value_to_native(255, 255, 255);
        let color = self.base.colors[0].get();
        let empty = EngineString::new();
        let label = |caption: &str, c: u32| -> WinRef {
            PropertyView::create_label(&EngineString::from(caption), c, None)
                .expect("createLabel (the original does not test)")
        };
        let l = label("Input:", white);
        let y_in = h_next + 10;
        l.win_move_to(5, y_in);
        let w_in = l.get_w();
        let h_in = l.get_h();
        self.child_add(&l);
        drop(l);
        PropertyView::create_line_input(w_in + 10, y_in, self, ID_X_INPUT, &empty, color);
        let l = label("Output:", white);
        let y_out = h_in + y_in + 5;
        l.win_move_to(5, y_out);
        let w_out = l.get_w();
        self.child_add(&l);
        drop(l);
        PropertyView::create_line_input(w_out + 10, y_out, self, ID_Y_INPUT, &empty, color);
        let l = label("", color);
        l.set_id(ID_VALUE_LABEL);
        let y_val = y_out + (h_in + 5);
        l.win_move_to(5, y_val);
        l.set_w(self.get_w() - 10);
        let h_val = l.get_h();
        self.child_add(&l);
        drop(l);
        let black = av_win::services::gs()
            .expect("cIGZGraphicSystem (GetSystemService 0x73283c)")
            .convert_rgb_value_to_native(0, 0, 0);
        let wcm = av_win::services::wcm().expect("RZ::WCM()");
        let font = wcm.system_font(0x6896_3c4c);
        let sg = av_win::controls::graph::scatter::WinScatterGraph::new();
        let gw: WinRef = sg.clone();
        gw.set_id(ID_GRAPH);
        gw.set_area(5, y_val + h_val + 5, self.get_w() - 5, self.get_h() - 5);
        let g = query_graph(&*gw).expect("cIGZGraph");
        g.set_axis_label(0, "Input", false);
        g.set_axis_label(1, "Output", false);
        g.set_axis_label_font(0, font.clone(), black);
        g.set_axis_label_rotation(1, 1);
        g.set_major_tick_usage(0, 1);
        g.set_axis_tick_text_drawing(0, 1);
        g.set_axis_tick_font(0, font.clone(), black);
        g.set_axis_tick_font(1, font.clone(), black);
        g.set_axis_line_color(black);
        g.set_graph_area_outline_color(black);
        g.set_tick_color(black);
        g.set_major_tick_grid_usage(1, 0);
        g.set_major_tick_grid_usage(0, 0);
        sg.set_symbol_font(font, 0x8000_0000);
        g.set_title_font(wcm.system_font(0xc896_3c5c_u32.cast_signed()), 0x8000_0000);
        sg.insert_series(u32::MAX);
        drop(g);
        self.child_add(&gw);
        drop(gw);
        drop(sg);
        self.update_curve_display();
        true
    }

    /// Writes x into the x input (ID 650185278), then y into the y input (ID 650185279), each formatted with `%f`.
    pub fn set_current_point(&self, x: f32, y: f32) {
        let set = |id: u32, v: f32| -> bool {
            let Some(w) = self.get_child_window_from_id(id) else { return false };
            let t = query_text_edit(&*w).expect("InterfaceLookup(cIGZWinTextEdit)");
            t.set_text_string(&fmt_f(f64::from(v)), false);
            true
        };
        if set(ID_X_INPUT, x) {
            set(ID_Y_INPUT, y);
        }
    }

    /// Builds a float array holding the x and y of each point in order, and passes it to the variant as `f32`s.
    pub fn get_value(&self, v: &dyn VariantInterface) {
        let a: Vec<f32> = self.points.borrow().iter().flat_map(|p| [p.x, p.y]).collect();
        v.set_float32_values(&a);
    }

    /// Clears the output, then appends each (x, y) pair formatted as `"(%.2f,%.2f) "`. Always returns true.
    pub fn get_property_value_string(&self, _id: u32, v: &dyn VariantInterface, out: &mut EngineString) -> bool {
        *out = EngineString::new();
        let p = v.float32_values();
        let n = v.get_count() >> 1;
        for i in 0..n as usize {
            let (x, y) = (p[2 * i], p[2 * i + 1]);
            out.append(&fmt_float_float(f64::from(x), f64::from(y)));
        }
        true
    }
}

// Dropping the view releases the vector along with the base's fields.

impl WinInterface for GeneralResponseCurveEntryView {
    av_win::impl_win_plumbing!(win);

    // The interface lookup forwards to the base view's implementation. `AddRef` and `Release` use the window's defaults.

    fn init(&self) -> bool {
        GeneralResponseCurveEntryView::init_view(self)
    }

    /// Paints like the happiness entry view, but fills with the colour returned by `GetFillColor()`.
    fn on_paint(&self) -> bool {
        let buf = self.win.buffer_to_draw_to_ref().expect("bufferToDrawTo null");
        if buf.lock(0x8001) {
            let color = self.get_fill_color();
            let area = self.win.area_to_draw_to();
            buf.fill(color, &area, None);
            buf.unlock(0x8001);
        }
        true
    }

    /// Handles commands sent to the general response curve entry view, taking an unsigned int `code` and an unsigned long `param`.
    fn on_command(&self, code: u32, button_id: u64) -> bool {
        if code != WIN_CMD_BUTTON {
            return false;
        }
        self.do_button_press(button_id.trunc::<u32>())
    }
}

#[cfg(test)]
mod tests;

/// Exercises `Init` and `DoButtonPress` on a real av_win created by `av_win::testing::setup`, asserting the expected values.
#[cfg(test)]
mod tests_init_and_buttons;

#[cfg(test)]
mod tests_curve_text {
    /// Behaviour: the curve texts read as C's "(%d,%.2f) ", "(%.2f,%.2f) " and "%f" print them,
    /// with a decimal point.
    /// Why: the original formats them with `snprintf`, in the "C" locale on an English install.
    #[test]
    fn curve_texts_match_printf() {
        assert_eq!(super::fmt_int_float(-3, 0.125), "(-3,0.12) ");
        assert_eq!(super::fmt_float_float(1.5, -2.0), "(1.50,-2.00) ");
        assert_eq!(super::fmt_f(1234.5), "1234.500000");
    }
}
