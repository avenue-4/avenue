//! A bevelled rectangle or, after `set_shape_poly`, a polygon. The polygon is filled with horizontal lines from per-row scanlines (`build_scanlines`: the sorted x crossings of every row of the area) and outlined edge by edge in the dark or light colour by the edge's direction. The window forwards every message to its parent (mouse coordinates moved by its origin), so it never handles input itself.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::VariantValue;
use framework::math::Rect;

use crate::com::{self, WinObject};
use crate::ids;
use crate::message::{Message, msg};
use crate::script_props::{self, ScriptParam};
use crate::services;
use crate::types::Point;
use crate::win::{self, WinInterface, WinRef, Window, base};
use framework::cast::*;

// ---------------------------------------------------------------------------
// Identifiers and constants
// ---------------------------------------------------------------------------

/// Registers the outline class with the director; instances are created through `create_outline`.
pub const CLSID_GZWIN_OUTLINE: u32 = ids::CLSID_GZWIN_OUTLINE;
/// Querying the outline interface ID (-486283858, 0xE303E5AE) returns the object itself, since the interface is the primary base.
pub const IID_IGZWINOUTLINE: u32 = ids::IID_IGZWINOUTLINE;

/// Outline flags (stored in `flags`), set with `set_flags` and read with `get_flags`.
pub mod outline_flag {
    /// Outline in the dark colour only (script `flat`).
    pub const FLAT: u32 = 0x1;
    /// Dark top/left (rectangle) or dark downward/leftward edges (polygon),
    /// light for the rest (script `sunken`).
    pub const SUNKEN: u32 = 0x2;
    /// The other way round (script `raised`).
    pub const RAISED: u32 = 0x4;
    /// A polygon was set (`SetShapePoly` sets it; GetPolyCount/GetShapePoly).
    pub const POLYGON: u32 = 0x10;
    /// Fill with the window fill colour (script `fill`).
    pub const FILL: u32 = 0x20;
}

/// Defaults: flags 1, dark colour 0, light colour 0xFFFFFFFF, no vertices.
pub const DEFAULT_FLAGS: u32 = outline_flag::FLAT;
pub const DEFAULT_DARK: u32 = 0;
pub const DEFAULT_LIGHT: u32 = 0xFFFF_FFFF;
/// WinOutline ctor: SetColor(1, WCM DefaultColor(-1466548307)) (dark).
pub const COLOR_ID_DARK: i32 = -1466548307;
/// WinOutline ctor: SetColor(2, WCM DefaultColor(144064431)) (light).
pub const COLOR_ID_LIGHT: i32 = 144064431;
/// WinOutline ctor: SetColor(0, WCM DefaultColor(1754677103)) (fill;
/// not among the control manager's defaults, so (0, 0, 0)).
pub const COLOR_ID_FILL: i32 = 1754677103;
/// The bounds start empty at (`i32::MAX`, `i32::MAX`, `i32::MIN`, `i32::MIN`).
pub const EMPTY_BOUNDS: Rect = Rect { left: i32::MAX, top: i32::MAX, right: i32::MIN, bottom: i32::MIN };

/// `SetColor` / `GetColor` indices.
pub mod color_idx {
    /// The Window fill colour.
    pub const FILL: i32 = 0;
    pub const DARK: i32 = 1;
    pub const LIGHT: i32 = 2;
}

/// UI script property IDs (`ControlVocabularyWinOutline` and the common
/// vocabulary) read by `InterpretPropertiesWinOutline`.
pub mod prop {
    /// 0xF005 `style`: every uint32 value ORs a flag (`flat` 1, `sunken` 2,
    /// `raised` 4, `fill` 0x20; `normal` nothing); a non-zero result goes to
    /// `SetFlags`.
    pub const STYLE: u32 = 61445;
    pub const FLAT: u32 = 61449;
    pub const NORMAL: u32 = 61450;
    pub const SUNKEN: u32 = 61451;
    pub const RAISED: u32 = 61452;
    pub const FILL: u32 = 61453;
    /// 0x1100 `colordark` "(r,g,b)" → SetColor(1, …).
    pub const COLOR_DARK: u32 = 4352;
    /// 0x1101 `colorlight` "(r,g,b)" → SetColor(2, …).
    pub const COLOR_LIGHT: u32 = 4353;
    /// 0x1102 `node` "(x,y)": a vertex (at most 32) for `SetShapePoly`.
    pub const NODE: u32 = 4354;
}

/// `InterpretPropertiesWinOutline`: the vertex array holds 32 points
/// (`cmpl $0x1f, %ebx`).
pub const MAX_SCRIPT_NODES: usize = 32;

// ---------------------------------------------------------------------------
// WinOutlineInterface
// ---------------------------------------------------------------------------

/// The outline interface, `WinOutlineInterface`, the primary interface of `WinOutline`.
pub trait WinOutlineInterface {
    /// Sets the outline flags.
    fn set_flags(&self, flags: u32);
    /// Returns the outline flags.
    fn get_flags(&self) -> u32;
    /// Sets the colour at index `idx` from the red, green and blue bytes `r`, `g`, `b`.
    fn set_color(&self, idx: i32, r: u8, g: u8, b: u8);
    /// Gets the colour at index `idx` as red, green and blue, or None for an unknown index
    /// (nothing written).
    fn get_color(&self, idx: i32) -> Option<(u8, u8, u8)>;
    /// Returns the native fill colour from the base window.
    fn outline_get_fill_color(&self) -> u32;
    /// Sets the native fill colour on the base window.
    fn outline_set_fill_color(&self, native: u32);
    /// Sets the dark outline colour from a native value.
    fn set_dark_outline_color(&self, native: u32);
    /// Returns the dark outline colour as a native value.
    fn get_dark_outline_color(&self) -> u32;
    /// Returns the light outline colour as a native value.
    fn get_light_outline_color(&self) -> u32;
    /// Sets the light outline colour from a native value.
    fn set_light_outline_color(&self, native: u32);
    /// Sets the polygon shape from a list of points, taking the `resize` and `exact` flags.
    fn set_shape_poly(&self, points: &[Point], resize: bool, exact: bool) -> bool;
    /// Resizes the window to fit the vertex bounds, with the `exact` flag.
    fn resize_to_fit_vertex_bounds(&self, exact: bool);
    /// Returns the vertex bounds as a rectangle.
    fn get_vertex_bounds(&self) -> Rect;
    /// Returns the number of points in the polygon.
    fn get_poly_count(&self) -> i32;
    /// Returns the polygon's points as a list.
    fn get_shape_poly(&self) -> Vec<Point>;
    /// Returns this outline as its window interface.
    fn as_igz_win(&self) -> &dyn WinInterface;
}
framework::interface_id!(dyn WinOutlineInterface = IID_IGZWINOUTLINE);

// ---------------------------------------------------------------------------
// WinOutline
// ---------------------------------------------------------------------------

/// WinOutline (CLSID 1124328886).
pub struct WinOutline {
    pub win: Window,
    /// Outline option bits, combining the [`outline_flag`] values.
    flags: Cell<u32>,
    /// Colour of the darker outline edge, 0xFFRRGGBB.
    dark: Cell<u32>,
    /// Colour of the lighter outline edge.
    light: Cell<u32>,
    /// The polygon, rotated to start at its topmost
    /// (then leftmost) vertex, window coordinates.
    vertices: RefCell<Vec<Point>>,
    /// Set when the scanlines are current.
    built: Cell<bool>,
    /// The extent of the polygon's vertices (min x, min y, max x, max y).
    bounds: Cell<Rect>,
    /// A list of lists of ints: for each row of the area to draw to, the
    /// polygon's x crossings in ascending order.
    scanlines: RefCell<Vec<Vec<i32>>>,
}

impl WinOutline {
    /// Sets the defaults, then loads the dark, light and fill colours from the window colour manager's default colours through `set_color` (indices 1, 2 and 0). There is no null check on the colour manager; without one the colours keep their defaults.
    pub fn new() -> WinOutline {
        let o = WinOutline {
            win: Window::new(),
            flags: Cell::new(DEFAULT_FLAGS),
            dark: Cell::new(DEFAULT_DARK),
            light: Cell::new(DEFAULT_LIGHT),
            vertices: RefCell::new(Vec::new()),
            built: Cell::new(false),
            bounds: Cell::new(Rect::new(0, 0, 0, 0)),
            scanlines: RefCell::new(Vec::new()),
        };
        if let Some(wcm) = services::wcm() {
            let (r, g, b) = wcm.default_color_rgb(COLOR_ID_DARK);
            o.set_color(color_idx::DARK, r, g, b);
            let (r, g, b) = wcm.default_color_rgb(COLOR_ID_LIGHT);
            o.set_color(color_idx::LIGHT, r, g, b);
            let (r, g, b) = wcm.default_color_rgb(COLOR_ID_FILL);
            o.set_color(color_idx::FILL, r, g, b);
        }
        o
    }

    /// The scanlines (`scanlines`).
    pub fn scanlines(&self) -> Vec<Vec<i32>> {
        self.scanlines.borrow().clone()
    }
    /// Whether the scanlines are built (`built`).
    pub fn scanlines_built(&self) -> bool {
        self.built.get()
    }
    /// The stored vertices.
    pub fn vertices(&self) -> Vec<Point> {
        self.vertices.borrow().clone()
    }
    /// The dark and light colours as stored (`dark`, `light`).
    pub fn outline_colors(&self) -> (u32, u32) {
        (self.dark.get(), self.light.get())
    }

    /// The vector clear of `SetArea` / `SetShapePoly`: every list cleared, the
    /// vector emptied, built = false.
    fn clear_scanlines(&self) {
        self.scanlines.borrow_mut().clear();
        self.built.set(false);
    }

    /// Does nothing if the scanlines are already built or the area has no height. Creates one list per row (resized to the height). For each row, walks every edge (i to j = i + 1, wrapping):
    /// - horizontal edge on the row: adds `min(x_i`, `x_j`) when the vertices before i and after j are both above or both below the row;
    /// - row on i only: adds `x_i` (the edge starting at j adds its own vertex);
    /// - row on j only: adds nothing;
    /// - row strictly between: adds (row - `y_i`) * (`x_j` - `x_i`) / (`y_j` - `y_i`) + `x_i` in 32-bit arithmetic with truncating division.
    ///   Each list is then sorted. Rows count from the top of the window (0); the equality tests compare the row with the zero-extended 32-bit y, so a negative y never matches. A negative height leaves the scanlines unbuilt.
    pub fn build_scanlines(&self) {
        if self.built.get() {
            return;
        }
        let a = self.win.area_to_draw_to();
        let h = i64::from(a.bottom) - i64::from(a.top);
        if h.trunc::<i32>() == 0 {
            return;
        }
        if h < 0 {
            return;
        }
        let rows = h.wrap::<usize>();
        let verts = self.vertices.borrow().clone();
        let mut scan = self.scanlines.borrow_mut();
        scan.resize(rows, Vec::new());
        let count = verts.len().trunc::<i32>();
        for (row, line) in scan.iter_mut().enumerate().take(rows) {
            let r = row.wrap::<i64>();
            let on = |y: i32| r == i64::from(y.cast_unsigned());
            if count > 0 {
                let mut i = 0usize;
                loop {
                    let j = if (i.wrap::<i64>()) < i64::from(count - 1) { i + 1 } else { 0 };
                    let (pi, pj) = (verts[i], verts[j]);
                    if on(pi.y) {
                        if on(pj.y) {
                            let prev = if i == 0 { count.wrap::<usize>() } else { i };
                            let nn = ((i.trunc::<i32>() + 2) % count).wrap::<usize>();
                            let yp = i64::from(verts[prev - 1].y);
                            let yn = i64::from(verts[nn].y);
                            if (r > yp && r > yn) || (r < yp && r < yn) {
                                line.push(if pj.x <= pi.x { pj.x } else { pi.x });
                            }
                        } else {
                            line.push(pi.x);
                        }
                    } else if !on(pj.y) {
                        let (yi, yj) = (i64::from(pi.y), i64::from(pj.y));
                        let outside = (r > yi && r > yj) || (r < yi && r < yj);
                        if !outside {
                            let dx = pj.x.wrapping_sub(pi.x);
                            let num = (row.trunc::<i32>()).wrapping_sub(pi.y).wrapping_mul(dx);
                            let den = pj.y.wrapping_sub(pi.y);
                            line.push(num.wrapping_div(den).wrapping_add(pi.x));
                        }
                    }
                    i += 1;
                    if (i.trunc::<i32>()) >= count {
                        break;
                    }
                }
            }
            line.sort_unstable();
        }
        self.built.set(true);
    }

    /// The (first, second) outline colours for the flags: sunken → (dark,
    /// light), raised → (light, dark), else (dark, dark).
    fn edge_colors(&self) -> (u32, u32) {
        let f = self.flags.get();
        if f & outline_flag::SUNKEN != 0 {
            (self.dark.get(), self.light.get())
        } else if f & outline_flag::RAISED != 0 {
            (self.light.get(), self.dark.get())
        } else {
            (self.dark.get(), self.dark.get())
        }
    }
}

impl Default for WinOutline {
    fn default() -> Self {
        Self::new()
    }
}

/// `new WinOutline()`.
pub fn new_outline() -> Rc<WinOutline> {
    win::finish_new(WinOutline::new())
}

impl WinOutlineInterface for WinOutline {
    fn set_flags(&self, flags: u32) {
        self.flags.set(flags);
    }

    fn get_flags(&self) -> u32 {
        self.flags.get()
    }

    /// Index 0 sets the fill colour from r, g, b directly on the base window; 1 sets the dark colour and 2 the light colour, each as 0xFF000000 | r << 16 | g << 8 | b. Other indices are ignored.
    fn set_color(&self, idx: i32, r: u8, g: u8, b: u8) {
        let packed = 0xFF00_0000 | (u32::from(r)) << 16 | (u32::from(g)) << 8 | u32::from(b);
        match idx {
            color_idx::FILL => <Self as WinInterface>::set_fill_color_rgb3(self, r, g, b),
            color_idx::LIGHT => self.light.set(packed),
            color_idx::DARK => self.dark.set(packed),
            _ => {}
        }
    }

    /// Index 0 returns the fill colour's RGB from the base window; 1 and 2 return the bytes of the dark or light colour.
    fn get_color(&self, idx: i32) -> Option<(u8, u8, u8)> {
        let split = |c: u32| ((c >> 16).trunc::<u8>(), (c >> 8).trunc::<u8>(), c.trunc::<u8>());
        match idx {
            color_idx::FILL => Some(<Self as WinInterface>::get_fill_color_rgb3(self)),
            color_idx::LIGHT => Some(split(self.light.get())),
            color_idx::DARK => Some(split(self.dark.get())),
            _ => None,
        }
    }

    fn outline_get_fill_color(&self) -> u32 {
        <Self as WinInterface>::get_fill_color_native(self)
    }

    fn outline_set_fill_color(&self, native: u32) {
        base::set_fill_color_native(self, native);
    }

    /// Converts the native value to RGB with `convert_native_value_to_rgb`, then sets the dark
    /// index with `set_color`.
    fn set_dark_outline_color(&self, native: u32) {
        let (r, g, b) = services::gs().map_or((0, 0, 0), |gs| gs.convert_native_value_to_rgb(native));
        self.set_color(color_idx::DARK, r, g, b);
    }

    /// Converts the dark colour's bytes to a native value through the graphics service.
    fn get_dark_outline_color(&self) -> u32 {
        let c = self.dark.get();
        services::gs().map_or(0, |gs| {
            gs.convert_rgb_value_to_native((c >> 16).trunc::<u8>(), (c >> 8).trunc::<u8>(), c.trunc::<u8>())
        })
    }

    fn get_light_outline_color(&self) -> u32 {
        let c = self.light.get();
        services::gs().map_or(0, |gs| {
            gs.convert_rgb_value_to_native((c >> 16).trunc::<u8>(), (c >> 8).trunc::<u8>(), c.trunc::<u8>())
        })
    }

    fn set_light_outline_color(&self, native: u32) {
        let (r, g, b) = services::gs().map_or((0, 0, 0), |gs| gs.convert_native_value_to_rgb(native));
        self.set_color(color_idx::LIGHT, r, g, b);
    }

    /// Replaces the vertices and switches to polygon mode, then recomputes the bounds from empty. The array is rotated to start at the topmost-leftmost vertex. If `resize` is set, calls `resize_to_fit_vertex_bounds(exact)`. Then clears and rebuilds the scanlines and invalidates the window. Always returns true.
    fn set_shape_poly(&self, points: &[Point], resize: bool, exact: bool) -> bool {
        let n = points.len();
        self.flags.set(self.flags.get() | outline_flag::POLYGON);
        let mut bounds = EMPTY_BOUNDS;
        let mut first = 0usize;
        for (i, p) in points.iter().enumerate() {
            let f = points[first];
            if p.y < f.y || (p.y == f.y && p.x < f.x) {
                first = i;
            }
            if p.x < bounds.left {
                bounds.left = p.x;
            }
            if p.y < bounds.top {
                bounds.top = p.y;
            }
            if p.x > bounds.right {
                bounds.right = p.x;
            }
            if p.y > bounds.bottom {
                bounds.bottom = p.y;
            }
        }
        self.bounds.set(bounds);
        let mut v = Vec::with_capacity(n);
        for k in 0..n {
            v.push(points[(first + k) % n]);
        }
        *self.vertices.borrow_mut() = v;
        if resize {
            self.resize_to_fit_vertex_bounds(exact);
        }
        self.clear_scanlines();
        self.build_scanlines();
        self.invalidate_self();
        true
    }

    /// When `exact`, sets the size to max(bounds.right, 0) by max(bounds.bottom, 0). Otherwise each dimension is at least the current width and height.
    fn resize_to_fit_vertex_bounds(&self, exact: bool) {
        let b = self.bounds.get();
        let mut r = b.right;
        let w;
        let mut h;
        if exact {
            w = if r < 0 { 0 } else { r };
            h = b.bottom;
        } else {
            if r < self.get_w() {
                r = self.get_w();
            }
            w = if r < 0 { 0 } else { r };
            h = b.bottom;
            if h < self.get_h() {
                h = self.get_h();
            }
        }
        let h = if h < 0 { 0 } else { h };
        self.set_size(w, h);
    }

    fn get_vertex_bounds(&self) -> Rect {
        self.bounds.get()
    }

    /// 4 without a polygon, else the vertex count.
    fn get_poly_count(&self) -> i32 {
        if self.flags.get() & outline_flag::POLYGON == 0 {
            return 4;
        }
        self.vertices.borrow().len().trunc::<i32>()
    }

    /// Without a polygon the corners of the area to draw to, (l, t), (l, b),
    /// (r, b), (r, t); else the stored vertices.
    fn get_shape_poly(&self) -> Vec<Point> {
        if self.flags.get() & outline_flag::POLYGON == 0 {
            let a = self.win.area_to_draw_to();
            return vec![
                Point::new(a.left, a.top),
                Point::new(a.left, a.bottom),
                Point::new(a.right, a.bottom),
                Point::new(a.right, a.top),
            ];
        }
        self.vertices.borrow().clone()
    }

    fn as_igz_win(&self) -> &dyn WinInterface {
        self
    }
}

impl WinInterface for WinOutline {
    // Checks the outline interface ID first, returning the object itself; any other ID is passed to the base window's query.
    crate::win_interface_ids! { WinOutline { dyn WinOutlineInterface } }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::Outline(self))
    }
    crate::impl_win_plumbing!(win);

    /// Without a parent, returns false. Mouse messages (types 7 to 14) have the window's relative origin added to p1 and p2 (32-bit sum, zero-extended). Every message is then passed to the parent's `do_message`.
    fn do_message(&self, m: &mut Message) -> bool {
        let Some(parent) = self.win.parent() else { return false };
        if m.msg_type.wrapping_sub(msg::MOUSE_DOWN_L) <= 7 {
            let x = m.p1.trunc::<u32>();
            m.p1 = u64::from((self.get_l().cast_unsigned()).wrapping_add(x));
            let y = m.p2.trunc::<u32>();
            m.p2 = u64::from((self.get_t().cast_unsigned()).wrapping_add(y));
        }
        parent.do_message(m)
    }

    /// Does nothing for an empty drawing area. Rectangle (no polygon): with FILL, sets the colour to the fill colour's RGB and fills the area; then draws the top and left lines on (l, t, r - 1, b - 1) in the first colour and the right and bottom lines in the second, setting the colour again only when it differs. Polygon: with FILL, requires at least 3 vertices and built scanlines; for each row, sets the fill colour and draws a line between each pair of crossings (equal pairs skipped). Then, when any of FLAT, SUNKEN or RAISED is set, draws every edge in the first colour when it goes down (or left along a row), otherwise in the second. Coordinates are moved by the area's origin. The draw context is used without a null check; rows missing from the scanlines are skipped.
    fn on_paint(&self) -> bool {
        let mut a = self.win.area_to_draw_to();
        let x0 = a.left;
        if a.right == a.left {
            return true;
        }
        let y0 = a.top;
        if a.bottom == a.top {
            return true;
        }
        let Some(dc) = self.win.draw_context_ref() else { return true };
        let mut flags = self.flags.get();
        if flags & outline_flag::POLYGON == 0 {
            if flags & outline_flag::FILL != 0 {
                dc.set_color(self.get_fill_color_rgb());
                dc.fill(&a);
            }
            // The flags are read again here (edge_colors), as after the fill.
            let (first, second) = self.edge_colors();
            a.right = a.right.wrapping_sub(1);
            a.bottom = a.bottom.wrapping_sub(1);
            dc.set_color(first);
            dc.line(a.left, a.top, a.right, a.top);
            dc.line(a.left, a.top, a.left, a.bottom);
            if second != first {
                dc.set_color(second);
            }
            dc.line(a.right, a.top, a.right, a.bottom);
            dc.line(a.left, a.bottom, a.right, a.bottom);
            return true;
        }
        let count = self.vertices.borrow().len();
        if flags & outline_flag::FILL != 0 && count >= 3 && self.built.get() {
            let h = a.bottom.wrapping_sub(y0);
            if h > 0 {
                for row in 0..h {
                    dc.set_color(self.get_fill_color_rgb());
                    let xs = self.scanlines.borrow().get(row.wrap::<usize>()).cloned().unwrap_or_default();
                    let y = y0.wrapping_add(row);
                    for pair in xs.as_chunks::<2>().0 {
                        if pair[0] != pair[1] {
                            dc.line(pair[0].wrapping_add(x0), y, pair[1].wrapping_add(x0), y);
                        }
                    }
                }
                flags = self.flags.get();
            }
        }
        if flags & (outline_flag::FLAT | outline_flag::SUNKEN | outline_flag::RAISED) == 0 {
            return true;
        }
        let verts = self.vertices.borrow().clone();
        let n = verts.len();
        for i in 0..n {
            let pi = verts[i];
            let j = if i == n - 1 { 0 } else { i + 1 };
            let pj = verts[j];
            let use_first = pj.y > pi.y || (pj.y == pi.y && pj.x < pi.x);
            let (first, second) = self.edge_colors();
            dc.set_color(if use_first { first } else { second });
            dc.line(pi.x.wrapping_add(x0), pi.y.wrapping_add(y0), pj.x.wrapping_add(x0), pj.y.wrapping_add(y0));
        }
        true
    }

    /// Only in Avenue (live play): the paint is pure. Hashes everything it reads: the flags (fill, polygon, edge
    /// style), the dark and light edge colours, the polygon's vertices and its scanlines, and the fill colour.
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use crate::controls::paint_hash;
        use std::hash::Hash;
        (self.flags.get(), self.dark.get(), self.light.get(), self.built.get()).hash(h);
        for p in self.vertices.borrow().iter() {
            (p.x, p.y).hash(h);
        }
        self.vertices.borrow().len().hash(h);
        paint_hash::rect(&self.bounds.get(), h);
        self.scanlines.borrow().hash(h);
        self.get_fill_color_rgb().hash(h);
        true
    }

    /// Sets the area on the base window, then clears and rebuilds the scanlines whatever the size.
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        base::set_area(self, l, t, r, b);
        self.clear_scanlines();
        self.build_scanlines();
    }

    /// Sets the native fill colour on the base window.
    fn set_fill_color_native(&self, native: u32) {
        base::set_fill_color_native(self, native);
    }
}

/// The concrete [`WinOutline`] behind a window, when the window is one.
pub fn as_outline(w: &dyn WinInterface) -> Option<&WinOutline> {
    crate::win_class_as!(w, Outline)
}

/// Creates a new default outline window.
// Registered through `add_cls`, whose function-pointer type returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create_outline() -> Option<WinObject> {
    Some(WinObject::Win(new_outline()))
}

/// Registers the outline class with the director, and maps the outline interface ID to `interpret_properties` for script properties.
pub fn register() {
    com::add_cls(CLSID_GZWIN_OUTLINE, create_outline);
    script_props::register_interpreter(IID_IGZWINOUTLINE, interpret_properties);
}

/// Acts only in the pre pass. The `style` values are OR'd into flags, and flags are set when non-zero. `colordark` and `colorlight` set colours 1 and 2 from r, g, b. The `node` strings are read in order (at most 32) in the `(x,y)` format with no validation: an unparsed coordinate keeps the previous node's value, and 0 for the first node. If there are any nodes, calls `set_shape_poly(n, nodes, true, true)`.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(outline) = as_outline(win.as_win()) else { return };
    if !pre {
        return;
    }
    let mut style = 0u32;
    for (id, v) in params {
        if *id != prop::STYLE {
            continue;
        }
        if let Some(VariantValue::Uint32(s)) = v {
            match *s {
                prop::FLAT => style |= outline_flag::FLAT,
                prop::SUNKEN => style |= outline_flag::SUNKEN,
                prop::RAISED => style |= outline_flag::RAISED,
                prop::FILL => style |= outline_flag::FILL,
                _ => {}
            }
        }
    }
    if style != 0 {
        outline.set_flags(style);
    }
    if let Some((r, g, b)) = script_props::get_property_color(params, prop::COLOR_DARK) {
        outline.set_color(color_idx::DARK, r, g, b);
    }
    if let Some((r, g, b)) = script_props::get_property_color(params, prop::COLOR_LIGHT) {
        outline.set_color(color_idx::LIGHT, r, g, b);
    }
    let mut nodes: Vec<Point> = Vec::new();
    let (mut x, mut y) = (0i32, 0i32);
    for (k, (id, v)) in params.iter().enumerate() {
        if *id == prop::NODE
            && let Some(VariantValue::String(s)) = v
        {
            let vals = script_props::scan_ints(s);
            if let Some(&vx) = vals.first() {
                x = vx;
            }
            if let Some(&vy) = vals.get(1) {
                y = vy;
            }
            nodes.push(Point::new(x, y));
        }
        if k + 1 < params.len() && nodes.len() >= MAX_SCRIPT_NODES {
            break;
        }
    }
    if !nodes.is_empty() {
        outline.set_shape_poly(&nodes, true, true);
    }
}
