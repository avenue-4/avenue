use av_iface::msg::{self, MessageId, MessageServer2Ext as _, match_msg};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::ffi::c_char;
use std::rc::{Rc, Weak};

use av_iface::*;
use av_win::controls::value_support::Timer;
use av_win::win::{WinInterface, WinRef, Window};

// ---------------------------------------------------------------------------------------------
// (anonymous namespace)::cCityDrawingOrderSort
// ---------------------------------------------------------------------------------------------

/// `a` and `b` are the first three fields: `x`, `y`, and the size exponent `s`. Orders by `x + y + (1 << s)` (smaller first), breaking ties by smaller `x`. Uses 32-bit wrapping arithmetic, with the shift count masked as x86 `shl` does.
pub fn city_drawing_order_less(a: &[i32; 3], b: &[i32; 3]) -> bool {
    let ax = a[0];
    let span = 1i32.wrapping_shl(a[2].cast_unsigned());
    let bx = b[0];
    let diff = (-1i32)
        .wrapping_shl(b[2].cast_unsigned())
        .wrapping_add(a[1].wrapping_add(ax).wrapping_add(span).wrapping_sub(bx).wrapping_sub(b[1]));
    if diff < 0 {
        return true;
    }
    (ax < bx) && (diff == 0)
}

// ---------------------------------------------------------------------------------------------
// RegionalTerrainMap
// ---------------------------------------------------------------------------------------------

/// The flat terrain of the regional view: a single altitude, no water.
/// Window ID of the region screen, set when the screen is constructed.
pub const REGION_SCREEN_WINDOW_ID: u32 = 0xea659793;

pub struct RegionalTerrainMap {
    #[allow(
        dead_code,
        reason = "the self handle the original's InterfaceLookup hands out; nothing in the port reads it yet"
    )]
    me: Weak<Self>,
    st: RefCell<RegionalTerrainMapState>,
}

/// Plain-data members of `RegionalTerrainMap`, kept in one `Send + Sync` struct behind `st`.
#[derive(Clone)]
struct RegionalTerrainMapState {
    /// The height of every vertex.
    altitude: f32,
    sea_level: f32,
    cell_count_x: i32,
    cell_count_z: i32,
    /// Number of vertices per row.
    vertex_row: i32,
    cell_width: f32,
    initialized: bool,
}

const _: () = {
    const fn plain<T: Send + Sync>() {}
    plain::<RegionalTerrainMapState>();
};

crate::plain_state::plain_state_accessors!(RegionalTerrainMap, st, {
    altitude / put_altitude: f32,
    sea_level / put_sea_level: f32,
    cell_count_x / put_cell_count_x: i32,
    cell_count_z / put_cell_count_z: i32,
    vertex_row / put_vertex_row: i32,
    cell_width / put_cell_width: f32,
    initialized / put_initialized: bool,
});

impl RegionalTerrainMap {
    /// The binary does not have this class's constructor in this sheet: whoever creates it fills in the fields.
    pub fn new(
        altitude: f32,
        sea_level: f32,
        cell_count_x: i32,
        cell_count_z: i32,
        vertex_row: i32,
        cell_width: f32,
    ) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(RegionalTerrainMapState {
                altitude: altitude,
                sea_level: sea_level,
                cell_count_x: cell_count_x,
                cell_count_z: cell_count_z,
                vertex_row: vertex_row,
                cell_width: cell_width,
                initialized: false,
            }),
        })
    }
}
// Drop has nothing extra to clean up; only the reference-counted field is released.

/// Uses the float magic-number trick: `v - 0.5 + 2^23*1.5` read as an integer yields round-half-even(v - 0.5); if `v` is exactly the next integer, that one.
fn grid_floor(v: f32) -> i32 {
    let bits = ((v + -0.5f32) + 12582912.0f32).to_bits().cast_signed();
    let lo = bits.wrapping_sub(1262485504);
    let hi = bits.wrapping_sub(1262485503);
    if v == hi.to_f32_lossy() { hi } else { lo }
}

impl Object for RegionalTerrainMap {
    // Exposes the COM faces declared for this class in the skeleton spec. AddRef/Release use the default unknown behaviour with no extra side effects.
    framework::interfaces! { RegionalTerrainMap {
        dyn Object,
        dyn TerrainMapInterface,
    } }
}

impl TerrainMapInterface for RegionalTerrainMap {
    fn init(&self) -> bool {
        self.put_initialized(true);
        true
    }
    fn shutdown(&self) -> bool {
        self.put_initialized(false);
        true
    }
    fn is_initialized(&self) -> bool {
        self.initialized()
    }
    fn cell_width(&self) -> f32 {
        self.st.borrow().cell_width
    }
    fn cell_count_x(&self) -> i32 {
        self.st.borrow().cell_count_x
    }
    fn cell_count_z(&self) -> i32 {
        self.st.borrow().cell_count_z
    }
    /// Vertex index: `z * 0x24 + x`, with rows 0x24 (36) entries wide.
    fn get_vert_index(&self, x: i32, z: i32) -> i32 {
        z.wrapping_mul(self.vertex_row()).wrapping_add(x)
    }
    /// Splits a vertex index into x (remainder) and z (quotient) using signed division by 0x24.
    fn get_vertex(&self, i: i32, x: &mut i32, z: &mut i32) {
        let r = self.vertex_row();
        *x = i.wrapping_rem(r);
        *z = i.wrapping_div(r);
    }
    fn location_is_in_bounds(&self, x: f32, z: f32) -> bool {
        if x >= 0.0 && z >= 0.0 {
            let w = self.cell_width();
            let cell_x = x / w;
            if self.cell_count_x().to_f32_lossy() > cell_x {
                let cell_z = z / w;
                return self.cell_count_z().to_f32_lossy() > cell_z;
            }
            return false;
        }
        false
    }
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        self.altitude()
    }
    fn get_altitude_by_index(&self, _i: i32) -> f32 {
        self.altitude()
    }
    fn get_altitude_at_vertex(&self, _x: i32, _z: i32) -> f32 {
        self.altitude()
    }
    /// Fills `out` with altitudes over rows `top..bottom` (end exclusive) and columns `left..=right` (end inclusive), stepping `row` per row and `col` per column.
    fn get_altitudes(&self, r: &GridRect<i32>, out: &mut [f32], row: i64, col: i64) {
        fill_rect(r, out, row, col, self.altitude());
    }
    /// Same iteration as `GetAltitudes`, writing 0 for each entry (no water).
    fn get_water_depths(&self, r: &GridRect<i32>, out: &mut [f32], row: i64, col: i64) {
        fill_rect(r, out, row, col, 0.0);
    }
    fn get_cell_corner_altitudes(&self, _x: u32, _z: u32, out: &mut [f32; 4]) {
        let v = self.altitude();
        *out = [v, v, v, v];
    }
    fn get_max_surface_level(&self, _x: u32, _z: u32) -> f32 {
        self.altitude()
    }
    fn get_altitude_at_nearest_grid(&self, _x: f32, _z: f32) -> f32 {
        self.altitude()
    }
    fn get_altitude_check_sum(&self, _r: &GridRect<i32>) -> f32 {
        0.0
    }
    fn min_height(&self) -> f32 {
        self.altitude()
    }
    fn max_height(&self) -> f32 {
        self.altitude()
    }
    fn min_allowed_height(&self) -> f32 {
        0.0
    }
    fn max_allowed_height(&self) -> f32 {
        1023.0
    }
    /// Cell index: `floor(z / w) * 0x24 + floor(x / w)`, with the floors computed via [`grid_floor`].
    fn get_terrain_grid_index(&self, x: f32, z: f32) -> i32 {
        let row = grid_floor(z / self.cell_width()).wrapping_mul(self.vertex_row());
        grid_floor(x / self.cell_width()).wrapping_add(row)
    }
    /// Face normal is always (0, 1, 0).
    fn get_face_normal(&self, _x: f32, _z: f32, n: &mut Vector3) {
        set_up(n);
    }
    /// Lerped normal is always (0, 1, 0).
    fn get_lerped_normal(&self, _x: f32, _z: f32, n: &mut Vector3) {
        set_up(n);
    }
    /// Vertex normal is always (0, 1, 0).
    fn get_vertex_normal(&self, _x: u32, _z: u32, n: &mut Vector3) {
        set_up(n);
    }
    fn get_sea_level(&self) -> f32 {
        self.sea_level()
    }
    fn get_water_level_by_index(&self, _i: i32) -> f32 {
        0.0
    }
    fn get_water_level_xz(&self, _x: f32, _z: f32) -> f32 {
        0.0
    }
    fn get_lerped_water_level(&self, _x: f32, _z: f32) -> f32 {
        0.0
    }
    fn get_water_depth_at_vertex(&self, _x: i32, _z: i32) -> f32 {
        0.0
    }
    fn cell_has_water(&self, _x: u32, _z: u32) -> bool {
        false
    }
    fn cell_has_land(&self, _x: u32, _z: u32) -> bool {
        true
    }
    fn is_land_vertex(&self, _x: u32, _z: u32) -> bool {
        true
    }
    fn is_water_vertex(&self, _x: u32, _z: u32) -> bool {
        false
    }
    fn is_sea_vertex(&self, _x: u32, _z: u32) -> bool {
        false
    }
    fn are_sea_vertices(&self, _r: &GridRect<i32>) -> bool {
        false
    }
}

/// `(*(u64*)n = 0x3f80000000000000, n->z = 0)`: x 0, y 1, z 0.
fn set_up(n: &mut Vector3) {
    n.x = 0.0;
    n.y = 1.0;
    n.z = 0.0;
}

/// Shared fill loop for the altitude and water-depth lookups.
fn fill_rect(r: &GridRect<i32>, out: &mut [f32], row: i64, col: i64, v: f32) {
    let mut y = r.y1;
    if y >= r.y2 {
        return;
    }
    let mut base = 0i64;
    loop {
        if r.x1 <= r.x2 {
            let mut x = r.x1.wrapping_sub(1);
            let mut p = base;
            loop {
                out[p.wrap::<usize>()] = v;
                x = x.wrapping_add(1);
                p += col;
                if x >= r.x2 {
                    break;
                }
            }
        }
        y = y.wrapping_add(1);
        base += row;
        if y >= r.y2 {
            break;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// RegionalTerrainView
// ---------------------------------------------------------------------------------------------

/// The regional terrain view: a 3D view object as its base, plus the regional terrain's
/// rectangle.
pub struct RegionalTerrainView {
    #[allow(
        dead_code,
        reason = "the self handle the original's InterfaceLookup hands out; nothing in the port reads it yet"
    )]
    me: Weak<Self>,
    /// The packed render state.
    pub render_state: ::av_scene3d::packed_render_state::PackedRenderStateBits,
}

impl Default for RegionalTerrainView {
    fn default() -> Self {
        Self::new()
    }
}

impl RegionalTerrainView {
    /// Starts with zeroed state and a render state packed with (1, 1, 1, 0, 1, 0, 0, 7, 0, 1, -1, -1.0f, -1, -1).
    /// This plain constructor does not take the COM self pointer; the COM object is created by [`RegionalTerrainView::new_rc`].
    pub fn new() -> Self {
        Self::with_me(Weak::new())
    }

    /// Allocates the 32-byte COM object with the same initialisation as the plain constructor, using the COM self pointer.
    pub fn new_rc() -> Rc<Self> {
        Rc::new_cyclic(|me| Self::with_me(me.clone()))
    }

    fn with_me(me: Weak<Self>) -> Self {
        let mut render_state = ::av_scene3d::packed_render_state::PackedRenderStateBits::default();
        render_state.pack_render_state(true, true, true, false, true, 0, false, 7, 0, 1, -1, -1.0, -1, -1);
        Self { me, render_state }
    }

    /// Draws a quad from (0, `MinHeight`, 0) to (`CellCountX` * `CellWidth`, `MinHeight`, `CellCountZ` * `CellWidth`) over the terrain map, in colour 0xff400000.
    /// Uses a 4-vertex buffer (format 1) drawn as primitive type 6.
    /// The terrain map is not checked for null; a null map falls through.
    pub fn update(&self, dc: &DrawContext) -> bool {
        let tm = ctx().terrain_map();
        self.update_with(dc, &*tm)
    }

    /// Body of the update, taking the draw context and terrain map as parameters.
    /// Calls happen in this order: set render state, read min height, cell count X, cell width, cell count Z, cell width.
    /// Counts are converted as signed integers, and the product of cell width and count is computed in f32.
    pub fn update_with(&self, dc: &dyn RegionalTerrainDrawContext, tm: &dyn TerrainMapInterface) -> bool {
        dc.set_render_state(&self.render_state);
        let h = tm.min_height();
        let cx = tm.cell_count_x().to_f32_lossy();
        let x = tm.cell_width() * cx;
        let cz = tm.cell_count_z().to_f32_lossy();
        let z = tm.cell_width() * cz;
        const COLOR: u32 = 0xff40_0000;
        let v: [u32; 16] = [
            0,
            h.to_bits(),
            0,
            COLOR,
            0,
            h.to_bits(),
            z.to_bits(),
            COLOR,
            x.to_bits(),
            h.to_bits(),
            z.to_bits(),
            COLOR,
            x.to_bits(),
            h.to_bits(),
            0,
            COLOR,
        ];
        // The buffer stays alive until DrawPrims (the driver keeps the pointer).
        // SAFETY: `v` (4 vertices of the format) stays alive until the DrawPrims right below.
        unsafe { dc.set_vertex_buffer(1, 4, v.as_ptr().cast::<u8>()) };
        dc.draw_prims(6, 0, 4);
        true
    }
}

/// Draw-context operations used by the regional terrain view update, implemented by `::av_scene3d::draw_context::DrawContext`.
pub trait RegionalTerrainDrawContext {
    /// Applies a packed render state to the draw context.
    fn set_render_state(&self, state: &::av_scene3d::packed_render_state::PackedRenderStateBits);
    /// Binds vertex data of the given format and count to the draw context.
    /// # Safety
    /// `data` must stay valid until the draw that reads it.
    unsafe fn set_vertex_buffer(&self, format: u32, count: u32, vertices: *const u8);
    /// Draws `count` primitives of type `prim`, starting at `first`.
    fn draw_prims(&self, prim: u32, first: i32, count: i32);
}

impl RegionalTerrainDrawContext for ::av_scene3d::draw_context::DrawContext {
    fn set_render_state(&self, state: &::av_scene3d::packed_render_state::PackedRenderStateBits) {
        ::av_scene3d::draw_context::DrawContext::set_render_state(self, state);
    }
    unsafe fn set_vertex_buffer(&self, format: u32, count: u32, vertices: *const u8) {
        // SAFETY: forwards this method's own contract (`data` holds `count` vertices and stays alive until DrawPrims).
        unsafe { ::av_scene3d::draw_context::DrawContext::set_vertex_buffer(self, format, count, vertices) }
    }
    fn draw_prims(&self, prim: u32, first: i32, count: i32) {
        ::av_scene3d::draw_context::DrawContext::draw_prims(self, prim, first, count);
    }
}
// Dropping the view only tears down the base COM object; no extra cleanup.

impl Object for RegionalTerrainView {
    // The view answers only the base unknown interface.
    // AddRef and Release have no side effects and use the defaults.
    framework::interfaces! { RegionalTerrainView {
        dyn Object,
    } }
}

impl ViewObject3DInterface for RegionalTerrainView {
    /// Entry point for the update; see [`RegionalTerrainView::update`].
    fn update(&self, draw_context: &DrawContext) -> bool {
        RegionalTerrainView::update(self, draw_context)
    }
    /// Ignores its arguments and always returns 0.
    fn pick(&self, _a0: &Vector3, _a1: &Vector3, _a2: Option<&DrawContext>, _a3: Option<&mut [f32; 3]>) -> bool {
        false
    }
}

// ---------------------------------------------------------------------------------------------
// WinRegion3DView
// ---------------------------------------------------------------------------------------------

/// The 3D region view: the window base, and the renderer.
pub struct WinRegion3DView {
    pub base: Window,
    /// The renderer, held as a shared reference.
    pub renderer: RefCell<Option<Rc<dyn Render3DInterface>>>,
}

impl WinRegion3DView {
    pub fn new() -> Rc<Self> {
        av_win::win::finish_new(Self { base: Window::new(), renderer: RefCell::new(None) })
    }
}

impl WinRegion3DView {
    /// Paints the 3D region view: suspends the draw context, draws through the stored renderer, then resumes. Always returns true.
    /// Calls are not null-checked; a missing renderer skips the draw call.
    pub fn paint_with(&self, dc: Option<&Rc<dyn av_win::draw::DrawContextInterface>>) -> bool {
        if let Some(dc) = dc {
            dc.suspend();
        }
        let r = self.renderer.borrow().clone();
        if let Some(r) = r {
            r.draw();
        }
        if let Some(dc) = dc {
            dc.resume();
        }
        true
    }
}

impl WinInterface for WinRegion3DView {
    av_win::impl_win_plumbing!(base);
    /// Installs the renderer, taking a reference on the new one and releasing the old, then initialises the base window.
    fn init(&self) -> bool {
        let r = ctx().try_renderer();
        let same = match (&*self.renderer.borrow(), &r) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            *self.renderer.borrow_mut() = r;
        }
        av_win::win::base::init(self.as_win())
    }
    /// Releases the renderer and shuts down the base window.
    fn shutdown(&self) -> bool {
        let r = self.renderer.borrow_mut().take();
        drop(r);
        av_win::win::base::shutdown(self.as_win())
    }
    /// Suspends the draw context, draws through the renderer, then resumes the context.
    fn on_paint(&self) -> bool {
        self.paint_with(self.base.draw_context_ref().as_ref())
    }
}
// Releases the renderer if one is held, then tears down the base window.

// ---------------------------------------------------------------------------------------------
// WinRegionScroll
// ---------------------------------------------------------------------------------------------

/// ID of the scroll arrow window (OnMouseDownR/UpR, `SetMouseScroll`: 1223247284).
pub const ID_SCROLL_ARROW: u32 = 0x48e9_45b4;
/// Default cursor (Init and the dead zone of `OnMouseMove`: -1029278036).
pub const CURSOR_SCROLL_DEFAULT: u32 = 0xc2a6_76ac;

/// The region scroll window, built on a window base.
pub struct WinRegionScroll {
    pub base: Window,
    st: RefCell<RegionScrollState>,
    /// The buffer of the arrow.
    pub arrow_buffer: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// A timer (4).
    pub timer: RefCell<Timer>,
}

/// Plain-data members of `WinRegionScroll`, kept in one `Send + Sync` struct behind `st`.
#[derive(Clone)]
struct RegionScrollState {
    /// The ID of the current cursor.
    cursor_id: u32,
    /// Where the right button went down.
    mouse_down: (i32, i32),
    /// Scroll of the frame.
    scroll: [f32; 2],
    /// Speed.
    velocity: [f32; 2],
    /// Mouse vector.
    mouse_vector: [f32; 2],
    /// Keyboard vector.
    key_vector: [f32; 2],
    /// Edge step (300.0).
    edge_step: f32,
    /// Whether a scroll is in progress (the start message has already gone out).
    scrolling: bool,
    /// Set when mouse scrolling is on.
    mouse_scroll: bool,
    /// Dead zone radius (10).
    dead_radius: u32,
    /// Maximum radius (32).
    max_radius: u32,
    /// Velocity factor (5.0): a released scroll slows down by this many times its last speed per second, so it
    /// eases out to a stop in 1/5 of a second.
    velocity_scale: f32,
    /// Divisor (3.0).
    speed_divisor: f32,
    /// Exists only in Avenue (live play): the platform clock at the last paint, in nanoseconds (0: none yet). Never
    /// read in deterministic runs.
    live_paint_ns: u64,
    /// Exists only in Avenue (live play): the fraction of 1/256 pixel each axis's step left over, carried to the next
    /// paint so a slow scroll at a high frame rate still moves.
    step_remainder: [f32; 2],
}

const _: () = {
    const fn plain<T: Send + Sync>() {}
    plain::<RegionScrollState>();
};

crate::plain_state::plain_state_accessors!(WinRegionScroll, st, {
    cursor_id / put_cursor_id: u32,
    mouse_down / put_mouse_down: (i32, i32),
    scroll / put_scroll: [f32; 2],
    velocity / put_velocity: [f32; 2],
    mouse_vector / put_mouse_vector: [f32; 2],
    key_vector / put_key_vector: [f32; 2],
    edge_step / put_edge_step: f32,
    scrolling / put_scrolling: bool,
    mouse_scroll / put_mouse_scroll: bool,
    dead_radius / put_dead_radius: u32,
    max_radius / put_max_radius: u32,
    velocity_scale / put_velocity_scale: f32,
    speed_divisor / put_speed_divisor: f32,
    live_paint_ns / put_live_paint_ns: u64,
    step_remainder / put_step_remainder: [f32; 2],
});

/// `OnMouseMove::sCursorMap` (3x3, [row y][column x]).
pub const SCROLL_CURSOR_MAP: [[u32; 3]; 3] = SCROLL_CURSOR_MAP_DATA;

impl WinRegionScroll {
    /// Creates the region scroll window as a shared reference-counted handle.
    pub fn new() -> Rc<Self> {
        av_win::win::finish_new(Self::new_unattached())
    }

    /// Fields start at zero except for these initial values, in field order: 300.0, 10, 32, 5.0 and 3.0.
    /// The timer counts milliseconds.
    pub fn new_unattached() -> Self {
        Self {
            base: Window::new(),
            st: RefCell::new(RegionScrollState {
                cursor_id: 0,
                mouse_down: (0, 0),
                scroll: [0.0; 2],
                velocity: [0.0; 2],
                mouse_vector: [0.0; 2],
                key_vector: [0.0; 2],
                edge_step: f32::from_bits(1133903872),
                scrolling: false,
                mouse_scroll: false,
                dead_radius: 10,
                max_radius: 32,
                velocity_scale: 5.0,
                speed_divisor: 3.0,
                live_paint_ns: 0,
                step_remainder: [0.0; 2],
            }),
            arrow_buffer: RefCell::new(None),
            timer: RefCell::new(Timer::new(4)),
        }
    }

    /// Stores the mouse point and turns on scroll mode.
    /// Without an arrow, loads the arrow bitmap (magenta, 255/0/255, set as transparent colour) and keeps it with a reference; if loading fails, returns.
    /// Then creates the arrow window, centres it on the point using integer halving of width and height, sets window flags (clears 2, sets 0x200000 and 4), shows it and adds it as a child.
    /// If adding the child fails, the window is destroyed; otherwise it is brought to the front.
    pub fn set_mouse_scroll(&self, x: i32, y: i32) {
        self.put_mouse_down((x, y));
        self.put_mouse_scroll(true);
        if self.arrow_buffer.borrow().is_none() {
            let sl = ::av_lib::sl_buffer::SLBuffer::from_ids(0x856d_dbac, 0x46a0_06b0, 0x094a_c99a, 1, false);
            if let Some(b) = sl.buffer.clone() {
                *self.arrow_buffer.borrow_mut() = Some(b.clone());
                let c = b.convert_rgb_value_to_native(255, 0, 255);
                b.set_transparency(c);
            }
            drop(sl);
            if self.arrow_buffer.borrow().is_none() {
                return;
            }
        }
        let b = self.arrow_buffer.borrow().clone().expect("arrow +0x188");
        let a = b.get_buffer_area();
        let (left, top, right, bottom) = (a.left, a.top, a.right, a.bottom);
        let (mouse_x, mouse_y) = self.mouse_down();
        let Some(wcm) = av_win::services::wcm() else { return };
        let gb: Rc<dyn av_win::draw::BufferInterface> = Rc::new(av_win::graphic_bind::GBuf(b));
        let Some(w) = wcm.create_win_bmp(ID_SCROLL_ARROW, Some(gb), true) else { return };
        let half_w = (right.wrapping_sub(left) / 2).wrapping_neg();
        let half_h = (bottom.wrapping_sub(top) / 2).wrapping_neg();
        let win_bottom = bottom.wrapping_add(half_h).wrapping_add(mouse_y);
        let win_top = half_h.wrapping_add(top).wrapping_add(mouse_y);
        let win_right = right.wrapping_add(half_w).wrapping_add(mouse_x);
        let win_left = half_w.wrapping_add(left).wrapping_add(mouse_x);
        w.set_area(win_left, win_top, win_right, win_bottom);
        w.set_flag(2, false);
        w.set_flag(0x200000, true);
        w.set_flag(4, true);
        w.show_window();
        if self.child_add(&w) {
            self.child_to_front(&w);
        } else if let Some(wm) = self.get_window_manager() {
            wm.destroy_window(&w);
        }
    }

    /// Looks up the cursor with this id in the window manager's cursor manager; if found, stores it as the current cursor and applies it to the window.
    pub fn set_cursor_by_id(&self, id: u32) {
        let Some(wm) = av_win::services::wm() else { return };
        let Some(cm) = wm.get_cursor_manager() else { return };
        let Some(c) = cm.get_cursor(id) else { return };
        self.put_cursor_id(id);
        self.set_cursor(Some(c), true);
    }

    /// Computes the scroll direction for a mouse position and stores the resulting vector.
    /// Returns the cursor ids that would be requested, in order, without applying them.
    pub fn mouse_move_vector(&self, x: i32, y: i32) -> Vec<u32> {
        let (dx0, dy0) = self.mouse_down();
        let dx = x.wrapping_sub(dx0).to_f32_lossy();
        let dy = y.wrapping_sub(dy0).to_f32_lossy();
        let dist_sq = dx * dx + dy * dy;
        let r = self.dead_radius();
        if !(dist_sq >= r.wrapping_mul(r).to_f32_lossy()) {
            self.put_mouse_vector([0.0, 0.0]);
            return vec![CURSOR_SCROLL_DEFAULT, CURSOR_SCROLL_DEFAULT];
        }
        let dist = dist_sq.sqrt();
        let max_r = self.max_radius().to_f32_lossy();
        let speed = ((if max_r < dist { max_r } else { dist }) - r.to_f32_lossy()) / self.speed_divisor();
        let scale = (if 1.0f32 > speed { 1.0f32 } else { speed }) / dist;
        self.put_mouse_vector([scale * dx, scale * dy]);
        let pos_edge = (r.cast_signed()).to_f32_lossy();
        let neg_edge = (r.wrapping_neg().cast_signed()).to_f32_lossy();
        let col = usize::from(dx >= pos_edge) + usize::from(dx >= neg_edge);
        let row = usize::from(dy >= neg_edge) + usize::from(dy >= pos_edge);
        vec![SCROLL_CURSOR_MAP[row][col]]
    }
}

impl Drop for WinRegionScroll {
    /// Shuts the window down; the rest is handled by the base window.
    fn drop(&mut self) {
        WinInterface::shutdown(self);
    }
}

impl WinInterface for WinRegionScroll {
    av_win::impl_win_plumbing!(base);
    /// If already started, returns true.
    /// Otherwise initialises the base window, sets cursor 0xc2a676ac, and clears window flags `0x1_0000` and 0x8000.
    fn init(&self) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        av_win::win::base::init(self.as_win());
        self.put_cursor_id(CURSOR_SCROLL_DEFAULT);
        self.set_flag(0x1_0000, false);
        self.set_flag(0x8000, false);
        true
    }
    /// If started, releases the arrow buffer and shuts down the base window.
    fn shutdown(&self) -> bool {
        if !self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        let b = self.arrow_buffer.borrow_mut().take();
        drop(b);
        av_win::win::base::shutdown(self.as_win());
        true
    }
    /// Right mouse press: removes the arrow, clears window flag 0x200000, captures the mouse, and starts mouse scrolling at the point.
    fn on_mouse_down_r(&self, x: i32, y: i32, _flags: u32) -> bool {
        if let Some(c) = self.get_child_window_from_id(ID_SCROLL_ARROW) {
            self.child_delete(&c);
        }
        self.set_flag(0x200000, false);
        if let (Some(wm), Some(me)) = (self.get_window_manager(), self.win().this()) {
            wm.set_capture(Some(&me));
        }
        self.set_mouse_scroll(x, y);
        true
    }
    /// Right mouse release: removes the arrow, turns mouse scrolling off and clears the scroll vector, releases the mouse capture, and sets window flag 0x200000.
    fn on_mouse_up_r(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        if let Some(c) = self.get_child_window_from_id(ID_SCROLL_ARROW) {
            self.child_delete(&c);
        }
        self.put_mouse_scroll(false);
        self.put_mouse_vector([0.0, 0.0]);
        if let (Some(wm), Some(me)) = (self.get_window_manager(), self.win().this()) {
            wm.release_capture(Some(&me));
        }
        self.set_flag(0x200000, true);
        true
    }
    /// Outside the dead zone, the scroll vector is the direction scaled by max(1, (min(dist, 32) - 10) / 3) / dist, and the matching direction cursor is applied.
    /// Inside it, the vector is zero and the default cursor is applied, requested twice. Returns false.
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        for id in self.mouse_move_vector(x, y) {
            self.set_cursor_by_id(id);
        }
        false
    }
    /// Each paint: if the timer is stopped, starts it and returns true.
    /// Otherwise takes the elapsed milliseconds and restarts the timer. The scroll vector is keyboard plus mouse input.
    /// With the edge-scroll preference on and full screen, the mouse position relative to the window is pushed toward the edges: x is compared against the left and right bounds moved in by 300, y against the top and bottom bounds.
    /// A non-zero vector becomes the scroll offset and the velocity (vector times the speed factor).
    /// A zero vector reduces the scroll by velocity times elapsed seconds. If the sign of x or y flips, scroll and velocity are zeroed; the remaining checks use the scroll value from before this update.
    /// If that previous scroll value is zero: if the scroll-stop flag is set, the stop message is posted and the flag cleared.
    /// Otherwise the flag is set (posting the start message if it was clear) and a scroll message is posted with x * t * 256 and t * y * 256 as integers, where t is elapsed seconds.
    /// Always returns true. Starting the timer only records the start time; restarting also zeroes the accumulated time, which never leaves zero here since nothing stops the timer.
    /// Messages go to the notification target via `PostMsg`.
    ///
    /// Only in Avenue's live play (never in deterministic runs), three things make the scroll the same at any frame rate:
    /// the frame time is the platform clock's nanoseconds since the last paint instead of whole milliseconds (at
    /// hundreds of frames a second those read 0 or 1 in turn, so the map stood still on one frame and jumped on the
    /// next); a released scroll's step is the exact distance its linear slow-down covers in that time; and the fraction
    /// of 1/256 pixel each step truncates away is carried to the next paint (else a slow scroll at a high frame rate
    /// never moved).
    fn on_paint(&self) -> bool {
        let live = !framework::clock::deterministic();
        if !self.timer.borrow().is_timer_running() {
            self.timer.borrow_mut().restart();
            if live {
                self.put_live_paint_ns(framework::clock::mach_ns());
            }
            return true;
        }
        let elapsed = self.timer.borrow().get_elapsed_time().cast_signed();
        self.timer.borrow_mut().restart();
        let t = elapsed.to_f32_lossy() / 1000.0;
        let t = if live { self.live_frame_seconds().unwrap_or(t) } else { t };
        let mv = self.mouse_vector();
        let kv = self.key_vector();
        let mut x = kv[0] + mv[0];
        let mut y = kv[1] + mv[1];
        if edge_scroll_preference() && is_full_screen_mode() {
            let wm = self.get_window_manager().expect("cGZWin +0x8 (WM) is null");
            let me = self.win().this().expect("window without an Rc");
            let (cx, cy) = wm.get_cursor_relative_position(&me);
            let edge = self.edge_step();
            if cx <= self.get_l().wrapping_add(1) {
                x -= edge;
            } else if cx >= self.get_r().wrapping_sub(1) {
                x += edge;
            }
            if cy <= self.get_t().wrapping_add(1) {
                y -= edge;
            } else if cy >= self.get_b().wrapping_sub(1) {
                y += edge;
            }
        }
        let (mut ox, mut oy) = (x, y);
        let mut eased = None;
        if x == 0.0 && y == 0.0 {
            let [sx, sy] = self.scroll();
            let [vx, vy] = self.velocity();
            let nx = sx - vx * t;
            let ny = sy - t * vy;
            self.put_scroll([nx, ny]);
            if scroll_sign(nx) != scroll_sign(sx) || scroll_sign(ny) != scroll_sign(sy) {
                self.put_scroll([0.0, 0.0]);
                self.put_velocity([0.0, 0.0]);
            }
            ox = sx;
            oy = sy;
            if live {
                eased = Some([eased_distance(sx, nx, vx, t), eased_distance(sy, ny, vy, t)]);
            }
        } else {
            self.put_scroll([x, y]);
            let s = self.velocity_scale();
            self.put_velocity([x * s, y * s]);
        }
        if ox == 0.0 && oy == 0.0 {
            if live {
                self.put_step_remainder([0.0, 0.0]);
            }
            if !self.scrolling() {
                return true;
            }
            self.post_msg_to_notification_target(MSG_REGION_SCROLL_STOP, 0, 0, 0);
            self.put_scrolling(false);
            return true;
        }
        let [a, b] = eased.unwrap_or([ox * t, t * oy]);
        if !self.scrolling() {
            self.put_scrolling(true);
            self.post_msg_to_notification_target(MSG_REGION_SCROLL_START, 0, 0, 0);
        }
        let (p1, p2) =
            if live { self.carry_steps(a * 256.0, b * 256.0) } else { (cvttss2si(a * 256.0), cvttss2si(b * 256.0)) };
        self.post_msg_to_notification_target(
            MSG_REGION_SCROLL,
            i64::from(p1).cast_unsigned(),
            i64::from(p2).cast_unsigned(),
            0,
        );
        true
    }
}

impl WinRegionScroll {
    /// Exists only in Avenue (live play): the seconds since the last paint on the platform clock (one read), keeping
    /// this read for the next paint. None before the first read, or when the clock did not move forward.
    fn live_frame_seconds(&self) -> Option<f32> {
        let now = framework::clock::mach_ns();
        let last = self.live_paint_ns();
        self.put_live_paint_ns(now);
        (last != 0 && now > last).then(|| ((now - last).to_f64_lossy() / 1e9).to_f32_lossy())
    }

    /// Exists only in Avenue (live play): the whole steps (1/256 pixel) of a paint whose exact steps are `a` and `b`.
    /// The fraction each axis truncated away last paint is added first, and this paint's fractions are kept for the
    /// next. Truncation is the original's; a fraction that is not finite (an absurd frame time) is dropped.
    fn carry_steps(&self, a: f32, b: f32) -> (i32, i32) {
        let [ra, rb] = self.step_remainder();
        let (ea, eb) = (a + ra, b + rb);
        let (pa, pb) = (cvttss2si(ea), cvttss2si(eb));
        let left = |e: f32, p: i32| {
            let r = e - p.to_f32_lossy();
            if r.is_finite() && r.abs() < 1.0 { r } else { 0.0 }
        };
        self.put_step_remainder([left(ea, pa), left(eb, pb)]);
        (pa, pb)
    }
}

/// Exists only in Avenue (live play): the distance (pixels) a released scroll covers in `t` seconds while its speed falls
/// linearly from `s` to `n` (`v` per second), stopping where it reaches zero. This is the exact area under the speed;
/// the original's step (the speed before the fall times the frame time) only approaches it as frames get shorter.
fn eased_distance(s: f32, n: f32, v: f32, t: f32) -> f32 {
    if scroll_sign(n) == scroll_sign(s) {
        (s + n) * 0.5 * t
    } else if v != 0.0 {
        s * (s / v) * 0.5
    } else {
        0.0
    }
}

/// Message ids posted to the notification target by the paint step.
pub const MSG_REGION_SCROLL_START: u32 = <msg::RegionScrollStart as MessageId>::ID;
pub const MSG_REGION_SCROLL_STOP: u32 = <msg::RegionScrollStop as MessageId>::ID;
pub const MSG_REGION_SCROLL: u32 = <msg::RegionScroll as MessageId>::ID;
/// Preference flag enabling edge scrolling.
pub const PREF_EDGE_SCROLL: usize = 0xf09;

/// Reads the edge-scroll preference; true when it is non-zero.
fn edge_scroll_preference() -> bool {
    crate::video_preferences::preferences_bytes().expect("SL::spPreferences").u8_at(PREF_EDGE_SCROLL) != 0
}

/// Checks whether the graphic system is in full-screen mode, reached through `try_gs`. The slot is
/// typed: it holds simgl's graphic system, so the answer is that system's real full-screen flag.
/// Earlier, the port's own graphic system was not simgl's and the query always counted as not full
/// screen; that is no longer the case.
/// Unlike the original game, without a graphic system the window counts as not full screen; the
/// original would call through a null pointer, and the port's tests paint the region scroll without
/// one.
fn is_full_screen_mode() -> bool {
    ctx().try_gs().is_some_and(|g| g.is_full_screen_mode())
}

/// The sign as `Paint` compares it (seta/cmova over ucomiss): -1, 0 or 1; NaN gives 0.
fn scroll_sign(v: f32) -> i32 {
    if v > 0.0 {
        1
    } else if v < 0.0 {
        -1
    } else {
        0
    }
}

/// Cursor ids for the scroll directions, laid out as a 3 by 3 grid.
const SCROLL_CURSOR_MAP_DATA: [[u32; 3]; 3] = [
    [0x02a6_7691, 0x62a6_7606, 0x82a6_76a8],
    [0x62a6_7694, 0xc2a6_76ac, 0xc2a6_76a4],
    [0xa2a6_7698, 0x62a6_769b, 0x22a6_76a0],
];

fn _assert_types(_: &WinRef) {}

// Free functions.

use framework::cast::*;
use framework::x86::cvttss2si;

/// Converts float values to integers while keeping their total: each value is truncated toward zero, and the leftover amount (up to 16384) is spread across the outputs, rounding away from zero by the number of elements still missing.
/// `dst` needs `src.len()` positions.
/// Each source value is read before its destination is written, so an in-place conversion gives the same result as two separate slices.
pub fn convert_kernel_to_integer(src: &[f32], dst: &mut [i32]) {
    if src.is_empty() {
        return;
    }
    // Uses the element count minus one, truncated to 32 bits.
    let mut n = (src.len() - 1).trunc::<i32>();
    let mut sum = 0i32;
    for &v in src {
        sum = sum.wrapping_add(cvttss2si(v));
    }
    let mut rest = sum.wrapping_add(-16384);
    let mut neg = n.wrapping_neg();
    for (i, &v) in src.iter().enumerate() {
        let div = n.wrapping_add(1);
        let num = (if rest < 0 { neg } else { n }).wrapping_add(rest);
        let q = num.wrapping_div(div);
        dst[i] = cvttss2si(v).wrapping_add(q);
        rest = rest.wrapping_sub(q);
        n = n.wrapping_sub(1);
        neg = neg.wrapping_add(1);
    }
}

/// Copies the low byte of each pixel of `mask` into the alpha channel of `dst`. The traversed size is that of `mask`. For each pixel it reads `dst`, reads `mask`, then writes `dst`.
pub fn move_mask_to_alpha(dst: &dyn graphic::buffer::BufferInterface, mask: &dyn graphic::buffer::BufferInterface) {
    if !dst.lock(0x8080) {
        return;
    }
    if mask.lock(0x800) {
        let a = mask.get_buffer_area();
        let b = mask.get_buffer_area();
        let w = (b.right - b.left).min(a.right - a.left);
        let h = (b.bottom - b.top).min(a.bottom - a.top);
        for y in 0..h {
            for x in 0..w {
                let rgb = dst.get_pixel(x.cast_unsigned(), y.cast_unsigned()) & 0x00ff_ffff;
                let m = mask.get_pixel(x.cast_unsigned(), y.cast_unsigned());
                dst.set_pixel(x.cast_unsigned(), y.cast_unsigned(), (m << 24).wrapping_add(rgb));
            }
        }
        mask.unlock(0x800);
    }
    dst.unlock(0x8080);
}

/// Builds a span list row by row. A run of pixels where `(pixel & (255 << shift)) != 0` is recorded as its start `x + (y << 16)`, its pixels (`(pixel >> shift) as u8`, when `with_pixels`), and its exclusive end `x + (y << 16)`.
/// Rows and columns count from 0 over the buffer's width and height, and the stride is re-read for each row. The vector is cleared before locking, and the buffer is never unlocked. Shift amounts are masked to 5 bits, as x86 does.
pub fn create_span_list(buf: &dyn graphic::buffer::BufferInterface, shift: i32, out: &mut Vec<u32>, with_pixels: bool) {
    out.clear();
    if !buf.lock(0x800) {
        return;
    }
    let area = buf.get_buffer_area();
    let h = area.bottom - area.top;
    let width = area.right - area.left;
    let mask = 255u32.wrapping_shl(shift.cast_unsigned());
    let sh = shift.cast_unsigned();
    let mut y = 0i32;
    while y < h {
        let bits = buf.get_color_surface_bits();
        let stride = buf.get_color_surface_stride().cast_unsigned();
        if width > 0 {
            let row_off = stride.wrapping_mul(y.cast_unsigned()) as usize;
            // SAFETY: the locked buffer exposes `stride * height` bytes from `bits`, as in the
            // original, which reads without checking.
            let px = |x: i32| -> u32 {
                // The pointer is only read through `read_unaligned`.
                #[allow(clippy::cast_ptr_alignment)]
                // SAFETY: the row starts inside the locked buffer (see above).
                let rp = unsafe { bits.add(row_off) } as *const u32;
                // SAFETY: `x` < width, so the pixel is inside that row.
                let q = unsafe { rp.add(x.wrap::<usize>()) };
                // SAFETY: `q` is inside the locked buffer; unaligned read.
                unsafe { q.read_unaligned() }
            };
            let y16 = y << 16;
            let mut in_run = false;
            let mut start = 0i32;
            for x in 0..width {
                if px(x) & mask == 0 {
                    if in_run {
                        out.push(x.wrapping_add(y16).cast_unsigned());
                        if x > start && with_pixels {
                            for p in start..x {
                                out.push(u32::from((px(p) >> (sh & 31)).trunc::<u8>()));
                            }
                            start = x;
                        }
                        in_run = false;
                    }
                } else if !in_run {
                    out.push(x.wrapping_add(y16).cast_unsigned());
                    in_run = true;
                    start = x;
                }
            }
            if in_run {
                out.push(y16.wrapping_add(width).cast_unsigned());
                if start < width && with_pixels {
                    for p in start..width {
                        out.push(u32::from((px(p) >> (sh & 31)).trunc::<u8>()));
                    }
                }
            }
        }
        y += 1;
    }
}

/// Two-tap kernel: `t = -x`, and the weight is `1 - |t|` when `|t| < 1`, otherwise 0. The sum is computed in f32 and the scale is `16384 / sum`, passed to `ConvertKernelToInteger`.
/// A sum of 0 gives inf/NaN, and the float-to-int conversion then yields 0x80000000.
fn resample_kernel(x: f64) -> [i32; 2] {
    let mut k = [0f32; 2];
    let mut t = -(x.to_f32_lossy());
    let mut sum = 0f32;
    for w in &mut k {
        let a = t.abs();
        *w = if a < 1.0 { 1.0 - a } else { 0.0 };
        sum += *w;
        t += 1.0;
    }
    let scale = 16384.0f32 / sum;
    for w in &mut k {
        *w *= scale;
    }
    let mut out = [0i32; 2];
    convert_kernel_to_integer(&k, &mut out);
    out
}

/// The 2 taps of one channel per pixel of the Resample: product and sum in 32 bits with wrap-around (imull),
/// `+8192 >> 14` arithmetic and, outside 0..=255 (unsigned comparison), 0 or 255 by the sign.
fn resample_mix(p: [u32; 2], k: [i32; 2]) -> u32 {
    let mut c = [0i32; 4];
    for i in 0..2 {
        let v = p[i];
        let w = k[i];
        c[0] = c[0].wrapping_add(((v >> 24).cast_signed()).wrapping_mul(w));
        c[1] = c[1].wrapping_add(i32::from((v >> 16).trunc::<u8>()).wrapping_mul(w));
        c[2] = c[2].wrapping_add(i32::from((v >> 8).trunc::<u8>()).wrapping_mul(w));
        c[3] = c[3].wrapping_add(i32::from(v.trunc::<u8>()).wrapping_mul(w));
    }
    let ch = |s: i32| -> u32 {
        let r = s.wrapping_add(8192);
        let v = (r >> 14).cast_unsigned();
        if v > 255 { u32::from(!((r >> 31).trunc::<u8>())) } else { v }
    };
    (ch(c[0]) << 24).wrapping_add(ch(c[1]) << 16).wrapping_add(ch(c[2]) << 8).wrapping_add(ch(c[3]))
}

/// Shifts the image `src` by a subpixel offset. `dst` receives a new buffer from the graphics service, initialised with `area + 2` in both dimensions and format {9, 32}.
/// This is a separable 2-tap filter (`x1` horizontal, `x2` vertical) in 14-bit fixed point. Pixels outside the image count as 0. Destination row `y` and column `x` mix source rows `y - 1` and `y`, and columns `x - 1` and `x`.
/// Both buffers are locked with 0x8040. If the destination fails to lock, only the source is unlocked. If the source fails, nothing is unlocked.
/// If `Init` fails, `dst` is left as `None`.
pub fn resample(src: Option<&Rc<dyn BufferInterface>>, dst: &mut Option<Rc<dyn BufferInterface>>, x1: f64, x2: f64) {
    resample_with(src, dst, x1, x2, &|| {
        // The graphic system's buffer factory hands out a new, uninitialised buffer.
        let _gs = graphic::services::graphic_system().expect("RZ::GS()");
        let b: Rc<dyn BufferInterface> = graphic::PixelBuffer::new();
        Some(b)
    });
}

/// Resample with the graphics service's buffer creation injected, for testing.
pub fn resample_with(
    src: Option<&Rc<dyn BufferInterface>>,
    dst: &mut Option<Rc<dyn BufferInterface>>,
    x1: f64,
    x2: f64,
    create: &dyn Fn() -> Option<Rc<dyn BufferInterface>>,
) {
    let Some(src) = src else { return };
    let Some(d) = create() else { return };
    *dst = Some(d.clone());
    let area = src.get_buffer_area();
    let _ = d.get_buffer_area();
    let w = (area.right + 2).wrapping_sub(area.left);
    let h = (area.bottom + 2).wrapping_sub(area.top);
    if !d.init(w.cast_unsigned(), h.cast_unsigned(), graphic::color_type::BufferColorType::new(9, 32)) {
        *dst = None;
        return;
    }
    if !src.lock(0x8040) {
        return;
    }
    if d.lock(0x8040) {
        let mut dbits = d.get_color_surface_bits();
        let dstride = d.get_color_surface_stride().cast_unsigned();
        let sbits = src.get_color_surface_bits();
        let sstride = src.get_color_surface_stride().cast_unsigned();
        let dw = d.width().cast_signed();
        let dh = d.height().cast_signed();
        let sw = src.width().cast_signed();
        let sh = src.height().cast_signed();
        let kx = resample_kernel(x1);
        let ky = resample_kernel(x2);
        // The two filtered rows, each a list of unsigned values; the second is the newest.
        let mut ring: [Vec<u32>; 2] = [Vec::new(), Vec::new()];
        // SAFETY: the locked buffers expose `stride * height` bytes from the bits, and the original reads and writes
        // without checking, as here.
        let rd = |row: i32, x: i32| -> u32 {
            // The pointer is only read through `read_unaligned`.
            #[allow(clippy::cast_ptr_alignment)]
            // SAFETY: the row starts inside the locked source buffer (see above).
            let rp = unsafe { sbits.add((u64::from(row.cast_unsigned()) * u64::from(sstride)).wrap::<usize>()) }
                as *const u32;
            // SAFETY: `x` is a pixel of that row (the original does not check either).
            let q = unsafe { rp.offset(x as isize) };
            // SAFETY: `q` is inside the locked buffer; unaligned read.
            unsafe { q.read_unaligned() }
        };
        if dh > 0 {
            let mut next = -4i32;
            let mut pos = -65536i32;
            let mut y = 0;
            loop {
                let top = pos >> 16;
                let end = top + 2;
                let mut n = (end - next).min(2);
                let mut row = end - n;
                if end > next {
                    loop {
                        ring.swap(0, 1);
                        ring[1].resize(dw.wrap::<usize>(), 0);
                        if row >= 0 && row < sh {
                            let r = row.min(sh - 1).max(0);
                            let mut fx = -65536i32;
                            for x in 0..dw {
                                let sx = fx >> 16;
                                let p = if fx >= 0 && sx <= sw - 2 {
                                    [rd(r, sx), rd(r, sx + 1)]
                                } else {
                                    let mut t = [0u32; 2];
                                    for (k, v) in t.iter_mut().enumerate() {
                                        let c = i64::from(sx) + k.wrap::<i64>();
                                        if c >= 0 && c < i64::from(sw) {
                                            *v = rd(r, c.trunc::<i32>());
                                        }
                                    }
                                    t
                                };
                                ring[1][x.wrap::<usize>()] = resample_mix(p, kx);
                                fx = fx.wrapping_add(65536);
                            }
                        } else {
                            ring[1].iter_mut().for_each(|v| *v = 0);
                        }
                        next = row + 1;
                        let more = n > 1;
                        n -= 1;
                        if !more {
                            break;
                        }
                        row = next;
                    }
                } else {
                    next = row;
                }
                // The bound is the destination width, not the ring length.
                #[allow(
                    clippy::needless_range_loop,
                    reason = "the bound is the destination width, not the ring length"
                )]
                for x in 0..dw.wrap::<usize>() {
                    let v = resample_mix([ring[0][x], ring[1][x]], ky);
                    // SAFETY: see above.
                    #[allow(clippy::multiple_unsafe_ops_per_block)]
                    // The pointer is only written through `write_unaligned`.
                    #[allow(clippy::cast_ptr_alignment)]
                    // one pointer chain (add, write) over the locked destination
                    // SAFETY: see above.
                    unsafe {
                        (dbits.cast::<u32>()).add(x).write_unaligned(v);
                    };
                }
                y += 1;
                if y >= dh {
                    break;
                }
                pos = pos.wrapping_add(65536);
                // SAFETY: see above.
                dbits = unsafe { dbits.add(dstride as usize) };
            }
        }
        d.unlock(0x8040);
    }
    src.unlock(0x8040);
}

// ---------------------------------------------------------------------------------------------
// WinRegionScreen (sheet R7-O0-31): only the members that this sheet's methods use.
// ---------------------------------------------------------------------------------------------

/// The 17 message types registered by the region screen's notification.
pub const REGION_SCREEN_MESSAGE_TYPES: [u32; 17] = [
    <msg::ExemplarChanged as MessageId>::ID,
    <msg::PreferencesChanged as MessageId>::ID,
    <msg::CityInitA as MessageId>::ID,
    <msg::Msg6a935e3c as MessageId>::ID,
    <msg::Msg6a9757c2 as MessageId>::ID,
    <msg::Msg6a935cd8 as MessageId>::ID,
    <msg::Msg2a948275 as MessageId>::ID,
    <msg::Msg2a94826e as MessageId>::ID,
    <msg::Msg6a935ce0 as MessageId>::ID,
    <msg::Msg6a935cdd as MessageId>::ID,
    <msg::Msg2a948272 as MessageId>::ID,
    <msg::Msg2a94826b as MessageId>::ID,
    <msg::Msg6a935ce2 as MessageId>::ID,
    <msg::Msg6aa9fe51 as MessageId>::ID,
    <msg::Msg0bb3c277 as MessageId>::ID,
    <msg::Msg0bb2747d as MessageId>::ID,
    <msg::Msg6a935cf1 as MessageId>::ID,
];
/// Button IDs used when showing a panel.
pub const REGION_SCREEN_PANEL_BUTTON_IDS: [u32; 3] = [0x09eb_f2bd, 0x09eb_f2c8, 0x09eb_f2c3];
/// The window ID of the region screen.
pub const REGION_SCREEN_ID: u32 = 0xea65_9793;
/// `GetChildWindowFromID` of `ShowPanel` (166455790).
pub const REGION_SCREEN_PANEL_ANCHOR_ID: u32 = 0x09eb_e9ee;
/// The interface lookup of the region screen: the window message filter subobject.
pub const IID_IGZWIN_MESSAGE_FILTER: u32 = 0xc6ae_7085;
/// Message types handled by `DoMessage`.
pub const MSG_REGION_VIEW_DRAG_END: u32 = <msg::RegionScrollStop as MessageId>::ID;
pub const MSG_REGION_VIEW_DRAG: u32 = <msg::RegionScrollStart as MessageId>::ID;
pub const MSG_REGION_SCROLL_DELTA: u32 = <msg::RegionScroll as MessageId>::ID;

pub struct WinRegionScreen {
    pub base: Window,
    /// The Rc itself (for the MessageTarget2Interface face of the AutoMsg2Notification).
    me: RefCell<Weak<WinRegionScreen>>,
    /// The view of the region.
    pub region_view: RefCell<Option<Rc<RegionView>>>,
    /// The region's clouds.
    pub clouds: RefCell<Option<Rc<crate::win_region_clouds::WinRegionClouds>>>,
    /// The background layer.
    pub background: RefCell<Option<WinRef>>,
    /// The three panels, loaded with the GUI.
    pub panels: RefCell<[Option<WinRef>; 3]>,
    /// The partner of each panel.
    pub panel_partners: RefCell<[Option<WinRef>; 3]>,
    /// The keyboard accelerator.
    pub key_accelerator: RefCell<Option<Rc<dyn av_win::key_accelerator::WinKeyAcceleratorInterface>>>,
    /// Released in Shutdown and in the destructor; nothing in UI writes it.
    pub released_object_1a8: RefCell<Option<Rc<dyn Object>>>,
    /// The automatic message notification.
    pub notification: RefCell<::av_lib::command_support::AutoMsg2Notification>,
    /// A list of the region view cities.
    pub cities: RefCell<Vec<Rc<crate::region_view::RegionViewCity>>>,
    /// Six pairs of default buffers.
    pub default_snapshots: RefCell<DefaultSnapshots>,
    /// The graphic system, saved in Init; buffers are created through it when city snapshots are
    /// recalculated into images.
    pub gs: RefCell<Option<Rc<dyn sl::GraphicSystemInterface>>>,
    /// The animation tick manager (COM 0xa9c73857).
    pub animation_tick_manager: RefCell<Option<Rc<dyn AnimationTickManagerInterface>>>,
    /// The effects manager.
    pub effects_manager: RefCell<Option<Rc<dyn EffectsManagerInterface>>>,
    /// The 3D camera, shared as `Rc<RefCell<Camera>>`.
    pub camera: RefCell<Option<Rc<std::cell::RefCell<Camera>>>>,
    /// The regional terrain map.
    pub terrain_map: RefCell<Option<Rc<RegionalTerrainMap>>>,
    /// The camera control, as `CameraControlImpl`.
    pub camera_control: RefCell<Option<Rc<CameraControlImpl>>>,
    /// The 3D renderer, as `Render3DInterface`.
    pub renderer: RefCell<Option<Rc<dyn Render3DInterface>>>,
    /// The scroll state, as `WinRegionScroll`.
    pub scroll: RefCell<Option<Rc<WinRegionScroll>>>,
    st: RefCell<RegionScreenState>,
    /// Four timers, as `Timer`.
    pub timers: [RefCell<Timer>; 2],
}

/// Plain-data members of `WinRegionScreen`, kept in one `Send + Sync` struct behind `st`.
#[derive(Clone)]
struct RegionScreenState {
    /// The position of the view.
    view_pos: [f32; 2],
    /// The limits computed by `ComputeBaseLimits`.
    base_limits: [i32; 4],
    /// Edge spacing, 150 and 150.
    margins: [i32; 2],
    /// Sign mode (mouse move and exit do nothing).
    signpost_active: bool,
    /// Terrain height bytes, 0x80 and 64.
    base_terrain_height_0: u8,
    base_terrain_height_1: u8,
    /// Index of the active region.
    region_index: i32,
    /// The labels mode.
    labels_mode: i32,
    /// Two colors: 0x808080 and 0xffff00.
    colors: [u32; 2],
    /// Initial values: 0, 5.0, 1200.0, and 0.
    paint_countdown: u32,
    slide_speed_factor: f32,
    slide_max_speed: f32,
    slide_target_bits: [u32; 2],
    sliding: u8,
    legend_hidden: bool,
    /// Exists only in Avenue (live trackpad input): the exact position the last swipe reached, with the view position
    /// it stored. A swipe that finds the view where the last one left it goes on from the exact position, so many
    /// fractional swipes add up to the fingers' path instead of rounding at every step.
    swipe_exact: Option<([f64; 2], [f32; 2])>,
    /// Exists only in Avenue (live wallclock paint): the last `(view_pos, width, height)` synced to the 3D camera
    /// and region scroll view. Skipping redundant `update_renderer_position()` calls while idle prevents a 1-ULP
    /// `vu.up()` feedback loop from flipping `scroll_y` by ±1 px every frame.
    last_live_synced: Option<([f32; 2], i32, i32)>,
}

const _: () = {
    const fn plain<T: Send + Sync>() {}
    plain::<RegionScreenState>();
};

crate::plain_state::plain_state_accessors!(WinRegionScreen, st, {
    view_pos / put_view_pos: [f32; 2],
    base_limits / put_base_limits: [i32; 4],
    margins / put_margins: [i32; 2],
    signpost_active / put_signpost_active: bool,
    base_terrain_height_0 / put_base_terrain_height_0: u8,
    base_terrain_height_1 / put_base_terrain_height_1: u8,
    region_index / put_region_index: i32,
    labels_mode / put_labels_mode: i32,
    colors / put_colors: [u32; 2],
    paint_countdown / put_paint_countdown: u32,
    slide_speed_factor / put_slide_speed_factor: f32,
    slide_max_speed / put_slide_max_speed: f32,
    slide_target_bits / put_slide_target_bits: [u32; 2],
    sliding / put_sliding: u8,
    legend_hidden / put_legend_hidden: bool,
    swipe_exact / put_swipe_exact: Option<([f64; 2], [f32; 2])>,
    last_live_synced / put_last_live_synced: Option<([f32; 2], i32, i32)>,
});

type RegionView = crate::win_region_view::WinRegionView;

// Selects the city at (x, y) in the region view.
fn region_view_select_city(v: &RegionView, x: i32, y: i32) {
    v.select_city(x, y);
}
/// Clears the region view's selection.
fn region_view_clear_selection(v: &RegionView) {
    v.clear_selection();
}
/// Sets the region view's signpost mode.
fn region_view_set_signpost_mode(v: &RegionView, mode: i32, a: bool) {
    v.set_signpost_mode(mode != 0, a);
}
/// Sets the region view's signpost type.
fn region_view_set_signpost_type(v: &RegionView, t: i32, a: bool) {
    v.set_signpost_type(t.cast_unsigned(), u32::from(a));
}
/// Enables or disables the region view's labels.
fn region_view_enable_labels(v: &RegionView, on: bool, a: bool) {
    v.enable_labels(on, a);
}
/// Enables or disables the region view's tutorial arrow.
fn region_view_enable_tutorial_arrow(v: &RegionView, on: bool) {
    v.enable_tutorial_arrow(on);
}
/// Flag for the drag in progress on the region view.
/// Its message handler is the one inherited from the base window; the region view does not override
/// it.
fn region_view_set_dragging(v: &RegionView, on: bool) {
    v.put_byte_1a8(u8::from(on));
}
/// Invalidates the view and its parents. The message argument is unused because that call takes none.
fn region_view_do_message(v: &RegionView, _m: &mut av_win::message::Message) -> bool {
    v.invalidate_self_and_parents();
    true
}
/// The target's screen position in the camera control.
fn camera_control_screen_target(c: &CameraControlImpl) -> (f32, f32) {
    c.screen_target_position()
}
/// Sends the camera's view-change message.
fn camera_control_send_view_change_message(c: &CameraControlImpl) {
    c.send_view_change_message();
}
/// Creates a new regional city through the component system (CLSID 0x6a037c24).
/// Unlike the original game, the class comes from avenue, which this crate does not reach, so the
/// port asks COM for it.
/// Its factory is the same `new`, and the game's director registers it.
fn new_regional_city() -> Rc<dyn RegionalCityInterface> {
    ctx().create::<dyn RegionalCityInterface>(CLSID_REGIONAL_CITY).expect("cSC4RegionalCity (GZCOM 0x6a037c24)")
}

/// COM class ID of the regional city class.
const CLSID_REGIONAL_CITY: u32 = 0x6a03_7c24;

pub use av_iface::ui_api::{RegionScreenStatics, region_screen_statics};

/// Key configuration used by Init. It looks up the accelerator resource through the resource manager, which is not null-checked.
/// Otherwise the previously held resource is released, a class object is fetched from COM into it, and if that succeeds its resources are registered.
const KEY_CONFIG: PersistResourceKey =
    PersistResourceKey { type_id: 0xa2e3_d533, group_id: 0x6a23_1eaa, instance_id: 0x6a93_62f0 };

/// The cells per side of a city of region-size class `size`: 64, 128 and 256 for classes 0 to 2, and 512 for the
/// giant tile (class 3, eight region cells per side).
#[must_use]
pub fn city_cells_for_size(size: u8) -> i32 {
    64i32 << (size & 3)
}

/// This exists only in Avenue: finds the true `(width, height)` in region units of the giant city at `(x, y)` of a
/// region, or `None` when it is not a giant location. The app registers it because the region classes live in a crate
/// that depends on this one.
pub type GiantExtentFn = fn(&dyn RegionInterface, i32, i32) -> Option<(i32, i32)>;

static GIANT_EXTENT: std::sync::OnceLock<GiantExtentFn> = std::sync::OnceLock::new();

/// Registers how the region screen reads the true extent of a giant city (see [`GiantExtentFn`]). The first call wins.
pub fn set_giant_extent_provider(f: GiantExtentFn) {
    let _ = GIANT_EXTENT.set(f);
}

/// This exists only in Avenue: whether the region screen keeps a giant location's true rectangle: the city size
/// limit in force is past the original's (the `max_region_units` rule,
/// [`framework::city_limits::active_max_region_units`]) is past the original's. Off with no mod, as the original.
#[must_use]
pub fn true_extents_on() -> bool {
    framework::city_limits::active_max_region_units() > framework::city_limits::ORIGINAL_MAX_REGION_UNITS
}

/// The `(width, height)`, in region units, of the city at location `loc`. With true extents off it is the
/// original's square of side `1 << size`. With them on, a giant location (as reported by `giant`) keeps its true
/// rectangle, whatever its size.
#[must_use]
pub fn city_extent_units(
    loc: &Region_cLocation,
    giant_on: bool,
    giant: impl FnOnce() -> Option<(i32, i32)>,
) -> (i32, i32) {
    if giant_on && let Some(extent) = giant() {
        return extent;
    }
    let side = 1i32.wrapping_shl(loc.size.cast_unsigned());
    (side, side)
}

/// The `(width, height)`, in region units, of the city at location (`x`, `y`) of size class `size` in `region`: the
/// original's square of side `1 << size`, or the true rectangle of a giant location while true extents are on
/// ([`true_extents_on`]; see [`city_extent_units`]).
#[must_use]
pub fn city_extent_at(region: &dyn RegionInterface, x: i32, y: i32, size: i32) -> (i32, i32) {
    city_extent_units(&Region_cLocation { x, y, size }, true_extents_on(), || {
        GIANT_EXTENT.get().and_then(|f| f(region, x, y))
    })
}

/// The size class whose default snapshot and caption a city of class `size` uses: the giant tile (class 3) borrows
/// the large city's, as the game has no art of its own for it.
#[must_use]
pub fn default_snapshot_size(size: u8) -> usize {
    usize::from(size.min(2))
}

/// The `(width, height)`, in region units, of a region-view city: from its top-left unit to its far corner unit.
fn region_view_city_extent(city: &crate::region_view::RegionViewCity) -> (i32, i32) {
    let unit = |key: u64| ((key.trunc::<u32>()).cast_signed(), ((key >> 32).trunc::<u32>()).cast_signed());
    let ((x, y), (far_x, far_y)) = (unit(city.f8), unit(city.f0));
    (far_x.wrapping_sub(x).wrapping_add(1), far_y.wrapping_sub(y).wrapping_add(1))
}

/// The region-view anchor of the city whose top-left region unit is (`x`, `y`) and which spans `extent` region units:
/// the screen x of its left corner and the screen y of its bottom corner. A city image's bottom-left pixel sits there.
#[must_use]
pub fn region_city_anchor(x: i32, y: i32, extent: (i32, i32)) -> (f32, f32) {
    let fy_sum = y.wrapping_add(extent.1).to_f32_lossy();
    (
        fy_sum * PLACE_X_PER_Y + x.to_f32_lossy() * PLACE_X_PER_X,
        fy_sum * PLACE_Y_PER_Y + x.wrapping_add(extent.0).to_f32_lossy() * PLACE_Y_PER_X,
    )
}

/// The default snapshot pair (image, span source) of a city of size class `size` spanning `extent` region units, taken
/// from the defaults of terrain set `terrain_set` (0, or 3 for base terrain type 1). A city on one of the original's
/// squares takes its class's pair, as in the original.
///
/// This exists only in Avenue: any other span (a city past the original's largest) gets the one-unit pair repeated
/// over each of its region units (see [`compose_giant_default_snapshot`]), so the image covers, and answers clicks
/// over, the city's whole rectangle. The class's pair stays when the composition is impossible: a span wider than
/// [`MAX_COMPOSED_UNITS`], or one-unit defaults that cannot be read.
fn default_snapshot_pair(
    defaults: &DefaultSnapshots,
    terrain_set: usize,
    size: u8,
    extent: (i32, i32),
) -> [Option<Rc<dyn BufferInterface>>; 2] {
    let class = default_snapshot_size(size);
    let side = 1i32 << class;
    let class_pair = &defaults[class + terrain_set];
    let fits = (1..=MAX_COMPOSED_UNITS).contains(&extent.0) && (1..=MAX_COMPOSED_UNITS).contains(&extent.1);
    if extent == (side, side) || !fits {
        return class_pair.clone();
    }
    compose_giant_default_pair(&defaults[terrain_set], extent).unwrap_or_else(|| class_pair.clone())
}

/// The widest span, in region units per side, whose default image is composed unit by unit (an image of about 4096 x
/// 2071 pixels); a wider city keeps its size class's default image.
pub const MAX_COMPOSED_UNITS: i32 = 32;

/// The one-unit default pair repeated over `extent` region units, as two new buffers; `None` when the one-unit
/// buffers are missing, cannot be read, or differ in size.
fn compose_giant_default_pair(
    unit: &[Option<Rc<dyn BufferInterface>>; 2],
    extent: (i32, i32),
) -> Option<[Option<Rc<dyn BufferInterface>>; 2]> {
    let (image_size, image) = buffer_pixels(&**unit[0].as_ref()?)?;
    let (mask_size, mask) = buffer_pixels(&**unit[1].as_ref()?)?;
    if image_size != mask_size || image_size.0 < 1 || image_size.1 < 1 {
        return None;
    }
    let (size, image, mask) = compose_giant_default_snapshot(&image, &mask, image_size, extent);
    Some([Some(buffer_from_pixels(size, &image)?), Some(buffer_from_pixels(size, &mask)?)])
}

/// The size and the pixels, row by row, of buffer `b`; `None` when it cannot be locked for reading.
fn buffer_pixels(b: &dyn BufferInterface) -> Option<((i32, i32), Vec<u32>)> {
    let (w, h) = buf_dims(b);
    if !b.lock(0x800) {
        return None;
    }
    let pixels = (0..h.max(0))
        .flat_map(|y| (0..w.max(0)).map(move |x| b.get_pixel(x.cast_unsigned(), y.cast_unsigned())))
        .collect();
    b.unlock(0x800);
    Some(((w, h), pixels))
}

/// A new buffer of format {9, 32} and `size` holding `pixels` row by row; `None` when it cannot be created.
fn buffer_from_pixels(size: (i32, i32), pixels: &[u32]) -> Option<Rc<dyn BufferInterface>> {
    let b = new_graphic_buffer()?;
    let colour = graphic::color_type::BufferColorType::new(9, 32);
    if !b.init(size.0.cast_unsigned(), size.1.cast_unsigned(), colour) || !b.lock(0x8001) {
        return None;
    }
    for (y, row) in pixels.chunks(size.0.max(1).wrap::<usize>()).enumerate() {
        for (x, &p) in row.iter().enumerate() {
            b.set_pixel(x.trunc::<u32>(), y.trunc::<u32>(), p);
        }
    }
    b.unlock(0x8001);
    Some(b)
}

/// One region unit's image in the default image of a city spanning several units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GiantSnapshotUnit {
    /// The region unit, counted from the city's top-left unit.
    pub unit: (i32, i32),
    /// The top-left pixel, in the composed image, of the unit's image once moved by `shift`.
    pub at: (i32, i32),
    /// How far right and down (each in `0.0..1.0` pixels) the unit's image is moved to sit at its exact place.
    pub shift: (f32, f32),
}

/// Where each region unit's image sits in the default image of a city spanning several units.
#[derive(Clone, Debug, PartialEq)]
pub struct GiantSnapshotLayout {
    /// The composed image's width and height in pixels.
    pub size: (i32, i32),
    /// Every region unit of the city, back to front.
    pub units: Vec<GiantSnapshotUnit>,
}

/// Lays out one `unit`-sized image (`width`, `height` in pixels) per region unit of a city spanning `extent` region
/// units. Each unit's image sits exactly where the region view would draw a one-unit city on that unit, relative to
/// the whole city's anchor: its whole-pixel part in `at`, the rest in `shift`. The composed image keeps the convention
/// of every city image (its bottom row is the anchor's), so the region view places it like any other. Units are
/// listed back to front (by the screen row of their bottom, then from left to right), the order in which they overlap.
#[must_use]
pub fn giant_snapshot_layout(extent: (i32, i32), unit: (i32, i32)) -> GiantSnapshotLayout {
    let (w, h) = (extent.0.max(1), extent.1.max(1));
    let mut placed = Vec::with_capacity((w * h).wrap::<usize>());
    for j in 0..h {
        for i in 0..w {
            // The unit's anchor minus the city's: its image's bottom-left corner, from the composed image's.
            let back = (j + 1 - h).to_f32_lossy();
            let dx = i.to_f32_lossy() * PLACE_X_PER_X + back * PLACE_X_PER_Y;
            let dy = back * PLACE_Y_PER_Y + (i + 1 - w).to_f32_lossy() * PLACE_Y_PER_X;
            placed.push(((i, j), dx, dy));
        }
    }
    placed.sort_by(|a, b| a.2.total_cmp(&b.2).then(a.1.total_cmp(&b.1)));
    let whole = |v: f32| cvttss2si(v.floor());
    let rise = -placed.iter().map(|p| whole(p.2)).min().unwrap_or(0);
    let width = placed.iter().map(|p| whole(p.1) + unit.0 + i32::from(p.1 > p.1.floor())).max().unwrap_or(unit.0);
    let units = placed
        .into_iter()
        .map(|(at, dx, dy)| GiantSnapshotUnit {
            unit: at,
            at: (whole(dx), rise + whole(dy)),
            shift: (dx - dx.floor(), dy - dy.floor()),
        })
        .collect();
    GiantSnapshotLayout { size: (width, rise + unit.1), units }
}

/// The region unit's edge nearest to the centre of pixel (`x`, `y`) of a one-unit default image: 0 for its back-left
/// edge (region x = 0), 1 for its front-right edge (x = 1), 2 for its back-right edge (y = 0) and 3 for its front-left
/// edge (y = 1). The image's top row holds the ground's back corner, and its left column the ground's left corner.
fn nearest_unit_edge(x: i32, y: i32) -> usize {
    let ox = x.to_f32_lossy() + 0.5;
    // Measured from the ground's left corner, one region-y step below its back corner.
    let oy = y.to_f32_lossy() + 0.5 - PLACE_Y_PER_Y;
    // Solves (ox, oy) = u * (X_PER_X, Y_PER_X) + (v - 1) * (X_PER_Y, Y_PER_Y) for the ground point (u, v).
    let det = PLACE_X_PER_X * PLACE_Y_PER_Y - PLACE_X_PER_Y * PLACE_Y_PER_X;
    let u = (ox * PLACE_Y_PER_Y - PLACE_X_PER_Y * oy) / det;
    let v = (PLACE_X_PER_X * oy - PLACE_Y_PER_X * ox) / det + 1.0;
    let distances = [u, 1.0 - u, v, 1.0 - v];
    (0..4).min_by(|&a, &b| distances[a].total_cmp(&distances[b])).unwrap_or(0)
}

/// Image `src` (`size`, pixels row by row) moved right by `fx` and down by `fy` pixels (each in `0.0..1.0`), each byte
/// mixed bilinearly as the region view moves every city image; the result is one pixel wider and taller, and pixels
/// outside the image count as 0.
fn shift_pixels(src: &[u32], size: (i32, i32), (fx, fy): (f32, f32)) -> Vec<u32> {
    let weight = |f: f32| {
        let far = cvttss2si((f * 256.0).round()).clamp(0, 256).cast_unsigned();
        [256 - far, far]
    };
    let (wx, wy) = (weight(fx), weight(fy));
    let (w, h) = size;
    let at = |x: i32, y: i32| {
        if (0..w).contains(&x) && (0..h).contains(&y) { src[(y * w + x).wrap::<usize>()] } else { 0 }
    };
    let mut out = Vec::with_capacity(((w + 1) * (h + 1)).wrap::<usize>());
    for y in 0..=h {
        for x in 0..=w {
            let taps = [(at(x, y), wx[0] * wy[0]), (at(x - 1, y), wx[1] * wy[0])];
            let taps = [taps[0], taps[1], (at(x, y - 1), wx[0] * wy[1]), (at(x - 1, y - 1), wx[1] * wy[1])];
            out.push((0..4).fold(0u32, |acc, k| {
                let sum: u32 = taps.iter().map(|&(p, wt)| ((p >> (8 * k)) & 0xff) * wt).sum();
                acc | ((sum + 0x8000) >> 16) << (8 * k)
            }));
        }
    }
    out
}

/// Composes the default image and span source of a city spanning `extent` region units from the one-unit default pair
/// (`unit_image`, `unit_mask`: pixels row by row, `unit` in size) laid out by [`giant_snapshot_layout`]. Units are
/// painted back to front. A unit's colour goes over what is behind it by the unit's ground coverage (the span
/// source's low byte), and the coverages add up to at most 255, so the seams between neighbouring units close. The
/// selection outline (byte 1) and the grid (byte 2) are kept only along the city's outer edges, so the city is outlined
/// and gridded as one city, and a unit's ground hides the lines behind it. Returns the size and the two pixel arrays.
#[must_use]
pub fn compose_giant_default_snapshot(
    unit_image: &[u32],
    unit_mask: &[u32],
    unit: (i32, i32),
    extent: (i32, i32),
) -> ((i32, i32), Vec<u32>, Vec<u32>) {
    let layout = giant_snapshot_layout(extent, unit);
    let (w, h) = layout.size;
    let mut image = vec![0u32; (w * h).wrap::<usize>()];
    let mut mask = vec![0u32; image.len()];
    let edges: Vec<usize> = (0..unit.1).flat_map(|y| (0..unit.0).map(move |x| nearest_unit_edge(x, y))).collect();
    let byte = |p: u32, k: u32| (p >> (8 * k)) & 0xff;
    for placed in layout.units {
        let (i, j) = placed.unit;
        let outer = [i == 0, i == extent.0 - 1, j == 0, j == extent.1 - 1];
        // The unit's outline and grid only along the city's outer edges.
        let lines_kept: Vec<u32> =
            unit_mask.iter().zip(&edges).map(|(&p, &edge)| if outer[edge] { p } else { p & 0xff00_00ff }).collect();
        let src_image = shift_pixels(unit_image, unit, placed.shift);
        let src_mask = shift_pixels(&lines_kept, unit, placed.shift);
        let sw = unit.0 + 1;
        for (k, (&s_mask, &s_colour)) in src_mask.iter().zip(&src_image).enumerate() {
            let (x, y) = (placed.at.0 + k.trunc::<i32>() % sw, placed.at.1 + k.trunc::<i32>() / sw);
            if s_mask == 0 || !(0..w).contains(&x) || !(0..h).contains(&y) {
                continue;
            }
            let dst = (y * w + x).wrap::<usize>();
            let (d_mask, d_colour) = (mask[dst], image[dst]);
            let (s, d) = (byte(s_mask, 0), byte(d_mask, 0));
            // Unpremultiplied "over": the unit's colour by its coverage, then what is behind it by the rest.
            let behind = d * (255 - s);
            let total = s * 255 + behind;
            let colour = if total == 0 {
                d_colour & 0x00ff_ffff
            } else {
                (0..3).fold(0, |acc, k| {
                    acc | ((byte(s_colour, k) * s * 255 + byte(d_colour, k) * behind + total / 2) / total) << (8 * k)
                })
            };
            let coverage = (s + d).min(255);
            let line = |k: u32| ((byte(d_mask, k) * (255 - s) + 127) / 255).max(byte(s_mask, k));
            image[dst] = coverage << 24 | colour;
            mask[dst] = byte(s_mask, 3).max(byte(d_mask, 3)) << 24 | line(2) << 16 | line(1) << 8 | coverage;
        }
    }
    ((w, h), image, mask)
}

/// The name of a region-size class as shown to the player.
#[must_use]
pub fn city_size_label(size: u8) -> &'static str {
    match size {
        0 => "Small (64\u{d7}64)",
        1 => "Medium (128\u{d7}128)",
        2 => "Large (256\u{d7}256)",
        _ => "Giant (512\u{d7}512)",
    }
}

/// Default snapshots as {image, mask} ID pairs, one per size. The first three use a base terrain other than 1, and the last three use 1.
pub const DEFAULT_SNAP_INSTANCES: [(u32, u32); 6] = [
    (0x6a23_1946, 0x6a23_1947),
    (0xea23_195d, 0xea23_195e),
    (0x0a23_12d9, 0x0a23_12d8),
    (0x6a6c_a89e, 0x6a6c_a89f),
    (0x6a6c_a6df, 0x6a6c_a6de),
    (0x0a6c_ab89, 0x0a6c_ab88),
];
/// `PutCitiesInView`: the position on screen of the region from the cell (90.51, -37.49, 18.75, 45.25).
pub const PLACE_X_PER_X: f32 = 90.51;
pub const PLACE_X_PER_Y: f32 = -37.49;
pub const PLACE_Y_PER_X: f32 = 18.75;
pub const PLACE_Y_PER_Y: f32 = 45.25;

/// The default snapshot buffers: six pairs.
type DefaultSnapshots = [[Option<Rc<dyn BufferInterface>>; 2]; 6];
/// The graphic system 2 and its driver.
type Gs2AndGDriver = (Option<Rc<dyn GraphicSystem2Interface>>, Option<Rc<dyn GDriverInterface>>);

// Used as a function pointer that returns `Option` by the snapshot recalculation.
#[allow(clippy::unnecessary_wraps, reason = "used as a function value by the recalculation helper")]
fn new_graphic_buffer() -> Option<Rc<dyn BufferInterface>> {
    Some(graphic::buffer::PixelBuffer::new() as Rc<dyn BufferInterface>)
}
fn buf_dims(b: &dyn BufferInterface) -> (i32, i32) {
    let a = b.get_buffer_area();
    (a.right - a.left, a.bottom - a.top)
}
fn wrap_gbuf(b: Option<&Rc<dyn BufferInterface>>) -> Option<Rc<dyn av_win::draw::BufferInterface>> {
    b.cloned().map(|g| Rc::new(av_win::graphic_bind::GBuf(g)) as Rc<dyn av_win::draw::BufferInterface>)
}
fn unwrap_gbuf(b: Option<&Rc<dyn av_win::draw::BufferInterface>>) -> Option<Rc<dyn BufferInterface>> {
    b.and_then(|b| b.graphic_buffer())
}
fn new_region_view_city() -> crate::region_view::RegionViewCity {
    crate::region_view::RegionViewCity {
        f0: 0,
        f8: 0,
        x: 0.0,
        y: 0.0,
        byte_18: 0,
        image: None,
        span_source: None,
        map_image: None,
        buffer_38: None,
        mask: None,
        signpost: RefCell::new(None),
        st: RefCell::default(),
        spans: Vec::new(),
        grid_spans: Vec::new(),
        spans_a0: Vec::new(),
        value_b8: u64::MAX,
        effects: RefCell::new(Vec::new()),
        icons: RefCell::new(Vec::new()),
        city: None,
    }
}
/// Writes the region name (up to 64 bytes, copied with strncpy) and the x/y position into the preferences.
fn preferences_set_region(p: &Preferences, name: &[u8], x: i32, y: i32) {
    {
        let mut b = p.bytes_mut();
        let dst = &mut b[0xebc..0xebc + 64];
        // strncpy(dst, name, 64): copies up to the NUL and fills with zeros.
        let n = name.iter().position(|&c| c == 0).unwrap_or(name.len()).min(64);
        dst[..n].copy_from_slice(&name[..n]);
        dst[n..].fill(0);
    }
    preferences_set_position(p, x, y);
}
fn preferences_set_position(p: &Preferences, x: i32, y: i32) {
    p.set_i32(0xefc, x);
    p.set_i32(0xf00, y);
}
fn preferences_clouds_on(p: &Preferences) -> bool {
    p.u8_at(0xf11) != 0
}

/// The arithmetic of the base-limits computation, without the field accesses. `rect` is the region's bounding rectangle (x1, y1, x2, y2), and `w`/`h` are the window's width and height.
/// Returns the limits and the cloud area. The arithmetic is done in f32 with the operation order kept, and the int + (int)float truncations are preserved.
pub fn compute_base_limits_math(rect: [i32; 4], margins: [i32; 2], w: i32, h: i32) -> ([i32; 4], [f32; 4]) {
    let rect_w = rect[2].wrapping_add(1).wrapping_sub(rect[0]);
    let rect_h = rect[3].wrapping_add(1).wrapping_sub(rect[1]);
    let fw = rect_w.to_f32_lossy();
    let wx = 90.51f32 * fw;
    let fh = rect_h.to_f32_lossy();
    let hy = 37.49f32 * fh;
    let sum = wx + hy;
    let mx = margins[0];
    let mut lim_w = cvttss2si(mx.wrapping_shl(1).to_f32_lossy() + sum);
    let hsum = fw * 18.75f32 + fh * 45.25f32;
    let v29f = cvttss2si(margins[1].wrapping_shl(1).to_f32_lossy() + hsum);
    let lx = cvttss2si((-(w / 2)).wrapping_sub(mx).to_f32_lossy() - hy);
    let ly = (-(h / 2)).wrapping_sub(margins[1]).to_f32_lossy() + -45.25f32;
    let extra_w = if w < lim_w {
        let e = lim_w.wrapping_sub(w);
        lim_w = w;
        e
    } else {
        0
    };
    let v22i = cvttss2si(ly);
    let lo_x = (lim_w / 2).wrapping_add(lx);
    let mut lim_h = v29f;
    let extra_h = if h < lim_h {
        let e = lim_h.wrapping_sub(h);
        lim_h = h;
        e
    } else {
        0
    };
    let lo_y = (lim_h / 2).wrapping_add(v22i);
    let hi_x = extra_w.wrapping_add(lo_x);
    let hi_y = extra_h.wrapping_add(lo_y);
    let limits = [lo_x, lo_y, hi_x, hi_y];
    let cloud = [
        lo_x.to_f32_lossy(),
        lo_y.to_f32_lossy(),
        w.wrapping_add(hi_x).to_f32_lossy(),
        h.wrapping_add(hi_y).to_f32_lossy(),
    ];
    (limits, cloud)
}

/// The arithmetic of the renderer position update. `vu` holds the six screen-axis floats in meters, and `scale` is the viewport units factor. `pos` is the stored view position.
/// The operation order is kept in f32: `a = (w * 0.5 + pos.x) * scale`, `b = (h * 0.5 + pos.y) * scale`, and the target is `(vu0 * a - vu3 * b, vu1 * a - vu4 * b, a * vu2 - b * vu5)`.
pub fn renderer_target_position(pos: [f32; 2], w: i32, h: i32, vu: &[f32; 6], scale: f32) -> Vector3 {
    let a = (w.to_f32_lossy() * 0.5 + pos[0]) * scale;
    let x = vu[0] * a;
    let y = vu[1] * a;
    let z = a * vu[2];
    let b = (h.to_f32_lossy() * 0.5 + pos[1]) * scale;
    Vector3 { x: x - vu[3] * b, y: y - vu[4] * b, z: z - b * vu[5] }
}

/// Reads the six screen-axis floats and the scale factor from the view utilities returned by the renderer. Index 0 is the view's right axis and index 3 is the 'up' axis.
/// The scale converts viewport units to world units. It is exact at 1.0.
fn view_utilities_screen_axes(vu: &ViewUtilities) -> ([f32; 6], f32) {
    let r = vu.right();
    let u = vu.up();
    ([r[0], r[1], r[2], u[0], u[1], u[2]], vu.viewport_units_to_world_units(1.0))
}

/// The view center times 256, truncated toward zero, is the stored position.
pub fn current_position_preference(pos: [f32; 2], w: i32, h: i32) -> (i32, i32) {
    let cx = w.to_f32_lossy() * 0.5f32 + pos[0];
    let cy = h.to_f32_lossy() * 0.5f32 + pos[1];
    (cvttss2si(cx * 256.0f32), cvttss2si(cy * 256.0f32))
}

/// Scroll message: p1 and p2 are read as 32-bit values in 1/256 units and added to the position.
pub fn scroll_delta(pos: [f32; 2], p1: u64, p2: u64) -> [f32; 2] {
    let dx = (p1.trunc::<i32>()).to_f32_lossy() * 0.00390625f32;
    let dy = (p2.trunc::<i32>()).to_f32_lossy() * 0.00390625f32;
    [dx + pos[0], dy + pos[1]]
}

/// Enumeration callback for child windows. It clears flag 0x8000 on each child and sets `target` as the notification target for buttons and for windows with ID 0xa1336cc0. It recurses into the other children.
pub fn setup_script(_parent: &dyn WinInterface, _id: u32, child: &WinRef, target: Option<&WinRef>) -> bool {
    child.set_flag(0x8000, false);
    if child.query_interface(av_win::ids::IID_IGZWINBTN) {
        child.set_notification_target(target);
    }
    if child.query_interface(0xa133_6cc0) {
        child.set_notification_target(target);
    } else {
        child.enum_children(0x22ba_0121, &mut |p, id, c| setup_script(p, id, c, target));
    }
    true
}

thread_local! {
    /// The region screens this crate created, kept typed next to the window handles they are held through.
    static REGION_SCREENS: av_iface::concrete_slot::ConcreteSlot<WinRegionScreen> =
        const { av_iface::concrete_slot::ConcreteSlot::new() };
}

impl WinRegionScreen {
    /// Constructs the region screen: base window init, zeroed pointers, margins of 150 on each side, region 0, labels on, and colours. It also sets up the two timers (4), the initial values 5.0 and 1200.0, flags 0x200000 on and `0x1_0000` off, the window ID, and the 17 message types.
    pub fn new() -> Rc<Self> {
        let s = av_win::win::finish_new(Self {
            base: Window::new(),
            me: RefCell::new(Weak::new()),
            region_view: RefCell::new(None),
            clouds: RefCell::new(None),
            background: RefCell::new(None),
            panels: RefCell::new([None, None, None]),
            panel_partners: RefCell::new([None, None, None]),
            key_accelerator: RefCell::new(None),
            released_object_1a8: RefCell::new(None),
            notification: RefCell::new(::av_lib::command_support::AutoMsg2Notification::default()),
            cities: RefCell::new(Vec::new()),
            default_snapshots: RefCell::new(Default::default()),
            gs: RefCell::new(None),
            animation_tick_manager: RefCell::new(None),
            effects_manager: RefCell::new(None),
            camera: RefCell::new(None),
            terrain_map: RefCell::new(None),
            camera_control: RefCell::new(None),
            renderer: RefCell::new(None),
            scroll: RefCell::new(None),
            st: RefCell::new(RegionScreenState {
                view_pos: [0.0; 2],
                base_limits: [0; 4],
                margins: [150, 150],
                signpost_active: false,
                base_terrain_height_0: 0x80,
                base_terrain_height_1: 64,
                region_index: 0,
                labels_mode: 1,
                colors: [0x0080_8080, 0x00ff_ff00],
                paint_countdown: 0,
                slide_speed_factor: 5.0,
                slide_max_speed: 1200.0,
                slide_target_bits: [0, 0],
                sliding: 0,
                legend_hidden: false,
                swipe_exact: None,
                last_live_synced: None,
            }),
            timers: [RefCell::new(Timer::new(4)), RefCell::new(Timer::new(4))],
        });
        s.set_flag(0x20_0000, true);
        s.set_flag(0x1_0000, false);
        s.set_id(REGION_SCREEN_ID);
        *s.me.borrow_mut() = Rc::downgrade(&s);
        let mut n = s.notification.borrow_mut();
        for t in REGION_SCREEN_MESSAGE_TYPES {
            n.add_message_type(t);
        }
        drop(n);
        REGION_SCREENS.with(|slot| slot.publish(&s));
        s
    }

    /// The region screen behind a window handle, read from this crate's typed slot. None for a window
    /// this crate did not create.
    pub fn concrete<I: ?Sized>(handle: &Rc<I>) -> Option<Rc<WinRegionScreen>> {
        REGION_SCREENS.with(|s| s.get(handle))
    }

    fn view(&self) -> Rc<RegionView> {
        self.region_view.borrow().clone().expect("+0x160 cSC4WinRegionView null (the original does not test)")
    }

    /// Exists only in Avenue (live play input): pans the map by a two-finger trackpad swipe of (`dx`, `dy`) points.
    /// The map follows the fingers, so the view position moves the other way, and it stays inside the base limits as
    /// the paint keeps it. A slide in progress ends. Swipes that follow each other add up exactly: each one goes on
    /// from where the last one really was, not from its rounded position. Returns false, changing nothing, for a swipe
    /// that does not move (zero, or not finite).
    pub fn pan_by_swipe(&self, dx: f64, dy: f64) -> bool {
        if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
            return false;
        }
        let p = self.view_pos();
        let exact = match self.swipe_exact() {
            Some((exact, left)) if left == p => exact,
            _ => [f64::from(p[0]), f64::from(p[1])],
        };
        let next = [exact[0] - dx, exact[1] - dy];
        self.put_view_pos([next[0].to_f32_lossy(), next[1].to_f32_lossy()]);
        self.put_sliding(0);
        self.clamp_view_pos();
        // An axis the clamp moved starts again from the limit.
        let left = self.view_pos();
        let kept = |i: usize| if left[i] == next[i].to_f32_lossy() { next[i] } else { f64::from(left[i]) };
        self.put_swipe_exact(Some(([kept(0), kept(1)], left)));
        true
    }

    /// Exists only in Avenue (live play input): whether a trackpad gesture over `hit` (the window under the cursor)
    /// belongs to the map: `hit` is this screen, or lies inside one of the map's layers (the region view with its
    /// signposts, the scroll window, the 3D background, the clouds). A panel, the HTML HUD, or any window outside this
    /// screen keeps the gesture.
    pub fn takes_map_gesture(&self, hit: Option<&WinRef>) -> bool {
        let Some(me) = self.win().this() else { return false };
        let same = |a: &WinRef, b: &WinRef| a.win().handle() == b.win().handle();
        let layers: Vec<WinRef> = [
            self.region_view.borrow().clone().map(|v| v as WinRef),
            self.scroll.borrow().clone().map(|s| s as WinRef),
            self.background.borrow().clone(),
            self.clouds.borrow().clone().map(|c| c as WinRef),
        ]
        .into_iter()
        .flatten()
        .collect();
        let mut below: Option<WinRef> = None;
        let mut cur = hit.cloned();
        while let Some(w) = cur {
            if same(&w, &me) {
                return below.is_none_or(|b| layers.iter().any(|l| same(l, &b)));
            }
            cur = w.get_parent_win();
            below = Some(w);
        }
        false
    }

    /// Keeps the view position inside the base limits, one axis at a time; an axis that is clamped ends a slide.
    fn clamp_view_pos(&self) {
        let l = self.base_limits();
        let mut p = self.view_pos();
        if (l[0].to_f32_lossy()) > p[0] {
            p[0] = l[0].to_f32_lossy();
            self.put_sliding(0);
        } else if p[0] > l[2].to_f32_lossy() {
            p[0] = l[2].to_f32_lossy();
            self.put_sliding(0);
        }
        if (l[1].to_f32_lossy()) > p[1] {
            p[1] = l[1].to_f32_lossy();
            self.put_sliding(0);
        } else if p[1] > l[3].to_f32_lossy() {
            p[1] = l[3].to_f32_lossy();
            self.put_sliding(0);
        }
        self.put_view_pos(p);
    }

    /// Computes the base limits from the bounding rectangle of the region at `region_index` in the active nation. With clouds enabled, it also sets the cloud area.
    pub fn compute_base_limits(&self) {
        let app = ctx().sc4();
        let nation = app.get_nation().expect("GetNation");
        let region = nation.get_region(self.region_index().cast_unsigned()).expect("GetRegion");
        let mut r = GridRect::<i32>::default();
        region.get_bounding_rect(&mut r);
        let (limits, cloud) =
            compute_base_limits_math([r.x1, r.y1, r.x2, r.y2], self.margins(), self.get_w(), self.get_h());
        self.put_base_limits(limits);
        self.put_last_live_synced(None);
        if let Some(c) = self.clouds.borrow().clone() {
            c.set_cloud_area(cloud[0], cloud[1], cloud[2], cloud[3]);
        }
    }

    /// Restores the signposts.
    pub fn restore_signposts(&self) {
        let v = self.view();
        region_view_enable_tutorial_arrow(&v, true);
        match self.labels_mode() {
            0 => {
                region_view_set_signpost_mode(&v, 0, true);
                region_view_set_signpost_type(&v, 0, false);
                region_view_enable_labels(&v, false, true);
            }
            1 => {
                region_view_set_signpost_mode(&v, 1, false);
                region_view_set_signpost_type(&v, 0, false);
                region_view_enable_labels(&v, true, true);
            }
            _ => {}
        }
        self.put_signpost_active(false);
        region_view_clear_selection(&v);
    }

    /// Shows the requested panel and hides the others. If the requested panel is already visible, it hides itself and its pair.
    /// Otherwise only panel `a2` is shown. Each panel's flag is set to whether it is `a2`. The pair is moved relative to its anchor and shown, or hidden, and the button is marked checked.
    /// Returns the result of the last recursive child lookup.
    pub fn show_panel(&self, panel_index: i32) -> bool {
        let anchor = self.get_child_window_from_id(REGION_SCREEN_PANEL_ANCHOR_ID);
        let mut sel = panel_index;
        let panels = self.panels.borrow().clone();
        let partners = self.panel_partners.borrow().clone();
        let cur = if panel_index >= 0 { panels.get(panel_index.wrap::<usize>()).cloned().flatten() } else { None };
        if let Some(p) = cur.as_ref().filter(|p| p.is_visible()) {
            p.hide_window();
            if let Some(q) = &partners[panel_index.wrap::<usize>()] {
                q.hide_window();
            }
            sel = -1;
        } else {
            for i in 0..3usize {
                let on = (panel_index.cast_unsigned() as usize) == i;
                if let Some(p) = &panels[i] {
                    p.set_flag(1, on);
                }
                if let Some(q) = &partners[i] {
                    if on {
                        if let Some(a) = &anchor {
                            q.move_relative_to(a, true);
                        }
                        q.show_window();
                    } else {
                        q.hide_window();
                    }
                }
            }
        }
        let mut found = false;
        for (i, id) in REGION_SCREEN_PANEL_BUTTON_IDS.into_iter().enumerate() {
            let c = self.get_child_as_recursive(id, av_win::ids::IID_IGZWINBTN);
            found = c.is_some();
            if let Some(b) = c.as_deref().and_then(av_win::controls::btn::as_btn) {
                av_win::controls::btn::WinBtnInterface::set_checked(b, sel.cast_unsigned() as usize == i);
            }
        }
        found
    }

    /// Finds the regional city matching `x`/`y` and the `size_shift` of the city view entry. If none exists and `create` is set, it creates one at that position with the location's extent: `1 << size_shift` on a side, or a giant location's true rectangle (see [`city_extent_at`]).
    /// The new city is named from the localised string, defaulting to 'New City', then inserted, and a new search is started.
    /// A directory/region path is built along the way but not used afterwards.
    pub fn get_or_create_regional_city(
        &self,
        x: i32,
        y: i32,
        size_shift: i32,
        create: bool,
    ) -> Option<Rc<dyn RegionalCityInterface>> {
        let app = ctx().sc4();
        let nation = app.get_nation().expect("GetNation");
        let region = nation.get_active_region().expect("GetActiveRegion");
        let found = region.get_city(x, y);
        if found.is_some() || !create {
            return found;
        }
        let mut path = nation.get_region_directory();
        path.append(region.get_directory_name().as_str());
        path.append("/");
        drop(path);
        let city = new_regional_city();
        city.init();
        let (w, h) = city_extent_at(&*region, x, y, size_shift);
        city.set_city_size(w, h);
        city.set_position(x, y, false);
        let mut name = EngineString::from("New City");
        ::av_lib::sl_string::load_string(&mut name, 0x6a23_1eaa, 0xaa73_8c4e, None);
        city.set_city_name(&name);
        region.insert_city(Some(&city));
        region.get_city(x, y)
    }

    /// Stores the active region's directory name (copied with strncpy, 64 bytes) in the preferences, sets the position to 0x80000000, and saves the preferences.
    pub fn set_user_preferences_to_current_region(&self) {
        let app = ctx().sc4();
        let region = app.get_nation().expect("GetNation").get_active_region().expect("GetActiveRegion");
        let name = region.get_directory_name();
        let prefs = app.get_preferences();
        preferences_set_region(&*prefs, name.as_str().as_bytes(), i32::MIN, i32::MIN);
        app.save_preferences();
    }

    /// Stores the view center times 256 as the preferred position and saves the preferences. The active-region lookup is called and its result is ignored.
    pub fn set_user_preferences_to_current_position(&self) {
        let app = ctx().sc4();
        if let Some(r) = app.get_nation().expect("GetNation").get_active_region() {
            drop(r.get_name());
        }
        let prefs = app.get_preferences();
        let (x, y) = current_position_preference(self.view_pos(), self.get_w(), self.get_h());
        preferences_set_position(&*prefs, x, y);
        app.save_preferences();
    }

    /// Maps the view center (stored position plus half the window size) into world space using the renderer's view axes, and sends it to the camera control's view-target setter. The pointers are not null-checked.
    pub fn update_renderer_position(&self) -> bool {
        let r = self.renderer.borrow().clone().expect("+0x270 null (the original does not test)");
        let vu = r.get_view_utilities().expect("GetViewUtilities null (the original does not test)");
        let cc = self.camera_control.borrow().clone().expect("+0x268 null (the original does not test)");
        let (axes, scale) = view_utilities_screen_axes(&*vu);
        let t = renderer_target_position(self.view_pos(), self.get_w(), self.get_h(), &axes, scale);
        cc.set_view_target_position(&t)
    }

    /// Shuts down the application services in a fixed order, calling Shutdown before Release on each. The order is: the effects manager and its companion, the lighting manager, the view utilities and the renderer, then the camera control and the 3D camera, then the terrain map and its companions.
    pub fn shutdown_application_services(&self) {
        ctx().set_effects_manager(None);
        if let Some(e) = self.effects_manager.take() {
            e.shutdown();
        }
        ctx().set_lighting_manager(None);
        ctx().set_view_utilities(None);
        ctx().set_renderer(None);
        if let Some(r) = self.renderer.take() {
            r.shutdown();
        }
        if let Some(c) = self.camera_control.take() {
            c.shutdown();
        }
        if let Some(c) = self.camera.take() {
            c.borrow_mut().shutdown();
        }
        ctx().set_terrain_map(None);
        if let Some(t) = self.terrain_map.take() {
            t.shutdown();
        }
        if let Some(a) = self.animation_tick_manager.take() {
            a.shutdown();
        }
    }

    /// The MessageTarget2Interface face of this object.
    pub fn target2(&self) -> Option<framework::message2::TargetRef> {
        self.me.borrow().upgrade().map(|r| r as framework::message2::TargetRef)
    }

    /// Handles messages. A message exposing the command interface is processed by its type, using its two payload values. Otherwise, the preferences-changed message sets the clouds flag from the preferences, and the city-init message sends the camera's view-change message and shows the background.
    pub fn do_message2(&self, m: &framework::message2::MessageRef) -> bool {
        let t = m.get_type();
        if let Some(c) = sl::command_message_face(m) {
            self.process_command(t, &*c.command_parameters(), &*c.command_output());
        } else {
            match_msg!(m {
                msg::PreferencesChanged(_) => {
                    let on = preferences_clouds_on(&*ctx().sc4().get_preferences());
                    if let Some(c) = self.clouds.borrow().clone() {
                        c.set_flag(1, on);
                    }
                }
                msg::CityInitA(_) => {
                    let cc = self.camera_control.borrow().clone().expect("+0x268 null (the original does not test)");
                    camera_control_send_view_change_message(&*cc);
                    self.background.borrow().clone().expect("+0x170 null (the original does not test)").set_flag(1, true);
                }
                _ => {}
            });
        }
        true
    }

    /// Child-window message filter. It always returns false.
    pub fn filter_do_message(&self, _win: Option<&WinRef>, _m: &mut av_win::message::Message) -> bool {
        false
    }
}

/// IDs of the three panels. Each panel's pair uses the ID plus 1.
pub const REGION_SCREEN_PANEL_IDS: [u32; 3] = [0x09eb_ee45, 0xea54_df28, 0x09eb_ee60];
/// Button IDs for the three map-mode buttons.
pub const REGION_SCREEN_MAP_MODE_BUTTON_IDS: [u32; 3] = [0xaba2_90e1, 0xcba2_90ec, 0xaba2_90f6];
/// `PostRegionScreenMessage` of the Shutdown (before / after).
pub const MSG_REGION_SCREEN_SHUTDOWN_BEGIN: u32 = <msg::RegionScreenShutdown as MessageId>::ID;
pub const MSG_REGION_SCREEN_SHUTDOWN_END: u32 = <msg::RegionScreenShutdownEnd as MessageId>::ID;
/// Commands that Shutdown removes from the command server, in order.
/// Init: the 14 commands registered with the command server, in order.
pub const REGION_SCREEN_COMMAND_NAMES: [(u32, &str); 14] = [
    (0x6a93_5e3c, "QuitGame"),
    (0x6a97_57c2, "RegionBitmapLoad"),
    (0x6a93_5cd8, "ScrollLeft"),
    (0x2a94_8275, "ScrollLeftStop"),
    (0x2a94_826e, "ScrollRightStop"),
    (0x6a93_5ce0, "ScrollRight"),
    (0x6a93_5cdd, "ScrollUp"),
    (0x2a94_8272, "ScrollUpStop"),
    (0x2a94_826b, "ScrollDownStop"),
    (0x6a93_5ce2, "ScrollDown"),
    (0x6aa9_fe51, "SetExpandedToolTips"),
    (0x0bb3_c277, "LoadRegion"),
    (0x0bb2_747d, "LoadCity"),
    (0x6a93_5cf1, "Cancel"),
];
pub const REGION_SCREEN_COMMANDS: [u32; 14] = [
    0x6a93_5e3c,
    0x6a97_57c2,
    0x6a93_5cd8,
    0x2a94_8275,
    0x2a94_826e,
    0x6a93_5ce0,
    0x6a93_5cdd,
    0x2a94_8272,
    0x2a94_826b,
    0x6a93_5ce2,
    0x6aa9_fe51,
    0x0bb3_c277,
    0x0bb2_747d,
    0x6a93_5cf1,
];

thread_local! {
    /// While a city import is running, the command `0x6a935e3c` returns early.
    pub static MAC_IS_IN_IMPORT_PROCESS: Cell<bool> = const { Cell::new(false) };
}

/// Computes the centre of mass of the buffer's lit pixels. The area is the buffer's width and height. The buffer is locked for reading, and for each row the bits and stride are read along with the high byte of each u16. Row sums are kept in 32-bit integers and widened to 64-bit for the total. The buffer is then unlocked, and the total is halved with a shift before dividing. Without a lock, or when the sum is not positive, the result is half the area, computed in 32-bit.
pub fn city_center_of_mass(buf: &dyn BufferInterface) -> (i32, i32) {
    let area = buf.get_buffer_area();
    let (w, h) = (area.right, area.bottom);
    if !buf.lock(0x40) {
        return (w / 2, h / 2);
    }
    let (mut sx, mut sy, mut s) = (0i64, 0i64, 0i64);
    let mut y = 0i32;
    while y < h {
        let bits = buf.get_color_surface_bits();
        let stride = buf.get_color_surface_stride();
        let (mut rx, mut ry, mut rs) = (0i32, 0i32, 0i32);
        if w > 0 {
            // The row offset is multiplied in 32 bits and zero-extended when added to the address.
            let row = (stride.cast_unsigned()).wrapping_mul(y.cast_unsigned()) as usize;
            for x in 0..w {
                // SAFETY: the locked buffer covers `stride * h` bytes (BufferInterface's contract).
                let vp = unsafe { bits.add(row + x.wrap::<usize>() * 2) };
                // SAFETY: `vp` is inside the locked buffer; unaligned read.
                let v = i32::from(unsafe { std::ptr::read_unaligned(vp as *const u16) }) >> 8;
                if v != 0 {
                    rx = rx.wrapping_add(v.wrapping_mul(x));
                    ry = ry.wrapping_add(v.wrapping_mul(y));
                    rs = rs.wrapping_add(v);
                }
            }
        }
        sx = sx.wrapping_add(i64::from(rx));
        sy = sy.wrapping_add(i64::from(ry));
        s = s.wrapping_add(i64::from(rs));
        y += 1;
    }
    buf.unlock(0x40);
    if s > 0 {
        let half = ((s.cast_unsigned()) >> 1).cast_signed();
        (((sx + half) / s).trunc::<i32>(), ((sy + half) / s).trunc::<i32>())
    } else {
        (w / 2, h / 2)
    }
}

/// Recalculates the city snapshot images using an injected buffer creator, the same graphics-service creator that the resampler uses. The first and second images are shifted by the subpixel offset (1 minus the fractional x and y, in double precision). When both are shifted, the third and fourth images are shifted too. A mask for the new first image is created with size {9, 32}, and it is released if creation fails. The masks are converted to alpha, the three span lists are built with shifts 0, 8 and 16, the second mask pair is converted to alpha, and the centre of mass is stored. The new image pointers are unwrapped with `expect`, since they are not checked for failure.
pub fn recalculate_images_from_city_snapshots_with(
    city: &mut CitySnapshotImages,
    create: &dyn Fn() -> Option<Rc<dyn BufferInterface>>,
) {
    let img_old = city.image.clone();
    let span_old = city.span_source.take();
    let (x, y) = (f64::from(city.x), f64::from(city.y));
    let kx = 1.0 - (x - x.floor());
    let ky = 1.0 - (y - y.floor());
    resample_with(span_old.as_ref(), &mut city.span_source, kx, ky, create);
    city.image = None;
    resample_with(img_old.as_ref(), &mut city.image, kx, ky, create);
    if city.map_image.is_some() && city.map_mask_image.is_some() {
        let map_img = city.map_image.take();
        let map_mask = city.map_mask_image.take();
        resample_with(map_img.as_ref(), &mut city.map_image, kx, ky, create);
        resample_with(map_mask.as_ref(), &mut city.map_mask_image, kx, ky, create);
    }
    city.mask = None;
    if let Some(m) = create() {
        city.mask = Some(m.clone());
        let a = city.image.as_ref().expect("+0x20 null (the original does not test)").get_buffer_area();
        let ct = graphic::color_type::BufferColorType::new(9, 32);
        if !m.init(a.right.wrapping_sub(a.left).cast_unsigned(), a.bottom.wrapping_sub(a.top).cast_unsigned(), ct) {
            city.mask = None;
        }
    }
    let img = city.image.clone().expect("+0x20 null (the original does not test)");
    let span = city.span_source.clone().expect("+0x28 null (the original does not test)");
    move_mask_to_alpha(&*img, &*span);
    create_span_list(&*span, 0, &mut city.spans, false);
    create_span_list(&*span, 8, &mut city.pixel_spans, true);
    create_span_list(&*span, 16, &mut city.grid_spans, true);
    if let (Some(a), Some(b)) = (city.map_image.clone(), city.map_mask_image.clone()) {
        move_mask_to_alpha(&*a, &*b);
    }
    city.center = city_center_of_mass(&*span);
    drop(span_old);
    drop(img_old);
}

/// The members of the region city view that the snapshot image recalculation reads and writes,
/// with the buffers as `graphic::buffer::BufferInterface` (the trait used by Resample and the other buffer routines).
#[derive(Default)]
pub struct CitySnapshotImages {
    pub x: f32,
    pub y: f32,
    pub image: Option<Rc<dyn BufferInterface>>,
    pub span_source: Option<Rc<dyn BufferInterface>>,
    pub map_image: Option<Rc<dyn BufferInterface>>,
    pub map_mask_image: Option<Rc<dyn BufferInterface>>,
    pub mask: Option<Rc<dyn BufferInterface>>,
    pub spans: Vec<u32>,
    pub pixel_spans: Vec<u32>,
    pub grid_spans: Vec<u32>,
    pub center: (i32, i32),
}

/// Creates the regional terrain view as a 3D view object. At start-up it is added to the view-object list, and the `Rc` holds the reference.
fn regional_terrain_view_object() -> Rc<dyn ViewObject3DInterface> {
    RegionalTerrainView::new_rc()
}
/// Wraps the string in a temporary variant (copying its characters), sets it as parameter `i` of the result set, then drops the temporary.
fn set_parameter_string(p: &dyn CommandParameterSetInterface, i: u32, s: &EngineString) {
    let v = ::av_lib::property::VariantCom::new();
    let t = s.to_char();
    v.ref_rz_char_2(t.as_ptr().cast::<c_char>(), s.strlen().trunc::<u32>());
    p.set_parameter(i, &v);
}
/// The WinRegionScreen itself as WinInterface (target of `SetupScript`).
fn region_screen_win_ref(s: &WinRegionScreen) -> WinRef {
    s.base.this().expect("cSC4WinRegionScreen vivo")
}

/// Creates the 3D camera behind a `RefCell`, so that the camera control and the 3D renderer can share and read it.
fn new_s3d_camera() -> Rc<std::cell::RefCell<Camera>> {
    Rc::new(RefCell::new(::av_scene3d::camera::Camera::new()))
}
/// Initialises the 3D camera.
fn camera_init(c: &std::cell::RefCell<Camera>) {
    c.borrow_mut().init();
}
/// Creates the 3D renderer.
/// Unlike the original game, the class belongs to avenue, which av_ui does not reach, so it comes from COM
/// (0xe9c622d8/0x681bd529), the same renderer as the game's director uses.
fn new_3d_render() -> Rc<dyn Render3DInterface> {
    ctx().create::<dyn Render3DInterface>(0xe9c6_22d8).expect("cSC43DRender (GZCOM 0xe9c622d8)")
}
/// The graphic system's second interface (lookup 0xc47b747c), and its `get_gdriver` method.
fn gs2_and_gdriver() -> Gs2AndGDriver {
    let gs2 = ctx().try_gs2();
    let gd = gs2.as_ref().and_then(|g| g.get_gdriver());
    (gs2, gd)
}
/// The view utilities and lighting manager, the same ones the 3D renderer uses.
fn set_sp_view_utilities_and_lighting(vu: Option<Rc<ViewUtilities>>, lm: Option<Rc<dyn LightingManagerInterface>>) {
    ctx().set_view_utilities(vu);
    ctx().set_lighting_manager(lm);
}
/// Removes a command from the command server.
fn command_server_unregister(cs: &dyn sl::CommandServerInterface, cmd: u32) {
    cs.unregister_command(cmd);
}
/// Forces a garbage collection on the resource manager.
fn rm_slot_158(rm: &dyn persist::iface::PersistResourceManagerInterface) {
    rm.force_garbage_collection();
}
/// Removes every message notification this window has registered with the message server. The window is the target, and the message types are removed in ascending order.
fn notification_remove_all(s: &WinRegionScreen) {
    let Some(ms2) = ctx().try_ms2() else { return };
    let Some(t) = s.target2() else { return };
    let types: Vec<u32> = s.notification.borrow().types().collect();
    for ty in types {
        ms2.remove_notification(&t, ty);
    }
}
/// Registers all message notifications for this window with the message server.
fn notification_add_all(s: &WinRegionScreen) {
    let Some(ms2) = ctx().try_ms2() else { return };
    let Some(t) = s.target2() else { return };
    let types: Vec<u32> = s.notification.borrow().types().collect();
    for ty in types {
        ms2.add_notification(&t, ty);
    }
}
/// Reads one byte of the preferences at `off`, such as the grid, label and map-mode flags.
fn preferences_byte(p: &Preferences, off: usize) -> u8 {
    p.u8_at(off)
}
/// Command 0x6aa9fe51 toggles or writes this preference.
fn preferences_f0a(set: Option<bool>) -> bool {
    let p = ctx().preferences();
    if let Some(v) = set {
        p.set_u8(0xf0a, u8::from(v));
    }
    p.u8_at(0xf0a) != 0
}
/// The terrain buffer of the new city specification is released before `RequestNewCity`.
fn new_city_spec_release_200(s: &NewCitySpec) {
    if let Some(b) = s.terrain_buffer.borrow_mut().take() {
        framework::refcount::release(&*b); // Releases the reference acquired when the class object was obtained through the query.
    }
}
/// `UI::GetWindowChildrenSet` / `GetWindowChildrenNotInSet` / `AlignWindowSetToWindow`
/// (`::av_advisors::n_sc4_ui`).
fn window_children_set(w: &dyn WinInterface) -> ::av_advisors::n_ui::WinSet {
    let mut set = std::collections::BTreeSet::default();
    if let Some(me) = w.win().this() {
        ::av_advisors::n_ui::get_window_children_set(&me, &mut set);
    }
    set
}
fn window_children_not_in_set(
    w: &dyn WinInterface,
    before: &::av_advisors::n_ui::WinSet,
) -> ::av_advisors::n_ui::WinSet {
    let mut set = std::collections::BTreeSet::default();
    if let Some(me) = w.win().this() {
        ::av_advisors::n_ui::get_window_children_not_in_set(&me, before, &mut set);
    }
    set
}
fn align_window_set_to_window(set: &::av_advisors::n_ui::WinSet, w: &dyn WinInterface) {
    ::av_advisors::n_ui::align_window_set_to_window(set, w.win().this().as_ref());
}
/// CreateWindowFromScript({0x96a006b0, group, instance}, parent, id).
fn create_window_from_script(instance: u32, parent: &dyn WinInterface, id: u32) -> Option<WinRef> {
    let key = PersistResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: instance };
    ::av_lib::utility::game_create_window_from_script(&key, Some(&parent.win().this()?), id)
}
/// The region view, from the type-erased handle, as a `RegionView`.
fn region_view_concrete(v: &Rc<RegionView>) -> Rc<RegionView> {
    v.clone()
}

impl WinRegionScreen {
    /// Recalculates the city snapshot images, using the game's graphics service as the buffer creator. See [`recalculate_images_from_city_snapshots_with`] for the steps.
    pub fn recalculate_images_from_city_snapshots(&self, city: &mut crate::region_view::RegionViewCity) {
        assert!(self.gs.borrow().is_some(), "+0x248 null (the original does not test)");
        let mut img = CitySnapshotImages {
            x: city.x,
            y: city.y,
            image: unwrap_gbuf(city.image.as_ref()),
            span_source: unwrap_gbuf(city.span_source.as_ref()),
            map_image: unwrap_gbuf(city.map_image.as_ref()),
            map_mask_image: unwrap_gbuf(city.buffer_38.as_ref()),
            ..Default::default()
        };
        recalculate_images_from_city_snapshots_with(&mut img, &new_graphic_buffer);
        Self::store_images(city, img);
    }

    /// The buffers of the [`CitySnapshotImages`] back into the RegionViewCity (the cGBuf of av_win is the
    /// same BufferInterface in the original).
    fn store_images(city: &mut crate::region_view::RegionViewCity, img: CitySnapshotImages) {
        city.image = wrap_gbuf(img.image.as_ref());
        city.span_source = wrap_gbuf(img.span_source.as_ref());
        city.map_image = wrap_gbuf(img.map_image.as_ref());
        city.buffer_38 = wrap_gbuf(img.map_mask_image.as_ref());
        city.mask = wrap_gbuf(img.mask.as_ref());
        city.spans = img.spans;
        city.spans_a0 = img.pixel_spans;
        city.grid_spans = img.grid_spans;
        city.value_b8 = u64::from(img.center.0.cast_unsigned()) | u64::from(img.center.1.cast_unsigned()) << 32;
    }

    /// Sets the first and second images to the default pair of a city of size class `size` spanning `extent` region
    /// units (see [`default_snapshot_pair`]). Which default set is used depends on whether the active region's base
    /// terrain type is 1. The third and fourth images are released.
    fn set_city_snapshots_to_default(&self, img: &mut CitySnapshotImages, size: u8, extent: (i32, i32)) {
        let app = ctx().sc4();
        let t =
            app.get_nation().expect("GetNation").get_active_region().expect("GetActiveRegion").get_base_terrain_type();
        let terrain_set = if t.cast_unsigned() == 1 { 3 } else { 0 };
        let [image, span_source] = default_snapshot_pair(&self.default_snapshots.borrow(), terrain_set, size, extent);
        img.image = image;
        img.span_source = span_source;
        img.map_image = None;
        img.map_mask_image = None;
    }

    /// Places the cities of region `region_index` in drawing order. Each location becomes a region-view city with its corners, size and screen position. Each city takes its snapshot images from the save (with sizes checked) or from the defaults, and the defaults are also used when an image is all black. The snapshot images are then recalculated, and each city is added to the view in vector order. Finally the base limits are computed. Reading the save stays with the game's city-snapshot service.
    pub fn put_cities_in_view(&self) {
        let app = ctx().sc4();
        let nation = app.get_nation().expect("GetNation");
        let region = nation.get_region(self.region_index().cast_unsigned()).expect("GetRegion");
        let mut locs: Vec<Region_cLocation> = Vec::new();
        region.get_city_locations(&mut locs);
        locs.sort_by(|a, b| {
            let (ka, kb) = ([a.x, a.y, a.size], [b.x, b.y, b.size]);
            if city_drawing_order_less(&ka, &kb) {
                std::cmp::Ordering::Less
            } else if city_drawing_order_less(&kb, &ka) {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        });
        let mut out = Vec::with_capacity(locs.len());
        for loc in &locs {
            let mut city = new_region_view_city();
            let (side_x, side_y) = city_extent_at(&*region, loc.x, loc.y, loc.size);
            let far_x = loc.x.wrapping_add(side_x).wrapping_sub(1);
            let far_y = loc.y.wrapping_add(side_y).wrapping_sub(1);
            city.f0 = u64::from(far_x.cast_unsigned()) | u64::from(far_y.cast_unsigned()) << 32;
            city.f8 = u64::from(loc.x.cast_unsigned()) | u64::from(loc.y.cast_unsigned()) << 32;
            city.byte_18 = loc.size.trunc::<u8>();
            (city.x, city.y) = region_city_anchor(loc.x, loc.y, (side_x, side_y));
            let mut img = CitySnapshotImages { x: city.x, y: city.y, ..Default::default() };
            self.set_city_snapshots_to_default(&mut img, city.byte_18, (side_x, side_y));
            if let Some(rc) = region.get_city(loc.x, loc.y) {
                let mut path = EngineString::new();
                rc.get_city_save_file_path(&mut path);
                if !path.as_str().is_empty() {
                    // Releases the four output images, then loads the region-view thumbnails from the path into them.
                    img.image = None;
                    img.span_source = None;
                    img.map_image = None;
                    img.map_mask_image = None;
                    let first = ::av_lib::load_save_region_view_thumbnail::read_city_region_view_thumbnails_from_path(
                        &path,
                        &mut img.image,
                        &mut img.span_source,
                        Some(&mut img.map_image),
                        Some(&mut img.map_mask_image),
                    );
                    let mut ok = first && img.image.is_some();
                    if ok {
                        let d20 = buf_dims(&**img.image.as_ref().unwrap());
                        if let Some(m) = img.span_source.as_ref() {
                            ok = buf_dims(&**m) == d20;
                        }
                        if let (Some(a), Some(b)) = (img.map_image.as_ref(), img.map_mask_image.as_ref())
                            && (buf_dims(&**a) != buf_dims(&**b) || buf_dims(&**a) != d20)
                        {
                            img.map_mask_image = None;
                            img.map_image = None;
                        }
                    }
                    if !ok {
                        self.set_city_snapshots_to_default(&mut img, city.byte_18, (side_x, side_y));
                    }
                    if img.map_image.is_none() || img.map_mask_image.is_none() {
                        img.map_image = None;
                        img.map_mask_image = None;
                    }
                }
                city.city = Some(rc.clone());
                // Locks the image for reading. If no pixel has any RGB colour, the defaults are used.
                if let Some(i20) = img.image.clone()
                    && i20.lock(0x800)
                {
                    let (w, h) = buf_dims(&*i20);
                    let any = (0..h.max(0)).any(|y| {
                        (0..w.max(0)).any(|x| i20.get_pixel(x.cast_unsigned(), y.cast_unsigned()) & 0x00ff_ffff != 0)
                    });
                    i20.unlock(0x800);
                    if !any {
                        self.set_city_snapshots_to_default(&mut img, city.byte_18, (side_x, side_y));
                    }
                }
            }
            recalculate_images_from_city_snapshots_with(&mut img, &new_graphic_buffer);
            Self::store_images(&mut city, img);
            // The span source is released after the recalculation.
            city.span_source = None;
            out.push(Rc::new(city));
        }
        let v = self.view();
        for c in &out {
            v.add_city(c.clone());
        }
        *self.cities.borrow_mut() = out;
        self.compute_base_limits();
    }

    /// Sets up the regional 3D services. The region's rectangle, limited to 32 cells per side and scaled by 16, gives the regional terrain map, which becomes the shared terrain map. The 3D camera and camera control are fetched from the services or created, then initialised. The camera control gets the viewport size and a city size derived from the region width, and is initialised with the camera.
    /// The 3D renderer is configured with the graphics system, viewport size, driver, camera, camera control and transparent background. Its map scale is the region's cell count rounded up to 64-cell blocks, with a minimum of 1. It is initialised, given the terrain view object, and set to a custom magnification of 0.25. The view utilities, lighting manager and renderer are shared, the renderer position is updated, and the effects manager is fetched and initialised. Finally the message types 0x2b96b3ea and 0xab96b05f are subscribed on the message server.
    pub fn init_application_services(&self) {
        // Releases the old one, creates the new one, and calls Init without a test.
        self.animation_tick_manager.replace(None);
        let atm = ctx().create::<dyn AnimationTickManagerInterface>(0xa9c7_3857);
        self.animation_tick_manager.replace(atm.clone());
        atm.expect("+0x250 null (the original does not test)").init();
        let app = ctx().sc4();
        let region =
            app.get_nation().expect("GetNation").get_region(self.region_index().cast_unsigned()).expect("GetRegion");
        let mut r = GridRect::<i32>::default();
        region.get_bounding_rect(&mut r);
        let cx = (r.x2 - r.x1 + 1).min(32);
        let cz = (r.y2 - r.y1 + 1).min(32);
        let (map_w, map_h) = (cx << 4, cz << 4);
        let tm = RegionalTerrainMap::new(256.0, 0.0, map_w, map_h, map_w | 1, 64.0);
        self.terrain_map.replace(Some(tm.clone()));
        tm.init();
        ctx().set_terrain_map(Some(tm.clone() as Rc<dyn TerrainMapInterface>));
        if self.camera.borrow().is_none() {
            // Unlike the original game, this always uses `new`, like the pre-city setup in avenue.
            // The port's COM class 0xe9c6262a is `av_scene3d::com::CameraCom`, not the cell that the
            // camera control and the 3D renderer read.
            let c = new_s3d_camera();
            self.camera.replace(Some(c));
        }
        let cam = self.camera.borrow().clone().expect("+0x260");
        camera_init(&cam);
        if self.camera_control.borrow().is_none() {
            // COM()->GetClassObject(0xc9c628ec, 0xc9c628ec), whose factory is `new
            // CameraControlImpl` (COM_CreateCameraControl); the original's `new` fallback
            // never runs, the class being registered by the game's director.
            let c = ctx()
                .create::<dyn CameraControlInterface>(CLSID_CAMERA_CONTROL)
                .expect("cSC4CameraControl (GZCOM 0xc9c628ec)");
            self.camera_control.replace(Some(c));
        }
        let cc = self.camera_control.borrow().clone().expect("+0x268");
        cc.set_viewport_size(self.get_w(), self.get_h());
        let w = (((r.x2 - r.x1) << 10) + 1024).to_f32_lossy();
        let d = (((r.y2 - r.y1) << 10) + 1024).to_f32_lossy();
        cc.set_city_size(w, d);
        cc.init(&Vector3 { x: 512.0, y: 0.0, z: 512.0 }, Some(&cam));
        let (gs2, gdriver) = gs2_and_gdriver();
        let rd = new_3d_render();
        self.renderer.replace(Some(rd.clone()));
        rd.set_graphic_system(gs2.as_ref());
        rd.set_viewport_size(self.get_w().cast_unsigned(), self.get_h().cast_unsigned());
        rd.set_g_driver(gdriver.as_ref());
        rd.set_camera(Some(&cam));
        rd.set_camera_control(Some(&cc));
        rd.enable_transparent_background(true);
        // Rounds the cell count up to whole blocks of 64 using an arithmetic shift.
        let blocks_x = (map_w + 63) >> 6;
        let blocks_z = (map_h + 63) >> 6;
        let scale = blocks_x.max(blocks_z);
        rd.set_map_scale_factor(if scale > 0 { scale } else { 1 });
        rd.init();
        let tv = regional_terrain_view_object();
        rd.add_view_object(Some(&tv), 0, 0);
        drop(tv);
        cc.set_custom_magnification(0.25);
        set_sp_view_utilities_and_lighting(rd.get_view_utilities(), rd.get_lighting_manager());
        ctx().set_renderer(Some(rd.clone()));
        self.update_renderer_position();
        self.effects_manager.replace(None);
        let em = ctx().create::<dyn EffectsManagerInterface>(0x4982_2f75);
        self.effects_manager.replace(em.clone());
        em.clone().expect("+0x258 null (the original does not test)").init();
        ctx().set_effects_manager(em);
        if ctx().try_ms2().is_some() {
            let ms2 = ctx().ms2();
            ms2.post(&msg::CityInitA::default(), false);
            ms2.post(&msg::CityInitB::default(), false);
        }
    }

    pub fn load_gui(&self) {
        let before = window_children_set(self.as_win());
        if let Some(w) = create_window_from_script(0xaa92_0991, self.as_win(), REGION_SCREEN_PANEL_ANCHOR_ID) {
            let win_w = self.get_w().cast_unsigned();
            let win_h = self.get_h().cast_unsigned();
            w.get_w();
            let child_h = w.get_h().cast_unsigned();
            let three_h = win_h.wrapping_mul(3);
            let x = if win_w > three_h { (win_w.cast_signed() / 3) + 5 } else { 5 };
            w.win_move_to(x, win_h.wrapping_add(2).wrapping_sub(child_h).cast_signed());
            w.pull_to_front();
            w.enum_children(0x22ba_0121, &mut |p, id, c| setup_script(p, id, c, Some(&region_screen_win_ref(self))));
            w.set_flag(0x800, false);
        }
        let added = window_children_not_in_set(self.as_win(), &before);
        align_window_set_to_window(&added, self.as_win());
        for id in [0x6a91_dc16u32, 0x6a91_dc15] {
            if let Some(w) = self.get_child_window_from_id_recursive(id) {
                w.enum_children(0x22ba_0121, &mut |p, id, c| {
                    setup_script(p, id, c, Some(&region_screen_win_ref(self)))
                });
            }
        }
        for (i, id) in REGION_SCREEN_PANEL_IDS.into_iter().enumerate() {
            if let Some(p) = self.get_child_window_from_id(id) {
                self.panels.borrow_mut()[i] = Some(p.clone());
                p.hide_window();
                p.enum_children(0x22ba_0121, &mut |pp, id, c| {
                    setup_script(pp, id, c, Some(&region_screen_win_ref(self)))
                });
                if let Some(q) = self.get_child_window_from_id(id.wrapping_add(1)) {
                    self.panel_partners.borrow_mut()[i] = Some(q.clone());
                    q.hide_window();
                }
            }
        }
        let a =
            self.get_child_window_from_id(REGION_SCREEN_PANEL_ANCHOR_ID).expect("anchor (the original does not test)");
        a.set_flag(0x800, true);
        a.pull_to_front();
        a.set_flag(0x800, false);
        let app = ctx().sc4();
        let nation = app.get_nation().expect("GetNation");
        if nation.get_region_count() <= 1 {
            self.get_child_window_from_id_recursive(0x2a5b_0002)
                .expect("0x2a5b0002 (the original does not test)")
                .set_flag(2, false);
        }
        let info_win = create_window_from_script(0xabc0_ed33, self.as_win(), 0x0bb0_f5e7);
        if let Some(w) = &info_win {
            let ww = w.get_w();
            let wh = w.get_h();
            w.win_move_to(self.get_w() - 5 - ww, self.get_h() - 5 - wh);
            w.pull_to_front();
            w.enum_children(0x22ba_0121, &mut |p, id, c| setup_script(p, id, c, Some(&region_screen_win_ref(self))));
            w.set_flag(0x800, false);
            w.hide_window();
        }
        let sib =
            info_win.as_deref().and_then(|w| av_win::controls::utils::find_sibling_as(w, 0x6bb9_2bca, 0x22ba_0121));
        if let Some(w) = &sib {
            let ww = w.get_w();
            let wh = w.get_h();
            w.win_move_to(self.get_w() - 10 - ww, self.get_h() - 10 - wh);
            w.pull_to_front();
            w.enum_children(0x22ba_0121, &mut |p, id, c| setup_script(p, id, c, Some(&region_screen_win_ref(self))));
            w.set_flag(0x800, false);
            w.hide_window();
        }
        drop(sib);
        self.update_population();
        let region = nation.get_region(self.region_index().cast_unsigned()).expect("GetRegion");
        let name_win =
            self.get_child_window_from_id_recursive(0xea5b_d179).expect("0xea5bd179 (the original does not test)");
        name_win.set_caption(region.get_name().as_str());
        let prefs = app.get_preferences();
        let grid = preferences_byte(&*prefs, 0xf04);
        let labels = preferences_byte(&*prefs, 0xf05);
        self.put_labels_mode(i32::from(labels != 0));
        let view = region_view_concrete(&self.view());
        view.enable_grid(grid != 0);
        let set_btn = |id: u32, on: bool| {
            if let Some(b) = self.get_child_as_recursive(id, av_win::ids::IID_IGZWINBTN)
                && let Some(b) = av_win::controls::btn::as_btn(&*b)
            {
                av_win::controls::btn::WinBtnInterface::set_checked(b, on);
            }
        };
        set_btn(0xea5a_96e6, grid != 0);
        set_btn(0xca5c_fee2, labels != 0);
        let mode = u32::from(preferences_byte(&*prefs, 0xf06));
        let mode = if mode >= 3 { 0 } else { mode };
        for (i, id) in REGION_SCREEN_MAP_MODE_BUTTON_IDS.into_iter().enumerate() {
            set_btn(id, mode as usize == i);
        }
        view.set_map_mode(mode.cast_signed());
        let hide_legend = self.legend_hidden();
        av_win::controls::utils::set_window_visible(self.as_win(), 0x0bb0_f5e7, !hide_legend && mode != 0, true);
        av_win::controls::utils::set_window_visible(self.as_win(), 0x6bb9_2bca, mode != 0 && hide_legend, true);
        self.restore_signposts();
        if let Some(b) = self.get_child_as_recursive(0x4a77_9a1a, av_win::ids::IID_IGZWINBTN) {
            b.set_flag(1, false);
            b.set_flag(2, false);
        }
        self.sync_panel_extras();
    }

    /// Always returns false. The arrow keys move the keyboard vector of the region scroll by the scroll step. The zero factor is kept, so NaN and the sign of the step carry through.
    pub fn process_command(
        &self,
        cmd: u32,
        params: &dyn CommandParameterSetInterface,
        output: &dyn CommandParameterSetInterface,
    ) -> bool {
        let scroll = || self.scroll.borrow().clone().expect("+0x288 null (the original does not test)");
        let set_kv = |i: usize, v: f32| {
            let s = scroll();
            let mut k = s.key_vector();
            k[i] = v;
            s.put_key_vector(k);
        };
        let step = || scroll().edge_step();
        let read_string = |p: &dyn CommandParameterSetInterface| {
            let mut name = EngineString::new();
            p.index(0).expect("parameter 0 (the original does not test)").get_val_string(&mut name);
            name
        };
        match cmd {
            0x6a93_5e3c => {
                if MAC_IS_IN_IMPORT_PROCESS.with(std::cell::Cell::get) {
                    return false;
                }
                let close_flag = params.index(0).expect("parameter 0").get_val_bool_2();
                self.set_user_preferences_to_current_region();
                self.set_user_preferences_to_current_position();
                ctx().sc4().request_quit_from_region(!close_flag);
            }
            0x2a94_826b | 0x2a94_8272 => set_kv(1, 0.0f32 * step()),
            0x6a93_5ce2 => set_kv(1, step()),
            0x6a93_5cdd => set_kv(1, -step()),
            0x6a93_5cd8 => set_kv(0, -step()),
            0x2a94_826e | 0x2a94_8275 => set_kv(0, 0.0f32 * step()),
            0x6a93_5ce0 => set_kv(0, step()),
            0x6aa9_fe51 => {
                let v = match params.get_parameter(0) {
                    None => !preferences_f0a(None),
                    Some(p) => p.get_val_bool_2(),
                };
                preferences_f0a(Some(v));
            }
            0x6a93_5cf1 => region_view_concrete(&self.view()).clear_selection(),
            0x6a97_57c2 => self.make_whole_region(),
            0x0bb2_747d => {
                let mut name = read_string(params);
                let cmp = |i: u32, s: &std::ffi::CStr| params.compare_parameter_string(i, s.as_ptr(), false) != 0;
                let size = if cmp(1, c"small") {
                    0
                } else if cmp(1, c"medium") {
                    1
                } else if cmp(1, c"large") {
                    2
                } else if cmp(1, c"any") {
                    3
                } else {
                    params.index(1).expect("parameter 1").get_val_uint32_2()
                };
                let empty = cmp(2, c"empty");
                let name_in = EngineString::from_str(name.as_str());
                if self.launch_city(&name_in, size, &mut name, empty) {
                    set_parameter_string(output, 0, &name);
                } else {
                    output.set_status_parameter_value(2);
                }
            }
            0x0bb3_c277 => {
                let name = read_string(params);
                if !self.load_region(&name) {
                    output.set_status_parameter_value(2);
                }
            }
            _ => {}
        }
        false
    }

    /// Stores the position and the city's save path. With a path, the city is loaded. Without a path, or if loading fails, the pending city in the new-city specification is released and a new city is requested. The active region is fetched but ignored. Reference counting around the call is handled by the caller's `Rc`.
    pub fn launch_regional_city(&self, city: &mut Option<Rc<dyn RegionalCityInterface>>) -> bool {
        self.set_user_preferences_to_current_position();
        let app = ctx().sc4();
        drop(app.get_nation().expect("GetNation").get_active_region());
        let c = city.clone().expect("null city (the original does not test)");
        let mut path = EngineString::new();
        c.get_city_save_file_path(&mut path);
        if !path.as_str().is_empty() && app.load_city(&path, city) {
            return true;
        }
        new_city_spec_release_200(&app.get_new_city_specification());
        app.request_new_city(city)
    }

    pub fn shutdown_impl(&self) -> bool {
        if !self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        self.post_region_screen_message::<msg::RegionScreenShutdown>();
        if let Some(b) = { self.background.borrow().clone() } {
            self.child_delete(&b);
            self.background.replace(None);
        }
        if let Some(v) = { self.region_view.borrow().clone() } {
            let w: WinRef = v.clone();
            self.child_delete(&w);
            self.region_view.replace(None);
        }
        notification_remove_all(self);
        if let Some(cs) = ctx().try_command_server() {
            for c in REGION_SCREEN_COMMANDS {
                command_server_unregister(&*cs, c);
            }
        }
        // The RegionViewCity objects destroyed from the end to the start.
        let mut v = self.cities.take();
        while v.pop().is_some() {}
        self.shutdown_application_services();
        self.gs.replace(None);
        self.clouds.replace(None);
        self.released_object_1a8.replace(None);
        self.scroll.replace(None);
        self.key_accelerator.replace(None);
        for i in 0..3 {
            let p = self.panels.borrow_mut()[i].take();
            drop(p);
        }
        for i in 0..3 {
            let p = self.panel_partners.borrow_mut()[i].take();
            drop(p);
        }
        for i in 0..6 {
            for j in 0..2 {
                let b = self.default_snapshots.borrow_mut()[i][j].take();
                drop(b);
            }
        }
        if let Some(rm) = ctx().try_rm() {
            rm_slot_158(&*rm);
        }
        av_win::win::base::shutdown(self.as_win());
        self.post_region_screen_message::<msg::RegionScreenShutdownEnd>();
        true
    }

    /// Does nothing without the message server. Otherwise it posts a message of the catalog type `M`, with no payload, to the server.
    pub fn post_region_screen_message<M: MessageId<Data = M> + Default>(&self) {
        let Some(ms2) = ctx().try_ms2() else { return };
        ms2.post(&M::default(), false);
    }
    /// Does nothing without the message server. Otherwise it posts a standard message of the uncatalogued type `t` to the server.
    pub fn post_raw_region_screen_message(&self, t: u32) {
        let Some(ms2) = ctx().try_ms2() else { return };
        use framework::message2::Message2;
        let m = framework::message2::StandardMessage::new();
        m.set_type(t);
        let m: framework::message2::MessageRef = m;
        ms2.message_post(&m, false);
    }
    /// Sums the population of the existing cities in the region, without creating any. The total is formatted with the language utility's number formatter and set as the caption of the population window. The window is not checked for null. The size shift has no effect because no cities are created.
    pub fn update_population(&self) {
        let pts: Vec<(i32, i32)> = self
            .cities
            .borrow()
            .iter()
            .map(|c| ((c.f8.trunc::<u32>()).cast_signed(), ((c.f8 >> 32) as u32).cast_signed()))
            .collect();
        let mut total = 0i32;
        for (x, y) in pts {
            if let Some(c) = self.get_or_create_regional_city(x, y, 0, false) {
                total = total.wrapping_add(c.get_population());
            }
        }
        let lu = crate::win_region_view::language_utility();
        let mut s = String::new();
        lu.make_number_string(i64::from(total), &mut s);
        let w = self
            .get_child_window_from_id_recursive(0xc9e4_1918)
            .expect("window 0xc9e41918 (the original does not test)");
        w.set_caption(&s);
    }
    /// Reads the tunable values from the region's exemplar. If the exemplar cannot be found, nothing changes. Otherwise the values are read into the region fields: the terrain size values, the float value, margins, erosion values, colours, byte values and base terrain heights for both types, height scale floats, cloud opacity for each entry, and colours for the view. An absent property leaves the existing value unchanged.
    pub fn read_tunable_values(&self) -> u64 {
        use ::av_lib::property::PropertyHelp as H;
        let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x690f_693f, instance_id: 0xaa38_3bfe };
        let Some(ex) = sl::get_resource::<dyn ResExemplarInterface>(&key) else { return 0 };
        let h = ex.as_isc_property_holder().expect("AsISCPropertyHolder (the original does not test)");
        let h: &dyn PropertyHolderInterface = &*h;
        let u32p = |id: u32, mut v: u32| {
            H::get_property_value_uint32(h, id, &mut v);
            v
        };
        // Reads a 32-bit float property into the given cell.
        let f32p = |id: u32, mut v: f32| {
            if let Some(p) = h.get_property(id) {
                p.get_property_value_mut().get_val_float32(&mut v);
            }
            v
        };
        let u8p = |id: u32, mut v: u8| {
            H::get_property_value_uint8(h, id, &mut v);
            v
        };
        if let Some(sc) = self.scroll.borrow().clone() {
            sc.put_dead_radius(u32p(0xca38_3ca4, sc.dead_radius()));
            sc.put_max_radius(u32p(0xca38_3ca3, sc.max_radius()));
            sc.put_speed_divisor(f32p(0xca38_3ca7, sc.speed_divisor()));
        }
        let mut m = self.margins();
        H::get_property_value_sint32(h, 0xca38_3ca5, &mut m[0]);
        H::get_property_value_sint32(h, 0xca38_3ca6, &mut m[1]);
        self.put_margins(m);
        let mut st = region_screen_statics();
        st.read_tunables = true;
        for (i, id) in [0xca38_3ca8u32, 0xca38_3ca9, 0xca38_3caa].into_iter().enumerate() {
            H::get_property_value_uint32(h, id, &mut st.erosion[i]);
        }
        let mut col = self.colors();
        H::get_property_value_uint32(h, 0xca38_3cab, &mut col[0]);
        H::get_property_value_uint32(h, 0xca38_3cac, &mut col[1]);
        self.put_colors(col);
        self.put_base_terrain_height_0(u8p(0xca38_3cad, self.base_terrain_height_0()));
        self.put_base_terrain_height_1(u8p(0xca38_3cae, self.base_terrain_height_1()));
        st.base_terrain_type_height =
            [i32::from(self.base_terrain_height_0()), i32::from(self.base_terrain_height_1())];
        av_iface::ui_api::set_region_screen_statics(st);
        self.put_slide_max_speed(f32p(0xca38_3caf, self.slide_max_speed()));
        self.put_slide_speed_factor(f32p(0xca38_3cb0, self.slide_speed_factor()));
        if let Some(p) = h.get_property(0xca38_3cb1) {
            let v = p.get_property_value_mut();
            assert!(!v.ref_uint8().is_null(), "RefUint8 null (the original does not test)");
            assert!(v.get_count() >= 2, "0xca383cb1 with fewer than 2 bytes (the original reads past the end)");
            let bytes = v.uint8_values();
            let (lo, hi) = (bytes[0], bytes[1]);
            if let Some(c) = self.clouds.borrow().clone() {
                c.set_opacity_range(lo, hi);
            }
        }
        if let Some(v) = self.region_view.borrow().clone() {
            v.put_grid_color(col[0]);
            v.put_selection_color(col[1]);
        }
        0
    }
    /// Lets the user pick a height-field bitmap and builds each city's terrain from it. The height-field dialog opens modally, centred on the main window at the saved window position. If a file is chosen and exists, it is loaded as a bitmap buffer. The bitmap must be (max x + 1) * 64 + 1 pixels wide and (max y + 1) * 64 + 1 pixels high, measured over the region's cities. Otherwise a message box shows "Region bitmap size is incorrect..." or "Region generation error".
    /// With the right size, every city at its position in the region is erased first. Then, for each city, a buffer is created with n = 256 >> (2 - size) cells per side and filled from the bitmap block for that city's position. A failure to create or initialise the buffer skips that city, and a failed lock only skips the pixel copy. The city is then requested as a new city, saved at its own path and closed. Finally the view goes to the region view without the flag. Reference counts are handled by `Rc`, and the city lookup uses `self` as its context.
    pub fn make_whole_region(&self) {
        let app = ctx().sc4();
        let region = app.get_nation().expect("GetNation").get_region(self.region_index().cast_unsigned());
        let dlg = crate::win_load_height_field::WinLoadHeightField::new();
        let dw: WinRef = dlg.clone();
        dw.set_flag(0x1_0000, true);
        dw.set_flag(0x100, true);
        let wm = self.get_window_manager().expect("cGZWin +0x8 (WM) null");
        if let Some(main) = wm.get_main_window() {
            dw.win_move_to((main.get_w() - dw.get_w()) / 2, (main.get_h() - dw.get_h()) / 2);
        }
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(&dw), true);
        let mut path = EngineString::new();
        let chosen = if wm.do_modal_win(&dw) == 0 {
            false
        } else if let Some(sel) = dlg.get_selection() {
            path = EngineString::from_str(&sel.path);
            true
        } else {
            false
        };
        saver.save_window_location(Some(&dw));
        wm.destroy_window(&dw);
        if !chosen || !framework::file::DiskFile::exists(path.as_str()) {
            return;
        }
        let slb = ::av_lib::sl_buffer::SLBuffer::from_path(&path, 2, false);
        let Some(src) = slb.buffer.clone() else { return };
        let _gf = ctx().try_gf();
        let area = src.get_buffer_area();
        let cities = self.cities.borrow().clone();
        let (mut mx, mut my) = (0i32, 0i32);
        for c in &cities {
            mx = mx.max((c.f0.trunc::<u32>().cast_signed()).wrapping_add(1));
            my = my.max((((c.f0 >> 32) as u32).cast_signed()).wrapping_add(1));
        }
        let (want_w, want_h) = (mx << 6 | 1, my << 6 | 1);
        let (bw, bh) = (area.right - area.left, area.bottom - area.top);
        if bw != want_w || bh != want_h {
            let text = format!("Region bitmap size is incorrect -- {bw}x{bh}, should be {want_w}x{want_h}");
            wm.msg_box(&text, "Region generation error", 0);
            return;
        }
        let region = region.expect("GetRegion (the original does not test)");
        for c in &cities {
            let mut rc = region.get_city((c.f8.trunc::<u32>()).cast_signed(), ((c.f8 >> 32) as u32).cast_signed());
            if rc.is_some() {
                region.delete_city(&mut rc);
            }
        }
        let gs = ctx().gs();
        for c in &cities {
            let (ux, uy) = ((c.f8.trunc::<u32>()).cast_signed(), ((c.f8 >> 32) as u32).cast_signed());
            let (x0, y0) = (ux << 6, uy << 6);
            // The city's cells along x and y: the original's square, or a giant location's rectangle.
            let (wu, hu) = city_extent_at(&*region, ux, uy, i32::from(c.byte_18));
            let (nx, ny) = (wu << 6, hu << 6);
            let Some(dst) = gs.create_buffer() else { continue };
            if !dst.init(
                nx.cast_unsigned(),
                ny.cast_unsigned(),
                graphic::color_type::BufferColorType::from_packed(0x8_0000_0002),
            ) {
                continue;
            }
            if src.lock(0x800) {
                if dst.lock(0x8080) {
                    for i in 0..nx {
                        for j in 0..ny {
                            let v = src.get_pixel((x0 + i).cast_unsigned(), (y0 + j).cast_unsigned());
                            dst.set_pixel(i.cast_unsigned(), j.cast_unsigned(), v);
                        }
                    }
                    dst.unlock(0x8080);
                }
                src.unlock(0x800);
            }
            let spec = app.get_new_city_specification();
            *spec.terrain_buffer.borrow_mut() = Some(dst);
            let mut city = self.get_or_create_regional_city(
                (c.f8.trunc::<u32>()).cast_signed(),
                ((c.f8 >> 32) as u32).cast_signed(),
                i32::from(c.byte_18),
                true,
            );
            app.request_new_city(&mut city);
            spec.terrain_buffer.borrow_mut().take();
            let mut save = EngineString::new();
            app.get_city().expect("GetCity (the original does not test)").get_city_save_file_path(&mut save);
            app.save_city_with_name(&save, false);
            app.close_city();
        }
        app.request_go_to_region_view(false);
    }
    /// Walks the region's cities in order. Each city is found in region `region_index` through its nation and region. With a name, only founded cities whose name matches exactly, byte by byte, are considered. If launching that city succeeds, `out` receives the name and the function returns true. Without a name, only unfounded cities are considered. A city's size is its width times its height when there is a city and `empty` is false, or `1 << s << s` otherwise, where `s` is the city's size byte. A `size` of 0 to 2 requests one of the sizes in [`SIZES`], and any other value accepts any size. The chosen city is then obtained or created, launched, and its name written to `out`.
    pub fn launch_city(&self, name: &EngineString, size: u32, out: &mut EngineString, empty: bool) -> bool {
        const SIZES: [i32; 3] = [1, 4, 16]; // Sizes requested by index 0 to 2 in `launch_city`.
        let name_len = name.as_str().len();
        let want = if size <= 2 { SIZES[size as usize] } else { 0 };
        let app = ctx().sc4();
        let region =
            app.get_nation().expect("GetNation").get_region(self.region_index().cast_unsigned()).expect("GetRegion");
        let cities = self.cities.borrow().clone();
        for c in &cities {
            let (x, y) = ((c.f8.trunc::<u32>()).cast_signed(), ((c.f8 >> 32) as u32).cast_signed());
            let rc = region.get_city(x, y);
            let established = rc.as_ref().is_some_and(|r| r.get_established());
            if name_len != 0 || established {
                // With a name, only the founded city with that name matches. Without a name, founded cities are skipped.
                if !established || name_len == 0 {
                    continue;
                }
                let r = rc.clone().expect("fundada");
                let mut cn = EngineString::new();
                r.get_city_name(&mut cn);
                if cn.as_str().as_bytes() == name.as_str().as_bytes() {
                    let mut city = Some(r);
                    if self.launch_regional_city(&mut city) {
                        *out = cn;
                        return true;
                    }
                }
                continue;
            }
            let n = if let Some(r) = rc.as_ref().filter(|_| !empty) {
                let (mut w, mut h) = (0i32, 0i32);
                r.get_city_size(&mut w, &mut h);
                h.wrapping_mul(w)
            } else {
                let s = u32::from(c.byte_18 & 31);
                1i32.wrapping_shl(s).wrapping_shl(s)
            };
            if want != 0 && want != n {
                continue;
            }
            let mut city = self.get_or_create_regional_city(x, y, i32::from(c.byte_18), true);
            if self.launch_regional_city(&mut city) {
                city.expect("null city (the original does not test)").get_city_name(out);
                return true;
            }
        }
        false
    }
    /// Imports a city into the region. Sets the import-in-progress flag. If the selected city already exists, a confirmation dialog asks whether to replace it, with a caption that depends on the city size. Declining clears the flag and leaves. Otherwise the import dialog is shown for the chosen size.
    /// With no path, the city comes from another region of the nation. That region is fetched, and it is initialised if it is not the active one. The city at the chosen position is taken, and the active city moves to the chosen position. With a path, the city is read from it, its save path is set, the active city moves to the chosen position with no region, and the imported city is shut down.
    /// A successful move saves the current position to the user preferences and requests the region view. Finally the import-in-progress flag is cleared.
    pub fn import_city(&self) {
        /// Caption string IDs for the import confirmation, one per city size.
        const IMPORT_CITY_CAPTION_IDS: [u32; 3] = [0x6a7a_268a, 0xaa7a_26bf, 0xaa7a_26ce];
        MAC_IS_IN_IMPORT_PROCESS.with(|m| m.set(true));
        let city = self.view().get_selected_city().expect("GetSelectedCity (the original does not test)");
        let (cx, cy) = ((city.f8.trunc::<u32>()).cast_signed(), ((city.f8 >> 32) as u32).cast_signed());
        if self.get_or_create_regional_city(cx, cy, i32::from(city.byte_18), false).is_some() {
            let t = ::av_lib::sl_string::SLString::from_ids(
                0x6a23_1eaa,
                IMPORT_CITY_CAPTION_IDS[default_snapshot_size(city.byte_18)],
                true,
            );
            let x = ::av_lib::sl_string::SLString::from_ids(0x0a55_4ae8, 0x4aa5_9e23, true);
            let y = ::av_lib::sl_string::SLString::from_ids(0x6a23_1eaa, 0xea8d_fc1b, true);
            if !crate::region_dialogs::generic_confirmation_dialog(&t.string, &x.string, Some(&y.string), None) {
                MAC_IS_IN_IMPORT_PROCESS.with(|m| m.set(false));
                return;
            }
        }
        let app = ctx().sc4();
        let nation = app.get_nation().expect("GetNation");
        let active = nation.get_active_region().expect("GetActiveRegion (the original does not test)");
        let (w, h) = city_extent_at(&*active, cx, cy, i32::from(city.byte_18 & 31));
        let (mut group, mut ix, mut iy) = (0i32, 0i32, 0i32);
        let mut path = EngineString::new();
        let me = self.base.this();
        if display_import_city_dialog(me.as_ref(), w, h, &mut group, &mut ix, &mut iy, &mut path) {
            if path.as_str().is_empty() {
                let src = nation.get_region(group.cast_unsigned()).expect("GetRegion (the original does not test)");
                if !Rc::ptr_eq(&src, &active) {
                    src.init();
                }
                let rc = src.get_city(ix, iy);
                if active.move_city(Some(&src), rc.as_ref(), cx, cy) {
                    self.set_user_preferences_to_current_position();
                    app.request_go_to_region_view(false);
                }
            } else if let Some(r) = ::av_lib::load_save_help_extra::read_regional_city_path(&path) {
                r.set_city_save_file_path(&path);
                let ok = active.move_city(None, Some(&r), cx, cy);
                r.shutdown();
                if ok {
                    self.set_user_preferences_to_current_position();
                    app.request_go_to_region_view(false);
                }
            }
        }
        MAC_IS_IN_IMPORT_PROCESS.with(|m| m.set(false));
    }
    /// Finds the first region whose name matches exactly, byte by byte. If it is not the active region, it becomes active and a request to go to the region view is made, and that result is returned. If it is the active region, returns true. If no region matches, returns false.
    pub fn load_region(&self, name: &EngineString) -> bool {
        let app = ctx().sc4();
        let nation = app.get_nation().expect("GetNation");
        let n = nation.get_region_count().trunc::<u32>();
        for i in 0..n {
            let r = nation.get_region(i).expect("GetRegion (the original does not test)");
            if r.get_name().as_str().as_bytes() != name.as_str().as_bytes() {
                continue;
            }
            if i.cast_signed() != self.region_index() {
                nation.set_active_region(i);
                return app.request_go_to_region_view(false);
            }
            return true;
        }
        false
    }
}

/// Shuts the screen down when it is dropped. Fields are released in declaration order rather than reverse order. Releasing a reference has no other effect.
impl Drop for WinRegionScreen {
    fn drop(&mut self) {
        self.shutdown_impl();
    }
}

// Reference counting is forwarded to the window, and here the window reference's `Rc` handles it.

impl framework::message2::MessageTarget2Interface for WinRegionScreen {
    fn do_message(&self, m: &framework::message2::MessageRef) -> bool {
        self.do_message2(m)
    }
}

/// IID of [`WinRegionScreen`] that exists only in Avenue, not in the original binary.
/// Unlike the original game, the app's developer hooks reach the concrete screen through this
/// interface.
pub const IID_PORT_WIN_REGION_SCREEN: u32 = 0xffff_0d85;
impl framework::object::InterfaceId for WinRegionScreen {
    const IID: u32 = IID_PORT_WIN_REGION_SCREEN;
}
framework::role_slot!(WinRegionScreen);

impl WinInterface for WinRegionScreen {
    av_win::impl_win_plumbing!(base);

    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }

    /// Initialises the screen. The regional 3D services (camera, 3D renderer, renderer and effects manager with its subscriptions) are set up on every init.
    fn init(&self) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        self.post_raw_region_screen_message(0xabb5_bb44);
        av_win::win::base::init(self.as_win());
        self.set_id(REGION_SCREEN_ID);
        if let Some(res) = av_iface::sl::rm_get::<dyn av_win::key_accelerator::WinKeyAcceleratorResInterface>(
            &*ctx().rm(),
            &KEY_CONFIG,
        ) {
            self.key_accelerator.replace(None);
            let acc = match av_win::com::get_class_object(
                av_win::ids::CLSID_GZWIN_KEY_ACCELERATOR,
                av_win::ids::IID_IGZWINKEYACCELERATOR,
            ) {
                Some(av_win::com::WinObject::KeyAccelerator(a)) => {
                    Some(a as Rc<dyn av_win::key_accelerator::WinKeyAcceleratorInterface>)
                }
                _ => None,
            };
            if let Some(acc) = &acc {
                res.register_resources(&**acc);
            }
            self.key_accelerator.replace(acc);
        }
        let app = ctx().sc4();
        let nation = app.get_nation().expect("GetNation");
        nation.get_region_count();
        let mut pref_index = 0i32;
        let pref_matches = nation.get_index_of_current_region_setting_in_preferences(&mut pref_index);
        let region_index = nation.get_active_region_index();
        self.put_region_index(region_index);
        let is_current = region_index == pref_index;
        if let Some(ms2) = ctx().try_ms2() {
            ms2.post(&msg::RadioStation { on: 1 }, false);
        }
        let main = self.get_main_window().expect("GetMainWindow");
        let (mw, mh) = (main.get_w(), main.get_h());
        self.set_area(0, 0, mw, mh);
        self.gs.replace(ctx().try_gs());
        self.init_application_services();
        let (w, h) = (self.get_w(), self.get_h());
        let bg: WinRef = WinRegion3DView::new();
        self.background.replace(Some(bg.clone()));
        bg.set_area(0, 0, w, h);
        bg.set_flag(0x1_0000, false);
        self.child_add(&bg);
        bg.send_to_back();
        bg.set_flag(0x800, false);
        bg.set_flag(0x20_0000, true);
        bg.set_flag(1, false);
        let view = RegionView::new();
        self.region_view.replace(Some(view.clone()));
        let vref: WinRef = view.clone();
        self.child_add(&vref);
        vref.set_area(0, 0, w, h);
        vref.pull_to_front();
        vref.set_flag(0x800, false);
        vref.set_flag(0x8_0000, true);
        vref.set_flag(1, true);
        let cloud_on = pref_matches & is_current;
        view.put_region_index(self.region_index().cast_unsigned());
        view.put_grid_color(self.colors()[0]);
        for (i, (a, b)) in DEFAULT_SNAP_INSTANCES.into_iter().enumerate() {
            let img = crate::win_region_view::sl_buffer(0x856d_dbac, 0x6a1e_ed2c, a, 9);
            let mask = crate::win_region_view::sl_buffer(0x856d_dbac, 0x6a1e_ed2c, b, 9);
            if img.is_some() && mask.is_some() {
                self.default_snapshots.borrow_mut()[i] = [img, mask];
            } else {
                // Creates a graphic buffer, initializes it as 1 by 1 with color {9, 32}, locks it with
                // 0x8001, sets pixel (0, 0) to 0, and unlocks it.
                for k in 0..2 {
                    let nb = new_graphic_buffer().expect("CreateBuffer");
                    nb.init(1, 1, graphic::color_type::BufferColorType::new(9, 32));
                    if nb.lock(0x8001) {
                        nb.set_pixel(0, 0, 0);
                        nb.unlock(0x8001);
                    }
                    self.default_snapshots.borrow_mut()[i][k] = Some(nb);
                }
            }
        }
        let scroll = WinRegionScroll::new();
        self.scroll.replace(Some(scroll.clone()));
        let sref: WinRef = scroll.clone();
        sref.set_area(0, 0, w, h);
        sref.set_flag(0x1_0000, false);
        self.child_add(&sref);
        sref.pull_to_front();
        sref.set_flag(0x800, false);
        sref.set_flag(0x20_0000, true);
        let clouds = crate::win_region_clouds::WinRegionClouds::new();
        self.clouds.replace(Some(clouds.clone()));
        let cref: WinRef = clouds.clone();
        self.child_add(&cref);
        cref.pull_to_front();
        cref.set_flag(0x800, false);
        cref.set_flag(1, preferences_clouds_on(&*app.get_preferences()));
        clouds.set_drift_vector(90.51, 18.75);
        self.put_cities_in_view();
        self.read_tunable_values();
        let l = self.base_limits();
        self.put_view_pos([i32::midpoint(l[2], l[0]).to_f32_lossy(), i32::midpoint(l[3], l[1]).to_f32_lossy()]);
        if cloud_on {
            let prefs = ctx().preferences();
            let x = prefs.i32_at(0xefc);
            if x != i32::MIN {
                let y = prefs.i32_at(0xf00).to_f32_lossy();
                let px = self.get_w().to_f32_lossy() * -0.5 + x.to_f32_lossy() * 0.00390625;
                let py = y * 0.00390625 + self.get_h().to_f32_lossy() * -0.5;
                self.put_view_pos([px, py]);
            }
        }
        notification_add_all(self);
        if let Some(cs) = ctx().try_command_server() {
            for (id, name) in REGION_SCREEN_COMMAND_NAMES {
                cs.register_command(id, name, None);
            }
        }
        self.load_gui();
        self.put_paint_countdown(2);
        self.post_region_screen_message::<msg::RegionScreenInit>();
        true
    }

    /// Paint step: counts down a counter and, when it reaches zero, clears flag 0x200000.
    /// Advances the timer and the slide timer, and clamps the position to its bounds.
    /// Updates the renderer position: the camera target's screen position, rounded via 12582912.0f, minus half the window, becomes the scroll position of the view and the offset of the clouds.
    /// Finally ticks the owned component.
    fn on_paint(&self) -> bool {
        let c = self.paint_countdown();
        if c != 0 {
            self.put_paint_countdown(c - 1);
            if c - 1 == 0 {
                self.set_flag(0x20_0000, false);
            }
        }
        let running = self.timers[0].borrow().is_timer_running();
        if running {
            let elapsed = self.timers[0].borrow().get_elapsed_time().cast_signed();
            self.timers[0].borrow_mut().restart();
            if self.sliding() != 0 {
                let elapsed_clamped = if elapsed < 201 { elapsed } else { 200 };
                let t = self.slide_target_bits();
                let (tx, ty) = (f32::from_bits(t[0]), f32::from_bits(t[1]));
                let p = self.view_pos();
                let dy = ty - p[1];
                let dx = tx - p[0];
                let dist = (dx * dx + dy * dy).sqrt();
                let speed_raw = 5.0f32 * dist;
                let speed = if 1200.0f32 < speed_raw { 1200.0f32 } else { speed_raw };
                let step_frac = speed / dist * (elapsed_clamped.to_f32_lossy() / 1000.0f32);
                let new_x = step_frac * dx + p[0];
                let new_y = step_frac * dy + p[1];
                self.put_view_pos([new_x, new_y]);
                if (new_y - ty).abs() + (new_x - tx).abs() <= 2.0 {
                    self.put_sliding(0);
                }
            }
        } else {
            self.timers[0].borrow_mut().start();
        }
        self.clamp_view_pos();
        let current_sync = (self.view_pos(), self.get_w(), self.get_h());
        let deterministic = framework::clock::deterministic();
        if should_sync_live_region_renderer(deterministic, self.sliding(), self.last_live_synced(), current_sync) {
            self.update_renderer_position();
            let cc = self.camera_control.borrow().clone().expect("+0x268 null (the original does not test)");
            let (fa0, fa4) = camera_control_screen_target(&*cc);
            let bits_x = (fa0 + 12582912.0f32).to_bits().cast_signed();
            let bits_y = (12582912.0f32 - fa4).to_bits().cast_signed();
            let (sx, sy) = (bits_x - self.get_w() / 2 - 0x4b40_0000, bits_y - self.get_h() / 2 - 0x4b40_0000);
            if let Some(v) = self.region_view.borrow().clone() {
                v.set_scroll_pos(sx, sy);
            }
            if let Some(c) = self.clouds.borrow().clone() {
                c.set_offset(sx, sy);
            }
            if !deterministic {
                self.put_last_live_synced(Some(current_sync));
            }
        }
        if let Some(a) = self.animation_tick_manager.borrow().clone() {
            a.do_animation_tick();
        }
        self.tick_panel_extras();
        true
    }

    /// Plays the click sound by posting sound event `710685227` to the sound service.
    fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        let view = self.view();
        if self.signpost_active() {
            if let Some(hit) = view.get_city_at_point(x, y)
                && view.get_selected_city().is_some_and(|s| Rc::ptr_eq(&s, &hit))
            {
                let elapsed = self.timers[1].borrow().get_elapsed_time();
                let dbl = av_win::services::wcm().map_or(0, |w| w.get_double_click_time_milliseconds());
                if elapsed < dbl {
                    WinInterface::on_command(self, 678_582_774, 0x4a56_0000);
                    return true;
                }
            }
            view.select_city(x, y);
            if view.get_selected_city().is_none() {
                self.restore_signposts();
                return true;
            }
        }
        let Some(city) = view.get_selected_city() else { return true };
        if let Some(ss) = ctx().try_ss() {
            ss.post_event_data(1, 710_685_227, 0, 0, 0);
        }
        let app = ctx().sc4();
        let region = app.get_nation().expect("GetNation").get_active_region().expect("GetActiveRegion");
        self.show_panel(-1);
        view.enable_tutorial_arrow(true);
        view.set_signpost_mode(false, true);
        view.enable_labels(self.labels_mode() == 1, false);
        let est = region
            .get_city((city.f8.trunc::<u32>()).cast_signed(), ((city.f8 >> 32) as u32).cast_signed())
            .is_some_and(|c| c.get_established());
        view.set_signpost_type(if est { 0xca53_9340 } else { 177_000_836 }, 173_349_968);
        self.put_signpost_active(true);
        self.timers[1].borrow_mut().restart();
        let _ = view.get_region_playfield_rect(&city);
        true
    }

    /// Always returns true.
    fn on_command(&self, code: u32, command_param: u64) -> bool {
        let app = || ctx().sc4();
        let checked = |id: u32| -> Option<bool> {
            let b = self.get_child_as_recursive(id, av_win::ids::IID_IGZWINBTN)?;
            av_win::controls::btn::as_btn(&*b).map(av_win::controls::btn::WinBtnInterface::is_checked)
        };
        if code == 678_582_775 {
            if command_param == 3_931_805_414
                && let Some(on) = checked(0xea5a_96e6)
            {
                self.view().enable_grid(on);
                app().get_preferences().set_u8(0xf04, u8::from(on));
            }
            return true;
        }
        if code != 678_582_774 || self.region_command_waits(command_param) {
            return true;
        }
        let set_region = |idx: i32| {
            if idx < 0 {
                return;
            }
            app().get_nation().expect("GetNation").set_active_region(idx.cast_unsigned());
            self.set_user_preferences_to_current_region();
            app().request_go_to_region_view(false);
        };
        match command_param {
            166_458_045 => {
                self.show_panel(0);
            }
            166_458_056 => {
                self.show_panel(1);
            }
            166_458_051 => {
                self.show_panel(2);
            }
            650_185_278 => {
                self.set_user_preferences_to_current_region();
                self.set_user_preferences_to_current_position();
                app().request_quit_from_region(true);
                if let Some(b) = self.get_child_as_recursive(650_185_278, av_win::ids::IID_IGZWINBTN)
                    && let Some(b) = av_win::controls::btn::as_btn(&*b)
                {
                    av_win::controls::btn::WinBtnInterface::set_checked(b, false);
                }
            }
            710_606_848 => set_region(display_new_region_dialog(self.base.this().as_ref()).cast_signed()),
            710_606_849 => set_region(display_load_region_dialog(self.base.this().as_ref()).cast_signed()),
            710_606_850 => {
                if display_delete_region_dialog(self.base.this().as_ref()) {
                    app().get_nation().expect("GetNation").delete_region(self.region_index().cast_unsigned());
                    self.set_user_preferences_to_current_region();
                    app().request_go_to_region_view(false);
                }
            }
            0x4a56_0000 => {
                let city = self.view().get_selected_city().expect("selected city (the original does not test)");
                drop(app().get_nation().expect("GetNation").get_region(self.region_index().cast_unsigned()));
                let mut rc = self.get_or_create_regional_city(
                    (city.f8.trunc::<u32>()).cast_signed(),
                    ((city.f8 >> 32) as u32).cast_signed(),
                    i32::from(city.byte_18),
                    true,
                );
                if rc.is_some() && !self.launch_regional_city(&mut rc) {
                    self.restore_signposts();
                }
            }
            0x4a56_0001 => self.restore_signposts(),
            0x4a56_0003 => {
                if !display_delete_city_dialog(self.base.this().as_ref()) {
                    return true;
                }
                let city = self.view().get_selected_city().expect("cidade selecionada");
                let region = app().get_nation().expect("GetNation").get_active_region().expect("GetActiveRegion");
                let mut rc = self.get_or_create_regional_city(
                    (city.f8.trunc::<u32>()).cast_signed(),
                    ((city.f8 >> 32) as u32).cast_signed(),
                    i32::from(city.byte_18),
                    true,
                );
                region.remove_city(&mut rc);
                // SetCitySnapshotsToDefault + RecalculateImagesFromCitySnapshots on the
                // RegionViewCity: the port swaps the vector's and the view's Rc for a new one.
                let mut img = CitySnapshotImages { x: city.x, y: city.y, ..Default::default() };
                self.set_city_snapshots_to_default(&mut img, city.byte_18, region_view_city_extent(&city));
                recalculate_images_from_city_snapshots_with(&mut img, &new_graphic_buffer);
                let mut nc = new_region_view_city();
                nc.f0 = city.f0;
                nc.f8 = city.f8;
                nc.x = city.x;
                nc.y = city.y;
                nc.byte_18 = city.byte_18;
                Self::store_images(&mut nc, img);
                let nc = Rc::new(nc);
                for c in self.cities.borrow_mut().iter_mut() {
                    if Rc::ptr_eq(c, &city) {
                        *c = nc.clone();
                    }
                }
                let v = self.view();
                for c in v.cities.borrow_mut().iter_mut() {
                    if Rc::ptr_eq(c, &city) {
                        *c = nc.clone();
                    }
                }
                v.update_city(&nc);
                self.restore_signposts();
                self.update_population();
            }
            3_395_092_194 => {
                if let Some(on) = checked(0xca5c_fee2) {
                    self.put_labels_mode(i32::from(on));
                    self.restore_signposts();
                    app().get_preferences().set_u8(0xf05, self.labels_mode().trunc::<u8>());
                }
            }
            3_954_774_870 => {
                self.put_legend_hidden(true);
                av_win::controls::utils::set_window_visible(self.as_win(), 196_146_663, false, true);
                av_win::controls::utils::set_window_visible(self.as_win(), 1_807_297_482, self.legend_hidden(), true);
            }
            1_270_426_655 => {
                self.put_legend_hidden(false);
                av_win::controls::utils::set_window_visible(self.as_win(), 196_146_663, true, true);
                av_win::controls::utils::set_window_visible(self.as_win(), 1_807_297_482, self.legend_hidden(), true);
            }
            2_879_557_857 | 2_879_557_878 | 3_416_428_780 => {
                for (i, id) in REGION_SCREEN_MAP_MODE_BUTTON_IDS.into_iter().enumerate() {
                    if u64::from(id) == command_param {
                        self.view().set_map_mode(i.trunc::<i32>());
                        app().get_preferences().set_u8(0xf06, i.trunc::<u8>());
                    }
                    if let Some(b) = self.get_child_as_recursive(id, av_win::ids::IID_IGZWINBTN)
                        && let Some(b) = av_win::controls::btn::as_btn(&*b)
                    {
                        av_win::controls::btn::WinBtnInterface::set_checked(b, u64::from(id) == command_param);
                    }
                }
                let hide = self.legend_hidden();
                av_win::controls::utils::set_window_visible(
                    self.as_win(),
                    196_146_663,
                    !hide && command_param != 2_879_557_857,
                    true,
                );
                av_win::controls::utils::set_window_visible(
                    self.as_win(),
                    1_807_297_482,
                    command_param != 2_879_557_857 && hide,
                    true,
                );
            }
            // Creates a game preferences window proc (32 bytes), adds a reference, calls `ShowDialog(0)`, runs `DoModalWin`, then releases it.
            173_346_985 => {
                let w = crate::game_preferences::GamePreferencesWinProc::new();
                w.add_ref();
                w.show_dialog(0);
                w.do_modal_win();
                w.release();
            }
            // Creates a video preferences window proc, adds a reference, calls `ShowDialog(0)`, runs `DoModalWin`, then releases it.
            160_386_924 => {
                let w = crate::video_preferences::VideoPreferencesWinProc::new();
                w.add_ref();
                w.show_dialog(0);
                w.do_modal_win();
                w.release();
            }
            // Creates an audio preferences window proc (152 bytes), adds a reference, calls `ShowDialog()`, runs `DoModalWin`, then releases it.
            2_844_741_512 => {
                let w = ::av_audio::audio_preferences::AudioPreferencesWinProc::new();
                w.add_ref();
                w.show_dialog();
                w.do_modal_win();
                w.release();
            }
            // Shows the snapshot album for the parent window, goes to the album for the current
            // city (0), runs it as a modal window, and releases it.
            // The original calls both even with a null album; here only with one.
            3_390_940_784 => {
                let parent = self.base.parent();
                if let Some(album) =
                    crate::win_snapshot::WinSnapshotTaker::show_snapshot_album(true, true, parent.as_ref(), None)
                {
                    album.go_to_album_for_current_city(false);
                    album.do_modal_win();
                    album.release();
                }
            }
            // Gets the main window from the window manager and discards the result, then creates a
            // snapshot taker for the parent window.
            2_317_198_933 => {
                drop(av_win::services::wm().and_then(|m| m.get_main_window()));
                if let Some(p) = self.base.parent() {
                    crate::win_snapshot::WinSnapshotTaker::create_win_snapshot_taker(&p, 1);
                }
            }
            0x4a56_0002 => self.import_city(),
            // Builds a string from 0x6a231eaa and 0x4a779d9d or 0x4a77a0b1, then shows it in the external
            // web browser, passing true.
            // If it opened: position and region go into the preferences, and a quit is requested with false,
            // false.
            1_249_352_218 | 1_249_352_201 => {
                let inst = if command_param == 1_249_352_218 { 0x4a77_9d9d } else { 0x4a77_a0b1 };
                let mut url = EngineString::new();
                ::av_lib::sl_string::load_string(&mut url, 0x6a23_1eaa, inst, None);
                if ::av_lib::utility::view_external_web_browser(&url, true) {
                    self.set_user_preferences_to_current_region();
                    self.set_user_preferences_to_current_position();
                    app().request_quit(false, false);
                }
            }
            // This exists only in Avenue: the buttons the app added to the region panel.
            other => {
                self.press_panel_extra(other);
            }
        }
        true
    }

    /// Answers `WinInterface` (IID 0x22ba0121) and IID 1 with the object itself, and `WinMessageFilter` (IID 0xc6ae7085) with the subobject at offset 0x150. All other IIDs are delegated to the base window's query.
    fn query_interface(&self, iid: u32) -> bool {
        iid == 0x22ba_0121 || iid == 1 || iid == IID_IGZWIN_MESSAGE_FILTER || av_win::win::base::query_interface(iid)
    }

    fn do_message(&self, m: &mut av_win::message::Message) -> bool {
        match m.msg_type {
            MSG_REGION_VIEW_DRAG_END => {
                region_view_set_dragging(&self.view(), false);
                true
            }
            av_win::message::msg::KEY_FILTER_POST if m.p2.wrapping_sub(5).trunc::<u32>() <= 1 => {
                let is_down = m.p2.trunc::<u32>() == 5;
                let inner = m.envelope_inner().expect("envelope 27 without the message");
                let (k, f) = {
                    let i = inner.borrow();
                    (i.p1.trunc::<u32>(), i.p2.trunc::<u32>())
                };
                // Without an accelerator (resource 0x6a9362f0 absent), the key is not handled.
                let Some(acc) = self.key_accelerator.borrow().clone() else { return false };
                let Some(cmd) = acc.test_for_accelerator_key_cmd(k, f, is_down) else { return false };
                let cs = ctx().command_server();
                cs.execute_command_id(cmd);
                true
            }
            MSG_REGION_VIEW_DRAG => {
                let v = self.view();
                region_view_set_dragging(&v, true);
                region_view_do_message(&v, m);
                true
            }
            MSG_REGION_SCROLL_DELTA => {
                self.put_view_pos(scroll_delta(self.view_pos(), m.p1, m.p2));
                true
            }
            _ => av_win::win::base::do_message(self.as_win(), m),
        }
    }

    /// Key-down is not handled; returns false.
    fn on_key_down(&self, _key: u32, _flags: u32) -> bool {
        false
    }
    /// Key-up is not handled; returns false.
    fn on_key_up(&self, _key: u32, _flags: u32) -> bool {
        false
    }

    /// Forwards right mouse down to the scroll child's `OnMouseDownR` handler and returns true.
    fn on_mouse_down_r(&self, x: i32, y: i32, flags: u32) -> bool {
        let s = self.scroll.borrow().clone().expect("+0x288 null (the original does not test)");
        s.on_mouse_down_r(x, y, flags);
        true
    }

    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        if !self.signpost_active() {
            region_view_select_city(&self.view(), x, y);
        }
        true
    }

    /// Converts the cursor position to this window's coordinates, then calls `OnMouseMove(x, y, 0)` via virtual dispatch.
    fn on_mouse_enter(&self, _previous: Option<&WinRef>) -> bool {
        let wm = self.get_window_manager().expect("WM null (the original does not test)");
        let me = self.base.this().expect("this");
        let (x, y) = wm.get_cursor_relative_position(&me);
        me.on_mouse_move(x, y, 0);
        true
    }

    fn on_mouse_exit(&self, _next: Option<&WinRef>) -> bool {
        if !self.signpost_active() {
            region_view_clear_selection(&self.view());
        }
        true
    }
}

fn _region_screen_uses(p: &Preferences) -> bool {
    preferences_clouds_on(p)
}

// Each dialog wrapper below creates the dialog (reference-counted), adds a reference, calls `Display` with the parent window, then releases it.

/// Builds the dialog's base like the `new`s of the `Display`*Dialog: the 64-bit value is the instance
/// | id << 32, followed by the focus value.
fn init_dialog_base(b: &crate::region_dialogs::DialogWinProcBase, f20: u64, focus: u32) {
    b.window.replace(None);
    b.script_instance.set(f20.trunc::<u32>());
    b.create_flags.set((f20 >> 32) as u32);
    b.focus_id.set(focus);
}

/// Shows the new-region dialog modally under the parent window and returns the modal result code.
pub fn display_new_region_dialog(parent: Option<&WinRef>) -> u32 {
    let d = Rc::new(crate::region_dialogs::NewRegionDialog::default());
    init_dialog_base(&d.base, 0xea5b_a0d1_8a5a_b1cb, 0x2000);
    d.base.add_ref();
    let r = crate::region_dialogs::display(&d, parent);
    d.base.release();
    r
}

/// Shows the load-region dialog modally under the parent window and returns the modal result code.
pub fn display_load_region_dialog(parent: Option<&WinRef>) -> u32 {
    let d = Rc::new(crate::region_dialogs::LoadRegionDialog::default());
    init_dialog_base(&d.base, 0x4a5b_a0e7_8a5a_b1cc, 0x1000);
    d.base.add_ref();
    let r = crate::region_dialogs::display(&d, parent);
    d.base.release();
    r
}

/// This exists only in Avenue: shows a region's backups (`lines`, newest first) in the Load Region dialog's window,
/// headed `title`, its OK button reading `accept`. The index of the line picked, or `None` when cancelled.
pub fn display_restore_backup_dialog(
    parent: Option<&WinRef>,
    lines: &[String],
    title: &str,
    accept: &str,
) -> Option<usize> {
    let d = Rc::new(crate::region_dialogs::RestoreBackupDialog {
        lines: lines.to_vec(),
        title: title.to_owned(),
        accept: accept.to_owned(),
        ..Default::default()
    });
    init_dialog_base(&d.base, 0x4a5b_a0e7_8a5a_b1cc, 0x1000);
    d.base.add_ref();
    let r = crate::region_dialogs::display(&d, parent);
    d.base.release();
    usize::try_from(r).ok().filter(|i| *i < lines.len())
}

/// Shows the delete-region dialog modally under the parent window and returns true when the modal result is nonzero.
pub fn display_delete_region_dialog(parent: Option<&WinRef>) -> bool {
    let d = Rc::new(crate::region_dialogs::DeleteRegionDialog::default());
    init_dialog_base(&d.base, 0x6a5b_a20c_8a5a_b1ce, 0);
    d.base.add_ref();
    let r = crate::region_dialogs::display(&d, parent);
    d.base.release();
    r != 0
}

/// Writes the accepted size to the output sizes and sets the icon slots to -1.
/// If the modal result is nonzero, also returns the chosen entry and the path.
pub fn display_import_city_dialog(
    parent: Option<&WinRef>,
    size_x: i32,
    size_z: i32,
    group: &mut i32,
    x: &mut i32,
    y: &mut i32,
    path: &mut EngineString,
) -> bool {
    let d = Rc::new(crate::region_dialogs::ImportCityDialog::default());
    init_dialog_base(&d.base, 0x0a5b_a192_8a5a_b1cd, 0x1000);
    d.city_size.set((size_x, size_z));
    d.chosen.set((0, 0, 0));
    for i in &d.icons {
        i.set(-1);
    }
    d.base.add_ref();
    let r = crate::region_dialogs::display(&d, parent);
    let ok = r != 0;
    if ok {
        let (g, cx, cy) = d.chosen.get();
        *group = g;
        *x = cx;
        *y = cy;
        *path = EngineString::from_str(d.chosen_path.borrow().as_str());
    }
    d.base.release();
    ok
}

/// Shows the delete-city dialog modally under the parent window and returns true when the modal result is nonzero.
pub fn display_delete_city_dialog(parent: Option<&WinRef>) -> bool {
    let d = Rc::new(crate::region_dialogs::DeleteCityDialog::default());
    init_dialog_base(&d.base, 0x8a5a_b1d0_8a5a_b1d0, 0);
    d.base.add_ref();
    let r = crate::region_dialogs::display(&d, parent);
    d.base.release();
    r != 0
}

mod panel_extras;
pub use panel_extras::{
    REGION_PANEL_ID, RegionPanelButton, RegionPanelExtras, region_panel_button_areas, region_panel_extras,
    set_region_panel_extras, sync_region_panel_buttons,
};

#[cfg(test)]
mod tests_giant_size;

#[cfg(test)]
mod tests_panel_extras;

#[cfg(test)]
mod tests_terrain_view_object;

#[cfg(test)]
mod tests_preferences_commands;

#[cfg(test)]
mod tests_region_scroll;

/// Returns true when `WinRegionScreen::on_paint` should resync the 3D camera and region scroll view.
/// Always true in deterministic replay mode, while a slide animation is active, on the first live paint,
/// or whenever `(view_pos, width, height)` changed; false on idle live repaints to avoid 1-ULP ±1 px flicker.
pub(crate) fn should_sync_live_region_renderer(
    deterministic: bool,
    sliding: u8,
    last: Option<([f32; 2], i32, i32)>,
    current: ([f32; 2], i32, i32),
) -> bool {
    deterministic || sliding != 0 || last != Some(current)
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_structs_are_send_and_sync() {
        fn assert_plain<T: Send + Sync>() {}
        assert_plain::<RegionalTerrainMapState>();
        assert_plain::<RegionScrollState>();
        assert_plain::<RegionScreenState>();
    }

    #[test]
    fn live_region_renderer_sync_skips_idle_repaints_only() {
        let state = ([-447.0f32, -195.0f32], 1280, 720);
        assert!(should_sync_live_region_renderer(false, 0, None, state));
        assert!(!should_sync_live_region_renderer(false, 0, Some(state), state));
        assert!(should_sync_live_region_renderer(true, 0, Some(state), state));
        assert!(should_sync_live_region_renderer(false, 1, Some(state), state));
        assert!(should_sync_live_region_renderer(false, 0, Some(state), ([-446.0, -195.0], 1280, 720)));
        assert!(should_sync_live_region_renderer(false, 0, Some(state), ([-447.0, -194.0], 1280, 720)));
        assert!(should_sync_live_region_renderer(false, 0, Some(state), ([-447.0, -195.0], 1920, 720)));
        assert!(should_sync_live_region_renderer(false, 0, Some(state), ([-447.0, -195.0], 1280, 1080)));
    }
}
