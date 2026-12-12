//! Statics built by the module initializer, and the vertex vectors read by the selected-terrain-area code. Color constants copied per translation unit are plain Rust constants. The per-row texture span table is not part of this module.

use av_api::msg::MessageId;
use std::sync::Mutex;

use framework::class_registry::LocalTime;
use framework::random::Random;

/// Salt `XORed` into the random generator's seed; it is applied alone when the Julian day is 0.
pub const RAND_GEN_SEED_XOR: u32 = 0xac09_c558;

/// A vertex record of 32 bytes: position at offset 0, RGBA color at offset 0xc (the terrain initializer writes only the alpha byte at 0xf, the water initializer writes the u32 0x00ff0000), and texture coordinates at offsets 0x10, 0x14 and 0x18 (zeroed by the surface-item initializers).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct ViewPoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: [u8; 4],
    pub u: f32,
    pub v: f32,
    pub scale_x: u32,
    pub scale_y: u32,
}

/// One of the vectors of the installed terrain geometry. Like the rest of that geometry ([`with_view_statics`]) it is
/// kept per thread: the geometry's sizes say how long the vectors are, so a vector shared by every thread could be
/// resized by one thread's terrain while another indexed it with the sizes of its own. The game builds and draws its
/// terrain on one thread, where this changes nothing; tests run many terrains at once on their own threads.
///
/// [`ViewVec::lock`] hands out a guard that outlives any borrow (the draw code keeps it across calls), so each
/// thread's vector sits behind a small lock leaked on first use; its contents are freed when the thread ends.
pub struct ViewVec<T: 'static> {
    local: &'static std::thread::LocalKey<ThreadVec<T>>,
}

/// One thread's vector of a [`ViewVec`].
pub struct ThreadVec<T: 'static>(&'static Mutex<Vec<T>>);

impl<T> ThreadVec<T> {
    fn new() -> ThreadVec<T> {
        ThreadVec(Box::leak(Box::new(Mutex::new(Vec::new()))))
    }
}

impl<T> Drop for ThreadVec<T> {
    fn drop(&mut self) {
        drop(std::mem::take(&mut *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)));
    }
}

impl<T> ViewVec<T> {
    fn mutex(&self) -> &'static Mutex<Vec<T>> {
        self.local.with(|v| v.0)
    }

    /// Locks this thread's vector.
    ///
    /// # Errors
    /// When a panic poisoned the lock, as [`Mutex::lock`].
    pub fn lock(&self) -> std::sync::LockResult<std::sync::MutexGuard<'static, Vec<T>>> {
        self.mutex().lock()
    }

    /// Locks this thread's vector if nobody holds it.
    ///
    /// # Errors
    /// When the lock is held or poisoned, as [`Mutex::try_lock`].
    pub fn try_lock(&self) -> std::sync::TryLockResult<std::sync::MutexGuard<'static, Vec<T>>> {
        self.mutex().try_lock()
    }
}

thread_local! {
    static THREAD_POINTS: ThreadVec<ViewPoint> = ThreadVec::new();
    static THREAD_WATER_POINTS: ThreadVec<ViewPoint> = ThreadVec::new();
    static THREAD_TEX_SPAN_INFO_DIRTY: ThreadVec<bool> = ThreadVec::new();
    static THREAD_K_MEAN_CITY_EDGE_LAYER_HEIGHTS: ThreadVec<f32> = ThreadVec::new();
}

/// The terrain vertices.
pub static POINTS: ViewVec<ViewPoint> = ViewVec { local: &THREAD_POINTS };
/// The water vertices.
pub static WATER_POINTS: ViewVec<ViewPoint> = ViewVec { local: &THREAD_WATER_POINTS };
/// The random number generator (`Random`).
pub static RAND_GEN: Mutex<Option<Random>> = Mutex::new(None);
/// Dirty flags for the texture span info, one per entry.
pub static TEX_SPAN_INFO_DIRTY: ViewVec<bool> = ViewVec { local: &THREAD_TEX_SPAN_INFO_DIRTY };
/// Packed render state, 8 bytes, zeroed.
pub static PACKED_RENDER_STATE: Mutex<[u32; 2]> = Mutex::new([0; 2]);
/// Mean heights of the city-edge layers.
pub static K_MEAN_CITY_EDGE_LAYER_HEIGHTS: ViewVec<f32> = ViewVec { local: &THREAD_K_MEAN_CITY_EDGE_LAYER_HEIGHTS };

/// Access to sRandGen, in the order of the original's calls (sequential). Unlike the original game,
/// if nobody ran the initializer, the first use seeds with the clock.
pub fn with_s_rand_gen<R>(f: impl FnOnce(&mut Random) -> R) -> R {
    let mut g = RAND_GEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f(g.get_or_insert_with(|| {
        Random::new(::av_lib::lot_base_texture_occupant::static_random_seed(
            ::av_lib::lot_base_texture_occupant::local_now(),
            RAND_GEN_SEED_XOR,
        ))
    }))
}

/// Module initializer, run with the current local time.
pub fn global_init() {
    global_init_at(::av_lib::lot_base_texture_occupant::local_now());
}

/// Seeds the random generator with (Julian day * 86400 + hours * 3600 + minutes * 60 + seconds) XOR the salt, for the time `now` (the salt applied only when the day is 0). Also clears the empty vectors and zeroes the packed render state.
pub fn global_init_at(now: LocalTime) {
    let seed = ::av_lib::lot_base_texture_occupant::static_random_seed(now, RAND_GEN_SEED_XOR);
    *RAND_GEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Random::new(seed));
    TEX_SPAN_INFO_DIRTY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    *PACKED_RENDER_STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = [0; 2];
    K_MEAN_CITY_EDGE_LAYER_HEIGHTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
}

// ---------------------------------------------------------------------------------------------
// TerrainView3D (sheet R-O0-20a): estáticos da classe, a struct e os métodos de spans,
// coordenadas de textura, frustums e as estruturas que dependem do tamanho do terreno.
// ---------------------------------------------------------------------------------------------

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;

use ::av_lib::geometry_utilities::GeometryUtilities;
use av_iface::*;

use crate::terrain_selection_view::SelectedTerrainArea;

mod bulk_fill;
mod render_only_view;
mod terrain_geometry;
#[cfg(test)]
mod tests_bulk_fill;
#[cfg(test)]
mod tests_horizon_geometry;
use av_api::msg;
use av_api::services::ctx;
pub use bulk_fill::{
    PARALLEL_FILL_MIN_POINTS, PointRect, VertexColours, fill_texture_alpha_per_vertex, fill_threads,
    fill_vertex_colours_per_vertex,
};
use framework::message2::Subscriptions;
use framework::{match_msg, subscriptions};
pub use render_only_view::RenderOnlyTerrainView;
pub use terrain_geometry::{
    EdgeWallMask, TerrainGeometry, TerrainGeometryScope, TerrainIndexLists, TerrainSize, cell_bit,
};

/// Texture scale per zoom level, indexed by the current zoom.
pub const K_TEXTURE_SCALE: [f32; 8] = [1.0, 2.0, 4.0, 8.0, 16.0, 0.0, 0.0, 0.0];
/// Starting corner of each edge on X and Z, as a fraction of the city's size.
pub const K_X_START: [f32; 4] = [0.0, 1.0, 1.0, 0.0];
pub const K_Z_START: [f32; 4] = [1.0, 1.0, 0.0, 0.0];
/// X and Z increments per edge.
pub const K_X_INCREMENT: [f32; 4] = [16.0, 0.0, -16.0, 0.0];
pub const K_Z_INCREMENT: [f32; 4] = [0.0, -16.0, 0.0, 16.0];
/// Resource key of the terrain textures: type 0x7ab50e44, group 0x891b0e1a. Also used by the buffer lookup.
pub const TERRAIN_TEXTURE_TYPE: u32 = 0x7ab5_0e44;
pub const TERRAIN_TEXTURE_GROUP: u32 = 0x891b_0e1a;
/// Instance ID of the water glare mask buffer.
pub const WATER_GLARE_MASK_INSTANCE: u32 = 0x69ef_b7da;
/// Weights converting RGB to luminance (0.299, 0.587, 0.114).
const K_COLOR_TO_LUMINANCE: [f32; 3] =
    [f32::from_bits(0x3e99_1687), f32::from_bits(0x3f16_45a2), f32::from_bits(0x3de9_78d5)];
/// Normal vector of each border side.
const SIDE_NORMAL: [[f32; 3]; 4] = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [-1.0, 0.0, 0.0]];

/// Column range [start, end], inclusive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TSpan {
    pub start: i32,
    pub end: i32,
}

/// A texture and its column spans. The spans are kept in a Vec, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TTextureSpanInfo {
    pub texture: u32,
    pub spans: Vec<TSpan>,
}

/// Render texture info (32-byte layout): a row index, then the list of column spans.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TRenderTexInfo {
    pub row: i32,
    pub spans: Vec<TSpan>,
}

/// A point of the border point list (position, RGBA color, u and v texture coordinates).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct BorderPoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: [u8; 4],
    pub u: f32,
    pub v: f32,
}

/// A point of the water box point list (position and RGBA color).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct WaterBoxPoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: [u8; 4],
}

/// Visible columns per vertex row for a frustum: start and end columns and the terrain/water-in-frustum flags, or the view equivalents. Arrays are sized by the vertex count in Z.
#[derive(Clone, Debug, Default)]
pub struct FrustumCols {
    pub col_start: Vec<i32>,
    pub col_end: Vec<i32>,
    pub draw_terrain: Vec<bool>,
    pub draw_water: Vec<bool>,
}

/// The 11 integers of the drawing frustum or the view frustum.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrustumRows {
    /// The first row, the end (exclusive), and the last row.
    pub row_start: i32,
    pub row_end: i32,
    pub row_last: i32,
    /// The same three values for the rows with terrain.
    pub terrain_start: i32,
    pub terrain_end: i32,
    pub terrain_last: i32,
    /// The same three values for the rows with water.
    pub water_start: i32,
    pub water_end: i32,
    pub water_last: i32,
    /// Smallest starting column, largest final column.
    pub col_min: i32,
    pub col_max: i32,
}

/// What the terrain here reads from the view utilities for a frustum.
/// Drawing: the minimum and maximum z of the box, the 2D edges, and the plane.
/// View: several values from the view frustum, and the plane.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TerrainFrustum {
    pub min_z: f32,
    pub max_z: f32,
    pub edge1_origin: [f32; 2],
    pub edge1_dir: [f32; 2],
    pub edge2_origin: [f32; 2],
    pub edge2_dir: [f32; 2],
    /// (a, b, c, d).
    pub plane: [f32; 4],
}

impl TerrainFrustum {
    /// The z range of the frustum's clipped box, its 2D edges and its plane.
    fn of(min_z: f32, max_z: f32, e: av_iface::FrustumEdges2D) -> Self {
        Self {
            min_z,
            max_z,
            edge1_origin: e.edge1_origin,
            edge1_dir: e.edge1_dir,
            edge2_origin: e.edge2_origin,
            edge2_dir: e.edge2_dir,
            plane: e.plane,
        }
    }
}

/// `DrawContext` as TerrainView3D uses it (the `DrawContext` has no port yet).
pub trait TerrainDrawContext {
    /// Zoom.
    fn zoom(&self) -> i32;
    /// Rotation.
    fn rotation(&self) -> i32;
    /// The drawing frustum of the view utilities.
    fn draw_frustum(&self) -> TerrainFrustum;
    /// The view frustum of the view utilities.
    fn view_frustum(&self) -> TerrainFrustum;
    /// Returns the two visible edges through out-parameters.
    fn visible_edges(&self, edge1: &mut i32, edge2: &mut i32);
    /// Sets a terrain texture frame on the given stage, taken from the binding as `(*binding)[frame]`. The s3d library is not a dependency of avenue: whoever implements the draw context resolves the binding.
    fn set_terrain_texture(&self, binding: Option<&Rc<TextureBindingRef>>, frame: u32, stage: i32);
}

/// The terrain, as this view reads it.
pub trait TerrainViewTerrain {
    /// Per-vertex data; each layer's texture is a u16 stored in the vertex record.
    fn vertex_texture(&self, vertex: i64, layer: usize) -> u16;
    /// Lights the terrain within the given rectangle.
    fn do_lighting(&self, rect: &GridRect<i32>);
    /// The sea level (a float).
    fn sea_level(&self) -> f32;
    /// The altitude of the vertex.
    fn vertex_altitude(&self, vertex: i64) -> f32;
    /// The u16 flags of the vertex (bits of the first byte: 0x20/0x40 leveled triangles; of the
    /// second byte:
    /// 0x02 inverted diagonal, 0x30 alternative triangulation).
    fn vertex_flags(&self, vertex: i64) -> u16;
    /// The alpha of the layer's texture.
    fn vertex_texture_alpha(&self, vertex: i64, layer: usize) -> u8;
    /// Writes the vertex's u16 flags (`LevelCell` `|= 0x60`, `RemoveCellLevelling` `&= 0xff9f`).
    fn set_vertex_flags(&self, vertex: i64, flags: u16);
    /// Redisplays the terrain within the rectangle, with two boolean options and a u32 flag set.
    fn redisplay_terrain(&self, a: bool, b: bool, rect: &GridRect<i32>, flags: u32);
    /// This exists only in Avenue: lights the terrain within the rectangle, given the lighting manager the view draws
    /// with. The open city's terrain ignores it and lights as [`Self::do_lighting`] does; a render-only terrain (a
    /// neighbouring city of the region) uses it, as it reads no game service.
    fn do_lighting_using(&self, lighting: &dyn LightingManagerInterface, rect: &GridRect<i32>) {
        let _ = lighting;
        self.do_lighting(rect);
    }
    /// This exists only in Avenue: lights the terrain's seamless edge colours (its edges lit with the neighbouring
    /// cities' faces) when they are wanted for this draw and not lit yet. Its stored colours are left as they are.
    /// Nothing for a terrain without a seam apron.
    fn light_seam_if_due(&self) {}
    /// This exists only in Avenue: writes the alpha of `texture` at each vertex of the run from `first` (one per point
    /// of `out`) into the alpha byte of its point, as [`texture_alpha_at`] reads it. A terrain that can read its
    /// vertices in bulk overrides this; the result must be byte for byte the vertex-by-vertex one.
    fn fill_texture_alpha(&self, texture: u32, first: usize, out: &mut [ViewPoint]) {
        fill_texture_alpha_per_vertex(self, texture, first, out);
    }
}

/// The surface water, as this view reads it.
pub trait TerrainViewWater {
    /// The water depth at the vertex (a float).
    fn water_depth(&self, vertex: i64) -> f32;
}

/// The module statics. Only the game/render thread uses them, so they are thread-local, kept in declaration order.
/// What one terrain's mesh is made of lives in [`ViewStatics::geom`]; everything else here is shared by every
/// terrain the view draws (texture bindings, water textures, gradients, the driver and the factories).
pub struct ViewStatics {
    /// The installed terrain geometry: the active city's, or a render-only terrain's while a
    /// [`TerrainGeometryScope`] is open.
    pub geom: TerrainGeometry,
    /// Current terrain type (initially 1) and terrain texture tiling factor (0.00175781245).
    pub cur_terrain_type: i32,
    pub terrain_tex_tiling_factor: f32,
    /// Brightness correction factor for city edges (0.7).
    pub city_edge_brightness_kludge_factor: f32,
    /// Texture tiling factors for city edges (three values).
    pub city_edge_tex_tiling_factors: [f32; 3],
    /// Factory that creates texture bindings, if set.
    pub texture_binding_factory: Option<Rc<dyn TextureBindingFactoryInterface>>,
    /// Factory for av_image resources, if set.
    pub gimex_factory: Option<Rc<dyn GimexFactoryInterface>>,
    /// Raw pointer to the buffer returned when the water glare mask is created from its resource.
    pub water_glare_mask_buf: *mut c_void,
    /// The water glare mask as a buffer exposing width, height and pixel reads, which the water-surface color code reads. Whoever resolves the buffer via `GetBuffer` sets both this and the raw pointer above; the raw pointer is only the output of resource creation.
    pub water_glare_mask: Option<Rc<dyn graphic::buffer::BufferInterface>>,
    /// Gradient buffer used for the water box.
    pub water_box_gradient: Option<Rc<dyn graphic::buffer::BufferInterface>>,
    /// Texture bindings per zoom level, indexed by texture.
    pub terrain_texture_binding: [Vec<Option<Rc<TextureBindingRef>>>; 5],
    pub terrain_textures_loaded: [bool; 5],
    /// Vertex indices for a quad split into two triangles, in normal and flipped orientations.
    pub tri_quad_indices: [u16; 6],
    pub flipped_tri_quad_indices: [u16; 6],
    pub water_color_depth_gradient: Option<Rc<dyn graphic::buffer::BufferInterface>>,
    /// Water depth at which alpha reaches its maximum (10.0). Minimum water alpha is 32, the depth-to-colour gradient factor is 0.72, and the water and terrain surface display flags are both on.
    pub water_depth_for_max_alpha: f32,
    pub water_min_alpha: u8,
    pub water_depth_to_color_gradient_factor: f32,
    pub display_water_surface: bool,
    pub display_terrain_surface: bool,
    /// Night-time colour adjustment for water, as three floats.
    pub water_night_color_adjustment: [f32; 3],
    /// Whether the view has been initialised.
    pub inited: bool,
    pub display_grid: bool,
    /// Graphics driver used for drawing.
    pub driver: Option<Rc<dyn GDriverInterface>>,
    /// Water surface textures, five each for normal and polluted water.
    pub water_surface_texture: [Option<Rc<TextureBindingRef>>; 5],
    pub polluted_water_surface_texture: [Option<Rc<TextureBindingRef>>; 5],
    /// Texture binding for lots, and up to 16 zone texture bindings, plus whether the zone textures have been loaded.
    pub lot_texture_binding: Option<Rc<TextureBindingRef>>,
    pub zone_texture_binding: [Option<Rc<TextureBindingRef>>; 16],
    pub zone_textures_loaded: bool,
}

impl ViewStatics {
    /// The whole-city triangle index list as one shared immutable slice. It is copied once and reused by every draw until a cell's indices change or the terrain is resized.
    pub fn shared_all_triangle_indices(&mut self) -> Rc<[u16]> {
        self.geom.indices.shared_all_triangle_indices()
    }

    fn new() -> Self {
        Self {
            geom: TerrainGeometry::new(),
            cur_terrain_type: 1,
            terrain_tex_tiling_factor: 0.001_757_812_5,
            city_edge_brightness_kludge_factor: 0.7,
            city_edge_tex_tiling_factors: [0.0; 3],
            texture_binding_factory: None,
            gimex_factory: None,
            water_glare_mask_buf: std::ptr::null_mut(),
            water_glare_mask: None,
            water_box_gradient: None,
            terrain_texture_binding: Default::default(),
            terrain_textures_loaded: [false; 5],
            tri_quad_indices: [0; 6],
            flipped_tri_quad_indices: [0; 6],
            water_color_depth_gradient: None,
            water_depth_for_max_alpha: 10.0,
            water_min_alpha: 32,
            water_depth_to_color_gradient_factor: f32::from_bits(0x3f38_51ec),
            display_water_surface: true,
            display_terrain_surface: true,
            water_night_color_adjustment: [0.0; 3],
            inited: false,
            display_grid: false,
            driver: None,
            water_surface_texture: Default::default(),
            polluted_water_surface_texture: Default::default(),
            lot_texture_binding: None,
            zone_texture_binding: Default::default(),
            zone_textures_loaded: false,
        }
    }
}

thread_local! {
    static VIEW_STATICS: RefCell<ViewStatics> = RefCell::new(ViewStatics::new());
}

/// Acesso aos estáticos de TerrainView3D.
pub fn with_view_statics<R>(f: impl FnOnce(&mut ViewStatics) -> R) -> R {
    VIEW_STATICS.with(|s| f(&mut s.borrow_mut()))
}

/// The visible columns `(start, end)` of vertex row `r` in the draw frustum (the view frustum when `view`), when that
/// row or the next one has terrain in it. The subset draws read their rows one at a time here instead of copying the
/// frustum's whole column arrays on every call: the draw calls between two rows never change those arrays.
fn terrain_row_columns(view: bool, r: usize) -> Option<(i32, i32)> {
    with_view_statics(|s| {
        let c = if view { &s.geom.view } else { &s.geom.draw };
        if c.draw_terrain[r] || c.draw_terrain[r + 1] { Some((c.col_start[r], c.col_end[r])) } else { None }
    })
}

/// [`terrain_row_columns`] for the water: the visible columns of row `r` when it or the next row has water in the
/// frustum.
fn water_row_columns(view: bool, r: usize) -> Option<(i32, i32)> {
    with_view_statics(|s| {
        let c = if view { &s.geom.view } else { &s.geom.draw };
        if c.draw_water[r] || c.draw_water[r + 1] { Some((c.col_start[r], c.col_end[r])) } else { None }
    })
}

fn lock_points(m: &'static ViewVec<ViewPoint>) -> std::sync::MutexGuard<'static, Vec<ViewPoint>> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Floor computed with the magic-number trick: add 12582912 - 0.5, read the result as an integer, and correct it when `x` is already an integer.
fn floor_magic(v: f32) -> i32 {
    let r = ((v + -0.5f32) + 12_582_912.0f32).to_bits().cast_signed() - 0x4b40_0000;
    let r1 = r.wrapping_add(1);
    if v == r1.to_f32_lossy() { r1 } else { r }
}

/// The original's ceiling: `x + 0.5 + 12582912` read as an integer, corrected when x is an integer.
fn ceil_magic(v: f32) -> i32 {
    let r = ((v + 0.5f32) + 12_582_912.0f32).to_bits().cast_signed() - 0x4b40_0000;
    let r1 = r.wrapping_sub(1);
    if v == r1.to_f32_lossy() { r1 } else { r }
}

/// Union of two `GridRect<i32>`: the per-field minimum and maximum.
fn union_rect(a: &GridRect<i32>, b: &GridRect<i32>) -> GridRect<i32> {
    GridRect { x1: a.x1.min(b.x1), y1: a.y1.min(b.y1), x2: a.x2.max(b.x2), y2: a.y2.max(b.y2) }
}

/// Clips the row's spans to the draw columns [`draw_col_start`, `draw_col_end` - 1]. The surviving spans go into a new render-texture entry added at the end of the list, created at the first leftover span.
pub fn add_spans_that_need_to_be_rendered(
    s: &ViewStatics,
    row: i32,
    info: &TTextureSpanInfo,
    out: &mut Vec<TRenderTexInfo>,
) -> bool {
    let mut current: Option<usize> = None;
    let r = row.wrap::<usize>();
    for span in &info.spans {
        let start = span.start.max(s.geom.draw.col_start[r]);
        let end = span.end.min(s.geom.draw.col_end[r] - 1);
        if start <= end {
            let idx = *current.get_or_insert_with(|| {
                out.push(TRenderTexInfo { row: 0, spans: Vec::new() });
                let i = out.len() - 1;
                out[i].row = row;
                i
            });
            out[idx].spans.push(TSpan { start, end });
        }
    }
    current.is_some()
}

/// Looks up the texture in the row's sorted list. If it is there, hands it on. Otherwise passes on and gives false.
pub fn add_spans_corresponding_to_texture(
    s: &ViewStatics,
    row: i32,
    texture: u32,
    out: &mut Vec<TRenderTexInfo>,
) -> bool {
    for info in &s.geom.texture_spans_for_rows[row.wrap::<usize>()] {
        if info.texture == texture {
            return add_spans_that_need_to_be_rendered(s, row, info, out);
        }
        if info.texture > texture {
            return false;
        }
    }
    false
}

/// Merges the span into the texture span info with any spans it touches (signed comparisons), then inserts it before the first span that comes after it.
pub fn merge_texture_span(info: &mut TTextureSpanInfo, span: &TSpan) {
    let (mut start, mut end) = (span.start, span.end);
    let mut i = 0;
    while i < info.spans.len() {
        let n = info.spans[i];
        if end < n.start {
            break;
        }
        if start > n.end {
            i += 1;
            continue;
        }
        if n.start < start {
            start = n.start;
        }
        if end < n.end {
            end = n.end;
        }
        info.spans.remove(i);
    }
    info.spans.insert(i, TSpan { start, end });
}

/// Adds the span [start - 1, end + 1], clamped to 0 and `cell_count_x` (unsigned), to the info for the texture. If none exists, a new one is inserted before the first texture with a larger number.
pub fn add_texture_span(cell_count_x: u32, list: &mut Vec<TTextureSpanInfo>, texture: u32, start: i32, end: i32) {
    let mut span = TSpan { start: start.wrapping_sub(1), end: end.wrapping_add(1) };
    if start <= 0 {
        span.start = 0;
    }
    if (span.end.cast_unsigned()) > cell_count_x {
        span.end = cell_count_x.cast_signed();
    }
    let mut pos = list.len();
    for (i, info) in list.iter().enumerate() {
        if info.texture >= texture {
            if info.texture == texture {
                merge_texture_span(&mut list[i], &span);
                return;
            }
            pos = i;
            break;
        }
    }
    list.insert(pos, TTextureSpanInfo { texture, spans: vec![span] });
}

/// Sets the u/v of the terrain and water points from the rotation, scaled by the texture scale for the current zoom times the terrain tiling factor. Does nothing if zoom and rotation match the last call. A rotation above 3 only writes the coordinates.
pub fn assign_terrain_and_water_texture_coordinates(s: &mut ViewStatics, dc: &dyn TerrainDrawContext) {
    if s.geom.texture_zoom == dc.zoom() && s.geom.texture_rotation == dc.rotation() {
        return;
    }
    let rot = dc.rotation();
    s.geom.texture_zoom = dc.zoom();
    s.geom.texture_rotation = rot;
    if rot.cast_unsigned() > 3 {
        return;
    }
    let scale = K_TEXTURE_SCALE[s.geom.cur_zoom.cast_unsigned() as usize] * s.terrain_tex_tiling_factor;
    let n = s.geom.size.num_vertices as usize;
    let mut pts = lock_points(&POINTS);
    let mut wpts = lock_points(&WATER_POINTS);
    if s.geom.uv_shift == [0.0; 2] && s.geom.uv_frame_size.is_none() {
        let (sx, sz) = (s.geom.size.city_size_x, s.geom.size.city_size_z);
        let uv = |p: &mut ViewPoint| {
            let (u, v) = match rot {
                0 => (p.x * scale, p.z * scale),
                1 => (p.z * scale, (sx - p.x) * scale),
                2 => ((sx - p.x) * scale, (sz - p.z) * scale),
                _ => ((sz - p.z) * scale, p.x * scale),
            };
            p.u = u;
            p.v = v;
        };
        for i in 0..n {
            uv(&mut pts[i]);
            uv(&mut wpts[i]);
        }
        return;
    }
    // A render-only terrain (a neighbouring city of the region): the same mapping, taken at the vertex's position in
    // the open city's world and mirrored around the open city's far edges, so the tiling runs on across the seam.
    let [ox, oz] = s.geom.uv_shift;
    let [sx, sz] = s.geom.uv_frame_size.unwrap_or([s.geom.size.city_size_x, s.geom.size.city_size_z]);
    let uv = |p: &mut ViewPoint| {
        let (x, z) = (p.x + ox, p.z + oz);
        let (u, v) = match rot {
            0 => (x * scale, z * scale),
            1 => (z * scale, (sx - x) * scale),
            2 => ((sx - x) * scale, (sz - z) * scale),
            _ => ((sz - z) * scale, x * scale),
        };
        p.u = u;
        p.v = v;
    };
    for i in 0..n {
        uv(&mut pts[i]);
        uv(&mut wpts[i]);
    }
}

/// Releases the textures of the current terrain type for every loaded zoom level.
pub fn release_loaded_terrain_textures(s: &mut ViewStatics) {
    let textures = textures_used_in_cur_terrain_type(s);
    for zoom in 0..5 {
        if s.terrain_textures_loaded[zoom] {
            for &t in &textures {
                if let Some(slot) = s.terrain_texture_binding[zoom].get_mut(t as usize)
                    && slot.is_some()
                {
                    *slot = None;
                }
            }
            s.terrain_textures_loaded[zoom] = false;
        }
    }
}

/// Textures used by the current terrain type. A type outside the table yields an empty list rather than an out-of-range index.
fn textures_used_in_cur_terrain_type(s: &ViewStatics) -> Vec<u32> {
    let t = s.cur_terrain_type;
    crate::terrain::with_statics(|ts| {
        ts.textures_used_in_terrain_type.get(t.wrap::<usize>()).map_or_default(|l| l.iter().copied().collect())
    })
}

/// Gets the binding for each texture of the current terrain type, using the instance number plus (zoom << 8). If that instance lookup fails, falls back to the plain texture.
pub fn set_up_textures_for_current_terrain_type_and_zoom(s: &mut ViewStatics, zoom: i32) {
    let z = zoom.wrap::<usize>();
    if s.terrain_textures_loaded[z] {
        return;
    }
    let factory = s.texture_binding_factory.clone().expect("spTextureBindingFactory");
    for t in textures_used_in_cur_terrain_type(s) {
        let mut key = PersistResourceKey {
            type_id: TERRAIN_TEXTURE_TYPE,
            group_id: TERRAIN_TEXTURE_GROUP,
            instance_id: t.wrapping_add((zoom.cast_unsigned()) << 8),
        };
        let table = &mut s.terrain_texture_binding[z];
        if table.len() <= t as usize {
            table.resize(t as usize + 1, None);
        }
        table[t as usize] = factory.get_binding_by_key(&key);
        if table[t as usize].is_none() {
            key.instance_id = t;
            table[t as usize] = factory.get_binding_by_key(&key);
        }
    }
    s.terrain_textures_loaded[z] = true;
}

pub fn change_terrain_type(s: &mut ViewStatics, terrain_type: i32) {
    if s.cur_terrain_type == terrain_type {
        return;
    }
    release_loaded_terrain_textures(s);
    s.cur_terrain_type = terrain_type;
    let zoom = s.geom.cur_zoom;
    set_up_textures_for_current_terrain_type_and_zoom(s, zoom);
}

/// How many `RegionThumbnailScope`s are open (the thumbnail is written on the game thread;
/// an atomic keeps the static plain).
static REGION_THUMBNAIL_DEPTH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// While alive, the region thumbnail is being drawn: the draw frustum's row end is folded through [`thumbnail_row_end`] (the `ThumbnailRowEnd` decision), so a mod can keep a large city's far terrain rows in the thumbnail.
#[must_use = "the scope is open only while it is alive"]
pub struct RegionThumbnailScope(());

impl RegionThumbnailScope {
    /// Opens the scope (scopes nest).
    pub fn new() -> Self {
        REGION_THUMBNAIL_DEPTH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self(())
    }
}

impl Default for RegionThumbnailScope {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for RegionThumbnailScope {
    fn drop(&mut self) {
        REGION_THUMBNAIL_DEPTH.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Whether the region thumbnail is being drawn on this thread: a `RegionThumbnailScope` is alive or
/// `::av_lib::utility::sc4_snapshot_scope` runs.
pub fn region_thumbnail_scope_open() -> bool {
    REGION_THUMBNAIL_DEPTH.load(std::sync::atomic::Ordering::Relaxed) > 0
        || ::av_lib::utility::in_region_snapshot_scope()
}

/// The row end of a region thumbnail pass: the game's `original` end, folded through the
/// [`framework::extension::decide::Site::ThumbnailRowEnd`] decision with `(row_count, vertex_count_z, row_start, 0)`.
/// An answer outside `i32` keeps the game's end. Public so a mod host can read the site the way the terrain pass does.
pub fn thumbnail_row_end(row_count: i32, vz: u32, row_start: i32, original: i32) -> i32 {
    use framework::extension::decide::{Site, decide};
    let answer = decide(
        Site::ThumbnailRowEnd,
        [i64::from(row_count), i64::from(vz), i64::from(row_start), 0],
        i64::from(original),
    );
    i32::try_from(answer).unwrap_or(original)
}

/// Computes the visible columns for each row by intersecting the frustum's 2D edges with the line z = row * 16, clamped to [0, the vertex count in X], then extending each row to the next one.
fn compute_draw_rects(f: &TerrainFrustum, vx: u32, vz: u32, rows: &mut FrustumRows, cols: &mut FrustumCols) {
    compute_draw_rects_in(f, vx, vz, rows, cols, false);
}

/// [`compute_draw_rects`]; with `in_region_thumbnail` the row end is folded through [`thumbnail_row_end`].
fn compute_draw_rects_in(
    f: &TerrainFrustum,
    vx: u32,
    vz: u32,
    rows: &mut FrustumRows,
    cols: &mut FrustumCols,
    in_region_thumbnail: bool,
) {
    let min_row_f = f.min_z * 0.0625;
    let row_start = floor_magic(min_row_f).max(0);
    rows.row_start = row_start;
    let row_count = ceil_magic(f.max_z * 0.0625).wrapping_add(1);
    let row_count =
        if in_region_thumbnail { thumbnail_row_end(row_count, vz, row_start, row_count) } else { row_count };
    let row_end = if row_count.cast_unsigned() > vz { vz.cast_signed() } else { row_count };
    rows.row_end = row_end;
    rows.row_last = row_end.wrapping_sub(1);
    // l80/l88: in the original they keep the previous value (or stack garbage) when there is no cut.
    let mut l80 = [0f32; 2];
    let mut l88 = [0f32; 2];
    let dir = [1.0f32, 0.0];
    let mut r = row_start;
    if r < row_end {
        loop {
            let origin = [0.0f32, r.to_f32_lossy() * 16.0];
            GeometryUtilities::rays_intersect_2d(&origin, &dir, &f.edge1_origin, &f.edge1_dir, Some(&mut l80));
            GeometryUtilities::rays_intersect_2d(&origin, &dir, &f.edge2_origin, &f.edge2_dir, Some(&mut l88));
            let left_x = l80[0];
            let col_lo = (if left_x < l88[0] { left_x } else { l88[0] }) * 0.0625;
            cols.col_start[r.wrap::<usize>()] = floor_magic(col_lo);
            let col_hi = (if l88[0] > left_x { l88[0] } else { l80[0] }) * 0.0625;
            cols.col_end[r.wrap::<usize>()] = ceil_magic(col_hi).wrapping_add(1);
            r += 1;
            if r >= rows.row_end {
                break;
            }
        }
    }
    rows.col_min = vx.cast_signed();
    rows.col_max = 0;
    for i in rows.row_start..rows.row_end {
        let i = i.wrap::<usize>();
        if cols.col_start[i] < 0 {
            cols.col_start[i] = 0;
        } else if cols.col_start[i].cast_unsigned() > vx {
            cols.col_start[i] = vx.cast_signed();
        }
        if cols.col_end[i].cast_unsigned() <= vx {
            if cols.col_end[i] < 0 {
                cols.col_end[i] = 0;
            }
        } else {
            cols.col_end[i] = vx.cast_signed();
        }
        if cols.col_start[i] < rows.col_min {
            rows.col_min = cols.col_start[i];
        }
        if cols.col_end[i] > rows.col_max {
            rows.col_max = cols.col_end[i];
        }
    }
    let mut a = rows.row_start;
    let mut b = a + 1;
    while b < rows.row_end {
        let (ai, bi) = (a.wrap::<usize>(), b.wrap::<usize>());
        if cols.col_start[ai] > cols.col_start[bi] {
            cols.col_start[ai] = cols.col_start[bi];
        }
        if cols.col_end[ai] < cols.col_end[bi] {
            cols.col_end[ai] = cols.col_end[bi];
        }
        b += 1;
        a += 1;
    }
}

/// Computes the minimum visible height per row from the frustum plane (a, b, c, d) at the two extreme columns. Rows with no visible columns get `f32::MAX`.
/// The width of the displacement map that gives the city edge layer heights, in values.
const EDGE_MAP_WIDTH: usize = 257;

/// A zeroed per-row buffer for the minimum visible heights: 260 rows up to the original's largest terrain (257
/// vertex rows), more for a wider one.
fn min_visible_ht_buffer() -> Vec<f32> {
    with_view_statics(|s| vec![0.0; (s.geom.size.vertex_count_z as usize + 3).max(260)])
}

impl ViewStatics {
    /// The height of city edge layer `layer` at border vertex `i`. The map covers one 256-cell city; a wider terrain
    /// repeats it every 256 vertices, which ends where it starts.
    pub fn city_edge_layer_height(&self, layer: usize, i: usize) -> f32 {
        let row = &self.geom.city_edge_layer_heights[layer];
        if i < row.len() { row[i] } else { row[i % (EDGE_MAP_WIDTH - 1)] }
    }
}

fn compute_minimum_visible_ht(f: &TerrainFrustum, rows: &FrustumRows, cols: &FrustumCols, out: &mut [f32]) {
    let (plane_a, plane_b, plane_d) = (f.plane[0], f.plane[2], f.plane[3]);
    let inv_plane_c = -1.0f32 / f.plane[1];
    for r in rows.row_start..rows.row_end {
        let i = r.wrap::<usize>();
        out[i] = f32::MAX;
        if cols.col_start[i] < cols.col_end[i] {
            let row_term = r.to_f32_lossy() * 16.0 * plane_b;
            let min_start = (cols.col_start[i].to_f32_lossy() * 16.0 * plane_a + plane_d + row_term) * inv_plane_c;
            out[i] = min_start;
            if cols.col_end[i] > 0 {
                let min_end =
                    (row_term + ((cols.col_end[i] - 1).to_f32_lossy() * 16.0 * plane_a + plane_d)) * inv_plane_c;
                if min_start > min_end {
                    out[i] = min_end;
                }
            }
        }
    }
}

/// Marks the rows whose terrain or water reaches the minimum visible height, and tightens the row ranges, keeping one row of margin before and two after.
fn compute_height_based_culling(min_ht: &[f32], vx: u32, rows: &mut FrustumRows, cols: &mut FrustumCols) {
    let pts = lock_points(&POINTS);
    let wpts = lock_points(&WATER_POINTS);
    let first_row = rows.row_start;
    let mut any_start = rows.row_end;
    let mut last_row = rows.row_last;
    rows.terrain_start = any_start;
    rows.terrain_end = any_start;
    rows.water_start = any_start;
    rows.water_end = any_start;
    let (mut any, mut any_t, mut any_w) = (false, false, false);
    let mut row = first_row;
    while row < rows.row_end {
        let i = row.wrap::<usize>();
        if cols.col_start[i] < cols.col_end[i] {
            let base = (i64::from(cols.col_start[i]) + i64::from(vx.cast_signed()) * i64::from(row)).wrap::<usize>();
            let n = cols.col_end[i] - cols.col_start[i];
            let (mut max_t, mut max_w, mut min_t) = (-f32::MAX, -f32::MAX, f32::MAX);
            let mut k = 0;
            loop {
                let ty = pts[base + k.wrap::<usize>()].y;
                let wy = wpts[base + k.wrap::<usize>()].y;
                max_t = if ty > max_t { ty } else { max_t };
                min_t = if ty < min_t { ty } else { min_t };
                max_w = if wy > max_w { wy } else { max_w };
                k += 1;
                if k == n {
                    break;
                }
            }
            let h = min_ht[i];
            cols.draw_terrain[i] = max_t >= h;
            cols.draw_water[i] = max_w >= h && max_w > min_t;
            if cols.draw_terrain[i] || cols.draw_water[i] {
                if !any {
                    any_start = if row <= 0 { 0 } else { row - 1 };
                    any = true;
                }
                if cols.draw_terrain[i] {
                    if !any_t {
                        rows.terrain_start = if row <= 0 { 0 } else { row - 1 };
                        any_t = true;
                    }
                    rows.terrain_end = row + 2;
                }
                if cols.draw_water[i] {
                    if !any_w {
                        rows.water_start = if row <= 0 { 0 } else { row - 1 };
                        any_w = true;
                    }
                    rows.water_end = row + 2;
                }
                if row < rows.row_last {
                    last_row = row + 1;
                }
            }
        } else {
            cols.draw_terrain[i] = false;
            cols.draw_water[i] = false;
        }
        row += 1;
    }
    let terrain_row_lo = if any_start < rows.row_start { rows.row_start } else { any_start };
    rows.row_start = terrain_row_lo;
    let water_row_lo = if rows.row_last < last_row { rows.row_last } else { last_row };
    rows.row_last = water_row_lo;
    let terrain_row_hi = water_row_lo + 1;
    rows.row_end = terrain_row_hi;
    rows.terrain_start = if rows.terrain_start < terrain_row_lo { terrain_row_lo } else { rows.terrain_start };
    let water_row_hi = if terrain_row_hi < rows.terrain_end { terrain_row_hi } else { rows.terrain_end };
    rows.terrain_end = water_row_hi;
    rows.water_start = if rows.water_start > terrain_row_lo { rows.water_start } else { terrain_row_lo };
    let row_margin = if terrain_row_hi > rows.water_end { rows.water_end } else { terrain_row_hi };
    rows.water_end = row_margin;
    rows.terrain_last = water_row_hi - 1;
    rows.water_last = row_margin - 1;
}

/// Each item's x is (i % VX) * 16 and z is floor(i / VX) * 16. Alpha is 255, and the field at offset 0x18 is zeroed.
pub fn init_terrain_surface_items(s: &ViewStatics) {
    if s.geom.size.num_vertices == 0 {
        return;
    }
    let mut pts = lock_points(&POINTS);
    let vx = s.geom.size.vertex_count_x;
    let mut i: u32 = 0;
    loop {
        let p = &mut pts[i as usize];
        p.x = (i % vx).to_f32_lossy() * 16.0;
        let row_f = (i / vx).to_f32_lossy();
        p.z = floor_magic(row_f).to_f32_lossy() * 16.0;
        p.color[3] = 255;
        p.scale_x = 0;
        i += 1;
        if i >= s.geom.size.num_vertices {
            break;
        }
    }
}

/// Loads a buffer from the graphics factory using the resource key {0x7ab50e44, 0x891b0e1a, instance} and the given colour type.
/// The result is written through the factory's out-parameter: the key is passed as a `PersistResourceKey` and the buffer is written into an `Option<Rc<dyn BufferInterface>>`, as with the typed `load_from_file_2`. Without a graphics factory, returns None.
pub fn get_buffer(s: &ViewStatics, instance: u32, color_type: i32) -> Option<Rc<dyn graphic::buffer::BufferInterface>> {
    let f = s.gimex_factory.as_ref()?;
    create_buffer_from_resource(&**f, instance, color_type).1
}

/// spImageFactory->CreateFromResource({0x7ab50e44, 0x891b0e1a, instance}, 1, &buf, color) with the
/// convention of [`get_buffer`]: (the low byte of the return, the buffer).
fn create_buffer_from_resource(
    f: &dyn GimexFactoryInterface,
    instance: u32,
    color_type: i32,
) -> (bool, Option<Rc<dyn graphic::buffer::BufferInterface>>) {
    let mut out: Option<Rc<dyn graphic::buffer::BufferInterface>> = None;
    let mut key =
        PersistResourceKey { type_id: TERRAIN_TEXTURE_TYPE, group_id: TERRAIN_TEXTURE_GROUP, instance_id: instance };
    let ok = f.create_from_resource((&raw mut key).cast::<c_void>(), 1, (&raw mut out).cast::<c_void>(), color_type);
    (ok.trunc::<u8>() != 0, out)
}

/// Sets the x and z of the grid, colour 0x00ff0000, and u/v = x/z * 0.0125. Also loads the shine mask as buffer 0x69efb7da with colour type 8.
pub fn init_water_surface_items(s: &mut ViewStatics) {
    if s.geom.size.num_vertices != 0 {
        let mut pts = lock_points(&WATER_POINTS);
        let vx = s.geom.size.vertex_count_x;
        let mut i: u32 = 0;
        loop {
            let p = &mut pts[i as usize];
            p.x = (i % vx).to_f32_lossy() * 16.0;
            let z = (i / vx).to_f32_lossy() * 16.0;
            p.z = z;
            p.color = 0x00ff_0000u32.to_le_bytes();
            p.u = p.x * 0.0125;
            p.v = z * 0.0125;
            p.scale_x = 0;
            i += 1;
            if i >= s.geom.size.num_vertices {
                break;
            }
        }
    }
    let buf = get_buffer(s, WATER_GLARE_MASK_INSTANCE, 8);
    s.water_glare_mask_buf = buf.as_ref().map_or(std::ptr::null_mut(), |b| Rc::as_ptr(b).cast::<()>() as *mut c_void);
    s.water_glare_mask = buf;
}

/// Builds the size-dependent data: points, triangle indices per row, and the border and water box edge points. The water colour comes from pixel (0, 0) of the water box gradient. Also builds the per-row arrays for the frustums.
pub fn create_terrain_size_specific_data_structures(s: &mut ViewStatics) {
    let gradient = s.water_box_gradient.clone();
    create_terrain_size_specific_data_structures_with(s, || {
        gradient.as_ref().expect("spWaterBoxGradient").get_pixel(0, 0)
    });
}

/// Same as the creation step above, with the water box gradient's pixel (0, 0) supplied by the `pixel` closure.
pub fn create_terrain_size_specific_data_structures_with(s: &mut ViewStatics, pixel: impl FnOnce() -> u32) {
    let nv = s.geom.size.num_vertices as usize;
    {
        let mut p = lock_points(&POINTS);
        if p.is_empty() {
            *p = vec![ViewPoint::default(); nv];
        }
    }
    init_terrain_surface_items(s);
    {
        let mut p = lock_points(&WATER_POINTS);
        if p.is_empty() {
            *p = vec![ViewPoint::default(); nv];
        }
    }
    init_water_surface_items(s);
    let cx = s.geom.size.cell_count_x;
    let mut per_row = cx.wrapping_mul(2).wrapping_mul(3);
    s.geom.indices.num_triangle_indices_per_row = per_row;
    if s.geom.indices.triangle_indices.is_empty() {
        s.geom.indices.triangle_indices = vec![0; per_row as usize];
    }
    if s.geom.indices.flipped_triangle_indices.is_empty() {
        s.geom.indices.flipped_triangle_indices = vec![0; per_row as usize];
    }
    if s.geom.indices.level_cell_quad_tri_indices.is_empty() {
        s.geom.indices.level_cell_quad_tri_indices = vec![0; per_row as usize];
    }
    let level_per_row: u32;
    if cx == 0 {
        level_per_row = 1;
    } else {
        let vx = s.geom.size.vertex_count_x;
        let (mut c, mut q, mut o) = (0u32, 0u32, 0usize);
        loop {
            let t = &mut s.geom.indices.triangle_indices;
            t[o] = c.trunc::<u16>();
            t[o + 1] = vx.wrapping_add(c).trunc::<u16>();
            t[o + 2] = c.wrapping_add(vx).wrapping_add(1).trunc::<u16>();
            t[o + 3] = c.trunc::<u16>();
            t[o + 4] = c.wrapping_add(vx).wrapping_add(1).trunc::<u16>();
            let c1 = c + 1;
            t[o + 5] = c1.trunc::<u16>();
            let f = &mut s.geom.indices.flipped_triangle_indices;
            f[o] = c.trunc::<u16>();
            f[o + 1] = vx.wrapping_add(c).trunc::<u16>();
            f[o + 2] = c1.trunc::<u16>();
            f[o + 3] = c1.trunc::<u16>();
            f[o + 4] = c.wrapping_add(vx).trunc::<u16>();
            f[o + 5] = c.wrapping_add(vx).wrapping_add(1).trunc::<u16>();
            let l = &mut s.geom.indices.level_cell_quad_tri_indices;
            l[o] = q.trunc::<u16>();
            l[o + 1] = q.wrapping_add(1).trunc::<u16>();
            l[o + 2] = q.wrapping_add(2).trunc::<u16>();
            l[o + 3] = q.wrapping_add(2).trunc::<u16>();
            l[o + 4] = q.wrapping_add(3).trunc::<u16>();
            l[o + 5] = q.trunc::<u16>();
            if c1 >= s.geom.size.cell_count_x {
                break;
            }
            o += 6;
            q += 4;
            c = c1;
        }
        per_row = s.geom.indices.num_triangle_indices_per_row;
        level_per_row = s.geom.size.cell_count_x + 1;
    }
    s.geom.indices.z_side_triangle_indices = z_side_triangle_indices(s.geom.size.cell_count_z);
    let cz = s.geom.size.cell_count_z;
    s.geom.indices.all_triangle_indices = vec![0; (u64::from(per_row) * u64::from(cz)).wrap::<usize>()];
    s.geom.indices.all_triangle_indices_shared = None;
    s.geom.indices.all_level_cell_indices =
        vec![0; i64::from(level_per_row.wrapping_mul(cz).cast_signed()).wrap::<usize>()];
    s.geom.level_cell_quads = Some(vec![Vec::new(); cz as usize]);
    s.geom.level_cell_infos = Some(vec![Vec::new(); cz as usize]);
    s.tri_quad_indices = [0, 2, 3, 0, 3, 1];
    s.flipped_tri_quad_indices = [0, 2, 1, 1, 2, 3];
    let (vx, vz) = (s.geom.size.vertex_count_x, s.geom.size.vertex_count_z);
    for side in 0..4 {
        let n = (if side & 1 == 0 { vx } else { vz }).cast_signed() * 2;
        for layer in 0..3 {
            s.geom.border_points[side][layer] = vec![BorderPoint::default(); n.wrap::<usize>()];
        }
        s.geom.water_box_points[side] = vec![WaterBoxPoint::default(); n.wrap::<usize>()];
    }
    let color = pixel();
    for side in 0..4 {
        let count = (if side & 1 != 0 { vz } else { vx }).cast_signed();
        let mut z = K_Z_START[side] * s.geom.size.city_size_z;
        let mut x = K_X_START[side] * s.geom.size.city_size_x;
        let (dx, dz) = (K_X_INCREMENT[side], K_Z_INCREMENT[side]);
        let mut i = 0;
        while i < count {
            let along = if side & 1 == 0 { x } else { z };
            let lo = i.wrap::<usize>();
            let hi = (i64::from(i) + i64::from(count)).wrap::<usize>();
            for layer in 0..3 {
                let bp = &mut s.geom.border_points[side][layer];
                bp[hi].x = x;
                bp[lo].x = x;
                let u = s.city_edge_tex_tiling_factors[layer] * along;
                bp[hi].u = u;
                bp[lo].u = u;
                bp[hi].z = z;
                bp[lo].z = z;
                bp[hi].color[3] = 255;
                bp[lo].color[3] = 255;
                if layer == 2 {
                    break;
                }
                bp[lo].v = 0.0;
                bp[hi].v = 1.0;
            }
            s.geom.border_points[side][2][hi].v = 0.0;
            s.geom.border_points[side][2][hi].y = 0.0;
            let wb = &mut s.geom.water_box_points[side];
            wb[hi].x = x;
            wb[lo].x = x;
            wb[hi].z = z;
            wb[lo].z = z;
            wb[lo].color = [(color >> 16).trunc::<u8>(), (color >> 8).trunc::<u8>(), color.trunc::<u8>(), 255];
            wb[hi].color[3] = 255;
            i += 1;
            x += dx;
            z += dz;
        }
    }
    for cols in [&mut s.geom.draw, &mut s.geom.view] {
        cols.col_start = vec![0; vz as usize];
        cols.col_end = vec![0; vz as usize];
        cols.draw_terrain = vec![false; vz as usize];
        cols.draw_water = vec![false; vz as usize];
    }
    s.geom.texture_zoom = 5;
    s.geom.texture_rotation = 4;
}

/// Frees what the creation step allocated, resetting each to an empty Vec.
pub fn delete_terrain_size_specific_data_structures(s: &mut ViewStatics) {
    lock_points(&POINTS).clear();
    lock_points(&WATER_POINTS).clear();
    s.geom.indices.triangle_indices = Vec::new();
    s.geom.indices.flipped_triangle_indices = Vec::new();
    s.geom.indices.z_side_triangle_indices = Vec::new();
    s.geom.indices.all_triangle_indices = Vec::new();
    s.geom.indices.all_triangle_indices_shared = None;
    s.geom.indices.level_cell_quad_tri_indices = Vec::new();
    s.geom.indices.all_level_cell_indices = Vec::new();
    s.geom.level_cell_quads = None;
    s.geom.level_cell_infos = None;
    for side in 0..4 {
        for layer in 0..3 {
            s.geom.border_points[side][layer] = Vec::new();
        }
        s.geom.water_box_points[side] = Vec::new();
    }
    s.geom.draw = FrustumCols::default();
    s.geom.view = FrustumCols::default();
}

/// The triangle indices of an edge wall of `cells` columns whose lower line of points follows its upper one: column
/// `c` is the quad between upper points `c`, `c + 1` and lower points `c + n`, `c + n + 1` (`n = cells + 1`), in the
/// order `sTriangleIndices` uses.
fn z_side_triangle_indices(cells: u32) -> Vec<u16> {
    let n = cells + 1;
    (0..cells)
        .flat_map(|c| [c, n + c, n + c + 1, c, n + c + 1, c + 1].map(framework::cast::IntCast::trunc::<u16>))
        .collect()
}

/// Colours the edges by the light on each side's normal, taken from the lighting manager's colour lookup. Luminance is converted to a byte and multiplied by the city-edge brightness factor (capped at 254), with a gradient up to 70 by height. The lighting manager is not yet available in the interface, so the caller supplies it.
pub fn light_border_cliffs(s: &mut ViewStatics, lighting: &dyn LightingManagerInterface) {
    light_border_cliffs_with(s, &|n| lighting.get_color_vector(n));
}

/// Same as the lighting-based version above, with the colour lookup supplied as `get_color`.
pub fn light_border_cliffs_with(s: &mut ViewStatics, get_color: &dyn Fn(&Vector3) -> Vector3) {
    // `side` is also the edge id, not only an index into `SIDE_NORMAL`.
    #[allow(clippy::needless_range_loop, reason = "side is also the edge id, not only an index")]
    for side in 0..4 {
        let n = &SIDE_NORMAL[side];
        let c = get_color(&Vector3::new(n[0], n[1], n[2]));
        let count = (if side & 1 == 0 { s.geom.size.vertex_count_x } else { s.geom.size.vertex_count_z }).cast_signed();
        if count <= 0 {
            continue;
        }
        let lum = c.y * K_COLOR_TO_LUMINANCE[1];
        let lum = (c.x * K_COLOR_TO_LUMINANCE[0] + lum) + c.z * K_COLOR_TO_LUMINANCE[2];
        let bits = (lum + 49152.0f32).to_bits().wrapping_add(0xb8c0_0000);
        let byte = bits.wrapping_sub(bits >> 8).trunc::<u8>();
        let scaled = i32::from(byte).to_f32_lossy() * s.city_edge_brightness_kludge_factor;
        let base_lum = if 254.0f32 < scaled { 254.0f32 } else { scaled };
        let doubled = base_lum + base_lum;
        let top_val = if 254.0f32 < doubled { 254.0f32 } else { doubled };
        let slope = (top_val - base_lum) / 70.0f32;
        let base = (base_lum.trunc_sat::<i32>()).trunc::<u8>();
        let bp = &mut s.geom.border_points[side];
        for i in 0..count.wrap::<usize>() {
            for row in bp.iter_mut() {
                let y = row[i].y;
                let v = if 70.0f32 <= y { top_val } else { slope * y + base_lum };
                let b = (v.trunc_sat::<i32>()).trunc::<u8>();
                row[i].color[2] = b;
                row[i].color[1] = b;
                row[i].color[0] = b;
            }
            let hi = i + count.wrap::<usize>();
            for layer in 0..2 {
                let b = bp[layer + 1][i].color[0];
                bp[layer][hi].color[2] = b;
                bp[layer][hi].color[1] = b;
                bp[layer][hi].color[0] = b;
            }
            bp[2][hi].color[2] = base;
            bp[2][hi].color[1] = base;
            bp[2][hi].color[0] = base;
        }
    }
}

/// The terrain view.
/// Only the members that the already ported cards use; the others add their own.
pub struct TerrainView3D {
    // The base class's count is not kept (com_class! on TerrainView3DCom).
    /// Both are zeroed by the constructor.
    pub is_initialized: bool,
    pub display_grid_read: bool,
    /// The city, with an extra reference taken in Init.
    pub city: Option<Rc<dyn CityInterface>>,
    /// The terrain.
    pub terrain: Option<Rc<dyn TerrainViewTerrain>>,
    /// The same terrain as the terrain field, seen by the drawing seam (R-O1-07a); Init writes
    /// both.
    pub terrain_render: Option<Rc<dyn TerrainRenderTerrain>>,
    /// The surface water.
    pub water: Option<Rc<dyn TerrainViewWater>>,
    /// The zone manager from `spCity->GetZoneManager()` and the lot manager from
    /// `spCity->GetLotManager()`,
    /// both written by Init.
    pub zone_manager: Option<Rc<dyn ZoneManagerInterface>>,
    pub lot_manager: Option<Rc<dyn LotManager>>,
    /// Zero in the constructor, and one when the lighting is up to date (`DoLighting`).
    pub auto_cell_cursor_update: bool,
    pub lighting_done: bool,
    /// The rectangle that `DoLighting` passes to the terrain (`SetLightingUpdateRect`).
    pub lighting_update_rect: GridRect<i32>,
    /// Zero in the constructor.
    pub night_factor_bits: i32,
    /// Set to one when the water color rectangle is empty, and `IsWaterGlareEnabled`.
    pub water_color_rect_empty: bool,
    pub is_water_glare_enabled: bool,
    /// The water color rectangle to update.
    pub water_color_update_rect: GridRect<i32>,
    /// The visible edges ((6 - `GetVisibleEdges`) % 4).
    pub visible_edge1: i32,
    pub visible_edge2: i32,
    /// `FLT_MAX` and -`FLT_MAX` in the constructor.
    pub max_height: f32,
    pub min_height: f32,
    /// The selected terrain area.
    pub selected_area: Option<Rc<RefCell<SelectedTerrainArea>>>,
    /// The view object face of the selected area (the area is in a `RefCell`), created with it so
    /// the renderer adds and removes the same object.
    pub selected_area_view: Option<Rc<crate::terrain_selection_view::SelectedTerrainAreaViewObject>>,
    /// The water ripple, set in Init.
    pub water_ripple: Option<Rc<crate::water_ripple::WaterRippleEffect>>,
    /// The water wave object. Nothing in this port creates one, so it stays `None`; the constructor and shutdown clear it. Init registers it with the renderer, and post-city init copies it to the terrain when it is set.
    pub water_wave: Option<Rc<crate::water_wave::SteWaterWave>>,
    /// The overlay managers, one slot per `tOverlayManagerType` (five slots). Shutdown shuts each one down directly.
    pub overlay_managers: [Option<Rc<crate::overlay_manager::OverlayManager>>; 5],
    /// The grid's texture binding (set up in Init and read by `DrawGrid`).
    pub grid_texture: Option<Rc<TextureBindingRef>>,
    /// The lines of the drawing frustum, held in the range from `draw_rows` through the view rows.
    pub draw_rows: FrustumRows,
    /// Set when the view frustum needs to be recalculated.
    pub view_rows_dirty: bool,
    /// The lines of the view frustum.
    pub view_rows: FrustumRows,
    /// The view's own COM object, which Shutdown passes to the renderer and MS2 services.
    /// Unlike the original game, the view lives in a `RefCell` inside [`TerrainView3DCom`]; the
    /// first COM wrapper registers itself here as a weak reference, so the view does not keep it
    /// alive.
    pub com: std::rc::Weak<TerrainView3DCom>,
}

impl TerrainView3D {
    /// Creates the view with its default state: one flag false, another true, two more true, the bounds set to `f32::MAX` and `f32::MIN`, most of the state zeroed, and a counter set to 1. Fields not set here stay zero.
    pub fn new() -> Self {
        Self {
            is_initialized: false,
            display_grid_read: false,
            city: None,
            terrain: None,
            terrain_render: None,
            water: None,
            zone_manager: None,
            lot_manager: None,
            auto_cell_cursor_update: false,
            lighting_done: true,
            lighting_update_rect: GridRect { x1: 0, y1: 0, x2: 0, y2: 0 },
            night_factor_bits: 0,
            water_color_rect_empty: true,
            is_water_glare_enabled: true,
            water_color_update_rect: GridRect { x1: 0, y1: 0, x2: 0, y2: 0 },
            visible_edge1: 0,
            visible_edge2: 0,
            max_height: f32::from_bits(0x7f7f_ffff),
            min_height: f32::from_bits(0xff7f_ffff),
            selected_area: None,
            selected_area_view: None,
            water_ripple: None,
            water_wave: None,
            overlay_managers: Default::default(),
            grid_texture: None,
            draw_rows: FrustumRows::default(),
            view_rows_dirty: true,
            view_rows: FrustumRows::default(),
            com: std::rc::Weak::new(),
        }
    }

    /// Appends the spans for the row that use the texture; see the free function.
    pub fn add_spans_corresponding_to_texture(&self, row: i32, texture: u32, out: &mut Vec<TRenderTexInfo>) -> bool {
        with_view_statics(|s| add_spans_corresponding_to_texture(s, row, texture, out))
    }

    /// Sets the rectangle that needs relighting. `None` means the whole city. If a light update is already pending, the new rectangle joins it; otherwise the new rectangle replaces it.
    pub fn set_lighting_update_rect(&mut self, rect: Option<&GridRect<i32>>) {
        let r = match rect {
            Some(r) => *r,
            None => with_view_statics(|s| GridRect {
                x1: 0,
                y1: 0,
                x2: s.geom.size.cell_count_x.cast_signed(),
                y2: s.geom.size.cell_count_z.cast_signed(),
            }),
        };
        if self.lighting_done {
            self.lighting_done = false;
            self.lighting_update_rect = r;
        } else {
            self.lighting_update_rect = union_rect(&self.lighting_update_rect, &r);
        }
    }

    /// Sets the rectangle that needs a water color refresh. `None` means the whole city. It joins the pending rectangle, or replaces it when none is pending.
    pub fn set_water_color_update_rect(&mut self, rect: Option<&GridRect<i32>>) {
        let r = match rect {
            Some(r) => *r,
            None => with_view_statics(|s| GridRect {
                x1: 0,
                y1: 0,
                x2: s.geom.size.cell_count_x.cast_signed(),
                y2: s.geom.size.cell_count_z.cast_signed(),
            }),
        };
        if self.water_color_rect_empty {
            self.water_color_rect_empty = false;
            self.water_color_update_rect = r;
        } else {
            self.water_color_update_rect = union_rect(&self.water_color_update_rect, &r);
        }
    }

    pub fn change_rotation(&mut self, dc: &dyn TerrainDrawContext) {
        with_view_statics(|s| s.geom.cur_rotation = dc.rotation());
        self.set_lighting_update_rect(None);
        self.set_water_color_update_rect(None);
        with_view_statics(|s| assign_terrain_and_water_texture_coordinates(s, dc));
    }

    /// Refreshes the textures for the new zoom level, the light and water color for the whole city, and the texture coordinates.
    pub fn change_zoom_level(&mut self, dc: &dyn TerrainDrawContext) {
        let zoom = dc.zoom();
        let rect = with_view_statics(|s| {
            if zoom == s.geom.cur_zoom {
                return None;
            }
            s.geom.cur_zoom = zoom;
            set_up_textures_for_current_terrain_type_and_zoom(s, zoom);
            Some(GridRect {
                x1: 0,
                y1: 0,
                x2: s.geom.size.cell_count_x.cast_signed(),
                y2: s.geom.size.cell_count_z.cast_signed(),
            })
        });
        let Some(rect) = rect else { return };
        self.set_lighting_update_rect(Some(&rect));
        if self.water_color_rect_empty {
            self.water_color_rect_empty = false;
            self.water_color_update_rect = rect;
        } else {
            self.water_color_update_rect = union_rect(&self.water_color_update_rect, &rect);
        }
        with_view_statics(|s| assign_terrain_and_water_texture_coordinates(s, dc));
    }

    pub fn clear_current_selections(&self) {
        if let Some(a) = &self.selected_area {
            a.borrow_mut().clear_current_selections();
        }
    }

    /// Inside a region-thumbnail scope the row end is folded through the `ThumbnailRowEnd` decision (see
    /// `compute_draw_rects_in`). This exists only in Avenue.
    pub fn compute_draw_rects_for_draw_frustum(&mut self, dc: &dyn TerrainDrawContext) {
        let f = dc.draw_frustum();
        let in_thumbnail = region_thumbnail_scope_open();
        with_view_statics(|s| {
            let (vx, vz) = (s.geom.size.vertex_count_x, s.geom.size.vertex_count_z);
            compute_draw_rects_in(&f, vx, vz, &mut self.draw_rows, &mut s.geom.draw, in_thumbnail);
        });
    }

    pub fn compute_minimum_visible_ht_at_draw_rows(&self, dc: &dyn TerrainDrawContext, out: &mut [f32]) {
        let f = dc.draw_frustum();
        with_view_statics(|s| compute_minimum_visible_ht(&f, &self.draw_rows, &s.geom.draw, out));
    }

    pub fn compute_height_based_culling_info_for_draw_frustum(&mut self, dc: &dyn TerrainDrawContext) {
        let mut min_ht = min_visible_ht_buffer();
        self.compute_minimum_visible_ht_at_draw_rows(dc, &mut min_ht);
        with_view_statics(|s| {
            let vx = s.geom.size.vertex_count_x;
            compute_height_based_culling(&min_ht, vx, &mut self.draw_rows, &mut s.geom.draw);
        });
    }

    pub fn compute_draw_frustum_optimization_info(&mut self, dc: &dyn TerrainDrawContext) {
        self.compute_draw_rects_for_draw_frustum(dc);
        dc.visible_edges(&mut self.visible_edge1, &mut self.visible_edge2);
        self.visible_edge1 = (6i32.wrapping_sub(self.visible_edge1)).wrapping_rem(4);
        self.visible_edge2 = (6i32.wrapping_sub(self.visible_edge2)).wrapping_rem(4);
        self.compute_height_based_culling_info_for_draw_frustum(dc);
    }

    pub fn compute_draw_rects_for_view_frustum(&mut self, dc: &dyn TerrainDrawContext) {
        let f = dc.view_frustum();
        with_view_statics(|s| {
            let (vx, vz) = (s.geom.size.vertex_count_x, s.geom.size.vertex_count_z);
            compute_draw_rects(&f, vx, vz, &mut self.view_rows, &mut s.geom.view);
        });
    }

    pub fn compute_minimum_visible_ht_at_view_rows(&self, dc: &dyn TerrainDrawContext, out: &mut [f32]) {
        let f = dc.view_frustum();
        with_view_statics(|s| compute_minimum_visible_ht(&f, &self.view_rows, &s.geom.view, out));
    }

    pub fn compute_height_based_culling_info_for_view_frustum(&mut self, dc: &dyn TerrainDrawContext) {
        let mut min_ht = min_visible_ht_buffer();
        self.compute_minimum_visible_ht_at_view_rows(dc, &mut min_ht);
        with_view_statics(|s| {
            let vx = s.geom.size.vertex_count_x;
            compute_height_based_culling(&min_ht, vx, &mut self.view_rows, &mut s.geom.view);
        });
    }

    /// Only runs when the view's option flag asks for it.
    pub fn compute_view_frustum_optimization_info(&mut self, dc: &dyn TerrainDrawContext) {
        if !self.view_rows_dirty {
            return;
        }
        self.view_rows_dirty = false;
        self.compute_draw_rects_for_view_frustum(dc);
        self.compute_height_based_culling_info_for_view_frustum(dc);
    }

    /// Rebuilds the list of spans for `row` by walking the vertices of rows `row` and `row + 1` alternately by column, layer by layer. The start of the span moves from one layer to the other.
    pub fn compute_texture_spans_for_row(&self, row: i32) {
        let terrain = self.terrain.clone().expect("+0x40 terrain");
        let mut dirty = TEX_SPAN_INFO_DIRTY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(b) = dirty.get_mut(row.wrap::<usize>()) {
            *b = false;
        }
        drop(dirty);
        with_view_statics(|s| {
            let cx = s.geom.size.cell_count_x;
            let mut list = std::mem::take(&mut s.geom.texture_spans_for_rows[row.wrap::<usize>()]);
            list.clear();
            let mut start: i32 = row;
            for layer in 0..3 {
                let mut cur: u32 = 0;
                if s.geom.size.vertex_count_x != 0 {
                    let mut idx: i32 = s.geom.size.vertex_count_x.wrapping_mul(row.cast_unsigned()).cast_signed();
                    let mut col: u32 = 0;
                    loop {
                        for inner in 0..2u32 {
                            let t = u32::from(terrain.vertex_texture(i64::from(idx), layer));
                            if cur == 0 {
                                if t != 0 {
                                    start = col.cast_signed();
                                }
                                cur = t;
                            } else if cur != t {
                                let end = (col.cast_signed()).wrapping_sub(i32::from(inner < 1));
                                add_texture_span(cx, &mut list, cur, start, end);
                                cur = t;
                                if cur != 0 {
                                    start = col.cast_signed();
                                }
                            }
                            let step = if inner == 0 { s.geom.size.vertex_count_x } else { 0u32.wrapping_sub(cx) };
                            idx = (step.cast_signed()).wrapping_add(idx);
                        }
                        col += 1;
                        if col >= s.geom.size.vertex_count_x {
                            break;
                        }
                    }
                }
                if cur != 0 {
                    add_texture_span(cx, &mut list, cur, start, cx.cast_signed());
                }
            }
            s.geom.texture_spans_for_rows[row.wrap::<usize>()] = list;
        });
    }

    /// If the light is not up to date, lights the terrain (passing the pending light rectangle) and then the border cliffs. `lighting` is the lighting manager.
    pub fn do_lighting(&mut self, lighting: &dyn LightingManagerInterface) {
        if self.lighting_done {
            return;
        }
        self.terrain.as_ref().expect("+0x40 terrain").do_lighting_using(lighting, &self.lighting_update_rect);
        with_view_statics(|s| light_border_cliffs(s, lighting));
        self.lighting_done = true;
    }
}

// ---------------------------------------------------------------------------------------------
// TerrainView3D (sheet R-O0-20b): bordas, altura e água, mensagens, triângulos, spans por
// textura, Pick, tuning e StaticInit/StaticShutdown.
// ---------------------------------------------------------------------------------------------

/// Class identifier for the terrain view 3D.
pub const CLSID_TERRAIN_VIEW3D: u32 = 0xc9b8_4e10;
/// Extra interface IDs that query-interface accepts besides the base unknown interface, including the view's own CLSID.
pub const IID_TERRAIN_VIEW3D_F18: u32 = 0x6771_477d;
pub const IID_TERRAIN_VIEW3D_THIS: u32 = 0xc989_f960;
pub const IID_TERRAIN_VIEW3D_F28: u32 = 0xe4fd_a3d4;
pub const IID_TERRAIN_VIEW3D_F20: u32 = 0x4522_94aa;
/// Message IDs handled by the message dispatch.
pub const MSG_TERRAIN_LIGHTING_CHANGED: u32 = <msg::LightingChanged as MessageId>::ID;
pub const MSG_TERRAIN_HEIGHT_CHANGED: u32 = <msg::TerrainEditA as MessageId>::ID;
pub const MSG_TOGGLE_DISPLAY_GRID: u32 = <msg::ZoneNotification as MessageId>::ID;
pub const MSG_WATER_SURFACE_CHANGED: u32 = <msg::RectChangedB as MessageId>::ID;
pub const MSG_VIEW_CHANGED_A: u32 = <msg::PostViewZoom as MessageId>::ID;
pub const MSG_VIEW_CHANGED_B: u32 = <msg::PostViewRotate as MessageId>::ID;
/// Terrain tuning exemplar (ReadTuningParameters/ReadPlumbingTuningData): type 0x6534284a,
/// group 0x88cd66e9, instance 1, requested from the spRM by the IID 0xa52160f5.
pub const TUNING_EXEMPLAR_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0x88cd_66e9, instance_id: 1 };
/// The IID the tuning exemplar is requested by (0xa52160f5); only the tests ask the fake spRM with it.
#[cfg(test)]
const IID_ISC_RES_EXEMPLAR_LOCAL: u32 = 0xa521_60f5;
/// Instance IDs of the two displacement-map resources used to set the city edge layer heights.
pub const K_DISPLACEMENT_MAP_INSTANCE_ID: [u32; 2] = [0xca5c_c9c0, 0xca5c_c9c1];
/// Minimum corner of the city bounding box, used when picking.
const PT_CITY_BOUNDING_BOX_MIN: [f32; 3] = [0.0, -32768.0, 0.0];

/// The cells [`TerrainView3D::pick`] steps through at most in the original: three times its largest city's side (256
/// cells).
const PICK_STEPS_ORIGINAL: u32 = 768;

/// This exists only in Avenue: the cells [`TerrainView3D::pick`] steps through at most over a city of `cells_x` x
/// `cells_z` cells: the original's 768 for every city up to its largest (256 cells a side), and three times the longer
/// side past that. A ray reaching a giant city's ground far from where it entered the city's box (the far part of a
/// 1024-cell city seen from a close zoom) used to stop after 768 cells and miss the ground, and the view target fell
/// to y = 0 under the terrain.
pub(crate) fn pick_step_limit(cells_x: u32, cells_z: u32) -> u32 {
    PICK_STEPS_ORIGINAL.max(cells_x.max(cells_z).saturating_mul(3))
}

use framework::x86::cvttss2si as cvtt_i32;

/// Sets the border height at point `i` of edge `side`, in the three layers. Each layer steps down by its city-edge layer height without going below 0. The water box is set to `min(height, sea)`.
pub fn update_border_height(s: &mut ViewStatics, side: usize, i: i32, height: f32, sea: f32) {
    let count = if side & 1 == 0 { s.geom.size.vertex_count_x } else { s.geom.size.vertex_count_z };
    let water_idx = (i.cast_unsigned()).wrapping_add(count) as usize;
    let i = i.wrap::<usize>();
    s.geom.water_box_points[side][water_idx].y = if height > sea { sea } else { height };
    let mut x1 = height;
    for layer in 0..2 {
        s.geom.border_points[side][layer][i].y = x1;
        let next_height = x1 - s.city_edge_layer_height(layer, i);
        x1 = if 0.0f32 > next_height { 0.0 } else { next_height };
        s.geom.border_points[side][layer][water_idx].y = x1;
    }
    s.geom.border_points[side][2][i].y = x1;
    s.geom.border_points[side][2][i].v = x1 * s.city_edge_tex_tiling_factors[2];
}

/// Sets the terrain size from the given cell counts in X and Z.
pub fn set_terrain_size(s: &mut ViewStatics, cells_x: u32, cells_z: u32) {
    let gradient = s.water_box_gradient.clone();
    set_terrain_size_with(s, cells_x, cells_z, || gradient.as_ref().expect("spWaterBoxGradient").get_pixel(0, 0));
}

/// Like `set_terrain_size`, but takes the value of pixel (0, 0) of the water-box gradient from `pixel` (see `create_terrain_size_specific_data_structures_with`). Sets the sizes, the edge vertex start and increment, and rebuilds the size-dependent structures.
pub fn set_terrain_size_with(s: &mut ViewStatics, cells_x: u32, cells_z: u32, pixel: impl FnOnce() -> u32) {
    if s.geom.size.cell_count_x == cells_x && s.geom.size.cell_count_z == cells_z {
        return;
    }
    s.geom.size.cell_count_x = cells_x;
    s.geom.size.cell_count_z = cells_z;
    let vx_count = cells_x.wrapping_add(1);
    s.geom.size.vertex_count_x = vx_count;
    let vz_count = cells_z.wrapping_add(1);
    s.geom.size.vertex_count_z = vz_count;
    let num_verts = vz_count.wrapping_mul(vx_count);
    s.geom.size.num_vertices = num_verts;
    s.geom.size.city_size_x = cells_x.to_f32_lossy() * 16.0;
    s.geom.size.city_size_z = cells_z.to_f32_lossy() * 16.0;
    s.geom.vert_start = [
        cells_z.wrapping_mul(vx_count).cast_signed(),
        num_verts.wrapping_sub(1).cast_signed(),
        cells_x.cast_signed(),
        0,
    ];
    s.geom.vert_increment = [1, (!cells_x).cast_signed(), -1, vx_count.cast_signed()];
    delete_terrain_size_specific_data_structures(s);
    create_terrain_size_specific_data_structures_with(s, pixel);
    // The per-row texture span tables start with the original's 256 rows; a deeper terrain needs one per cell row.
    let rows = cells_z.wrap::<usize>();
    if s.geom.texture_spans_for_rows.len() < rows {
        s.geom.texture_spans_for_rows.resize_with(rows, Vec::new);
    }
    let mut dirty = TEX_SPAN_INFO_DIRTY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if dirty.len() < rows {
        dirty.resize(rows, false);
    }
}

/// Marks rows `first` through `last` (inclusive) as dirty in the texture span info.
pub fn mark_texture_span_info_dirty(first: i32, last: i32) {
    if first > last {
        return;
    }
    let mut d = TEX_SPAN_INFO_DIRTY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for r in first..=last {
        d[r.wrap::<usize>()] = true;
    }
}

/// Writes the 6 triangle indices of cell (row, col) into the shared index list. The split bits of the terrain's vertex (row, col) choose the triangulation.
/// With a registered chunk-diagonal provider, a cell without the flags that pin its split uses the alternative triangulation when `cell_diagonal::cell_flip` says so. This
/// exists only in Avenue.
pub fn set_triangle_indices_for_cell(s: &mut ViewStatics, terrain: &dyn TerrainViewTerrain, row: i32, col: i32) {
    let vx = s.geom.size.vertex_count_x;
    let vertex_idx = i64::from(vx.wrapping_mul(row.cast_unsigned()).wrapping_add(col.cast_unsigned()).cast_signed());
    let flags = terrain.vertex_flags(vertex_idx);
    let (lo, hi) = (flags.trunc::<u8>(), (flags >> 8) as u8);
    let base = (row.cast_unsigned()).wrapping_mul(s.geom.indices.num_triangle_indices_per_row) as usize
        + (col.wrapping_mul(6)).wrap::<usize>();
    let c = col.trunc::<u16>();
    let x = vx.trunc::<u16>();
    s.geom.indices.all_triangle_indices_shared = None;
    let t = &mut s.geom.indices.all_triangle_indices[base..base + 6];
    let alt = hi & 0x30 != 0 || crate::cell_diagonal::cell_flip(col.cast_unsigned(), row.cast_unsigned(), flags);
    let first = if lo & 0x20 != 0 {
        [c, c, c]
    } else if hi & 2 == 0 {
        if alt {
            [c, x.wrapping_add(c), c.wrapping_add(1)]
        } else {
            [c, x.wrapping_add(c), c.wrapping_add(x).wrapping_add(1)]
        }
    } else if alt {
        [c.wrapping_add(1), x.wrapping_add(c), c]
    } else {
        [c.wrapping_add(x).wrapping_add(1), x.wrapping_add(c), c]
    };
    t[..3].copy_from_slice(&first);
    let second = if lo & 0x40 != 0 {
        [c, c, c]
    } else if !alt {
        if hi & 2 == 0 {
            [c, c.wrapping_add(x).wrapping_add(1), c.wrapping_add(1)]
        } else {
            [c.wrapping_add(1), c.wrapping_add(x).wrapping_add(1), c]
        }
    } else {
        let c_plus_one = c.wrapping_add(1);
        if hi & 2 == 0 {
            [c_plus_one, c.wrapping_add(x), c_plus_one.wrapping_add(x)]
        } else {
            [x.wrapping_add(c_plus_one), c.wrapping_add(x), c_plus_one]
        }
    };
    t[3..].copy_from_slice(&second);
}

/// Port-only, for a registered chunk-diagonal provider: `set_triangle_indices_for_cell` for every cell with a corner in the vertex
/// rectangle `r` (inclusive), clamped to the cells; nothing before sAllTriangleIndices exists.
pub fn resplit_cells_around(s: &mut ViewStatics, terrain: &dyn TerrainViewTerrain, r: &GridRect<i32>) {
    let (cx, cz) = (s.geom.size.cell_count_x.cast_signed(), s.geom.size.cell_count_z.cast_signed());
    let needed = u64::from(s.geom.indices.num_triangle_indices_per_row) * u64::from(s.geom.size.cell_count_z);
    if cx <= 0 || cz <= 0 || (s.geom.indices.all_triangle_indices.len() as u64) < needed {
        return;
    }
    for row in (r.y1 - 1).max(0)..=r.y2.min(cz - 1) {
        for col in (r.x1 - 1).max(0)..=r.x2.min(cx - 1) {
            set_triangle_indices_for_cell(s, terrain, row, col);
        }
    }
}

/// Finds the next texture to draw, starting from row `rows[*idx]`: the first texture not in `done` that has spans to draw. Collects its spans from the following rows in the list.
pub fn get_next_texture_to_draw(
    s: &ViewStatics,
    rows: &[i32],
    idx: &mut i32,
    done: &std::collections::BTreeSet<u32>,
    texture: &mut u32,
    out: &mut Vec<TRenderTexInfo>,
) {
    out.clear();
    let n = rows.len().trunc::<i32>();
    if *idx >= n {
        return;
    }
    loop {
        let row = rows[(*idx).wrap::<usize>()];
        for info in &s.geom.texture_spans_for_rows[row.wrap::<usize>()] {
            if done.contains(&info.texture) {
                continue;
            }
            if add_spans_that_need_to_be_rendered(s, row, info, out) {
                *texture = info.texture;
                for j in (*idx + 1)..n {
                    add_spans_corresponding_to_texture(s, rows[j.wrap::<usize>()], *texture, out);
                }
                return;
            }
        }
        *idx += 1;
        if *idx >= n {
            return;
        }
    }
}

/// Returns the alpha of `texture` at the vertex. It scans the layer u16 values until it finds the texture or a zero; the surface drawing code uses it this way.
fn texture_alpha_at<T: TerrainViewTerrain + ?Sized>(terrain: &T, vertex: i64, texture: u32) -> u8 {
    for layer in 0..3 {
        let t = u32::from(terrain.vertex_texture(vertex, layer));
        if texture == t {
            return terrain.vertex_texture_alpha(vertex, layer);
        }
        if t == 0 {
            break;
        }
    }
    0
}

/// Writes the alpha of `texture` into the points a span draws, before it is drawn: the vertices `first..=last` of the
/// span's lower vertex row and the same columns of the row above it, `stride` vertices further. An empty span
/// (`last < first`) writes nothing. Each row is one bulk fill of the terrain ([`TerrainViewTerrain::fill_texture_alpha`]).
fn write_span_alpha(
    terrain: &dyn TerrainViewTerrain,
    points: &mut [ViewPoint],
    texture: u32,
    first: i32,
    last: i32,
    stride: i32,
) {
    if last < first {
        return;
    }
    let count = (last - first).wrap::<usize>() + 1;
    for row_first in [first, first.wrapping_add(stride)] {
        let start = row_first.wrap::<usize>();
        terrain.fill_texture_alpha(texture, start, &mut points[start..start + count]);
    }
}

use av_iface::get_property_value as prop_f32;

use av_iface::get_property_value as prop_bool;

use av_iface::get_property_value as prop_u8;

/// Reads the float-vector property `id` from the holder into `out`, and returns whether it was read.
fn prop_vec_f32(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<f32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    *out = v.float32_values();
    true
}

/// The tuning exemplar (`TUNING_EXEMPLAR_KEY`) as property holder, or None if the spRM does not
/// have it (the original returns `GetResource` false).
fn tuning_holder() -> Option<Rc<dyn PropertyHolderInterface>> {
    let ex = av_iface::sl::get_resource::<dyn ResExemplarInterface>(&TUNING_EXEMPLAR_KEY)?;
    Some(ex.as_isc_property_holder().expect("AsISCPropertyHolder null (the original crashes)"))
}

/// Reads the four plumbing colors (each packed as four little-endian bytes) and the boolean flag from the tuning exemplar. Returns false if there is no exemplar.
pub fn read_plumbing_tuning_data(colors: &mut [u32; 4], draw_flag: &mut bool) -> bool {
    let Some(h) = tuning_holder() else { return false };
    read_plumbing_tuning_from(&*h, colors, draw_flag);
    true
}

/// Reads the plumbing colors and flag from the property holder.
pub fn read_plumbing_tuning_from(h: &dyn PropertyHolderInterface, colors: &mut [u32; 4], draw_flag: &mut bool) {
    for (k, id) in [0x497f_42a4u32, 0xe97f_42b0, 0xa97f_42ce, 0x097f_4c4e].into_iter().enumerate() {
        if let Some(p) = h.get_property(id) {
            let v = p.get_property_value();
            let values = v.uint8_values();
            // A short array reads as 0.
            let b: [u8; 4] = std::array::from_fn(|i| values.get(i).copied().unwrap_or_default());
            colors[k] = u32::from_le_bytes(b);
        }
    }
    prop_bool(h, 0x297f_42b7, draw_flag);
}

/// Initializes the city edge layer heights. Does nothing without the image factory. Otherwise reads two layers of 257 heights from row 0 of the displacement map, each as `(pixel - 127) * 0.5 + mean height for that layer`.
/// `load` creates the resource from the instance ID, locks it, and reads pixels from row 0 of the raw buffer (`*mut c_void`).
pub fn initialize_city_edge_layer_heights_with(
    s: &mut ViewStatics,
    load: &dyn Fn(u32) -> Option<Box<dyn Fn(i32) -> u32>>,
) {
    if s.gimex_factory.is_none() {
        return;
    }
    let mean = K_MEAN_CITY_EDGE_LAYER_HEIGHTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    for layer in 0..2 {
        if let Some(px) = load(K_DISPLACEMENT_MAP_INSTANCE_ID[layer]) {
            for x in 0..EDGE_MAP_WIDTH {
                let pixel_val = px(x.trunc::<i32>());
                s.geom.city_edge_layer_heights[layer][x] =
                    f32::midpoint(pixel_val.to_f32_lossy(), -127.0f32) + mean[layer];
            }
        }
    }
}

/// Initializes the city edge layer heights (see `get_buffer` for the convention). On success it reads the height and width (results discarded), reads pixels for x in 0..257 at row 0, and releases the resource on drop. A successful load with a null buffer panics here (`expect`) rather than dereferencing null.
pub fn initialize_city_edge_layer_heights(s: &mut ViewStatics) {
    let Some(f) = s.gimex_factory.clone() else { return };
    initialize_city_edge_layer_heights_with(s, &|inst| {
        let (ok, buf) = create_buffer_from_resource(&*f, inst, 2);
        if !ok {
            return None;
        }
        let buf = buf.expect("CreateFromResource true with a null buffer (the original calls through null)");
        buf.height();
        buf.width();
        Some(Box::new(move |x| buf.get_pixel(x.cast_unsigned(), 0)))
    });
}

/// Reads the tuning parameters into the view statics; returns whether that succeeded.
pub fn read_tuning_parameters(s: &mut ViewStatics) -> bool {
    let Some(h) = tuning_holder() else { return false };
    apply_tuning_parameters(s, &*h);
    true
}

/// After the property-holder cast, applies: the texture tiling factor divided by 100; the water parameters; the night color adjustment (three floats, read even when the vector is shorter); the mean city edge layer heights; the factors 1 / mean height and 0.015625 for the third layer; the city edge layer height initialization; and the brightness kludge factor.
pub fn apply_tuning_parameters(s: &mut ViewStatics, h: &dyn PropertyHolderInterface) {
    prop_f32(h, 0x89a3_12c0, &mut s.terrain_tex_tiling_factor);
    s.terrain_tex_tiling_factor /= 100.0f32;
    prop_f32(h, 0x29ab_15c0, &mut s.water_depth_for_max_alpha);
    prop_u8(h, 0x29ab_15c1, &mut s.water_min_alpha);
    prop_f32(h, 0x29ab_15c2, &mut s.water_depth_to_color_gradient_factor);
    prop_bool(h, 0x29ab_15c3, &mut s.display_water_surface);
    prop_bool(h, 0x29ab_15c4, &mut s.display_terrain_surface);
    let mut adj = Vec::new();
    prop_vec_f32(h, 0x29ab_15c5, &mut adj);
    // Unlike the original game, this copies the 3 floats without checking the size of the vector's
    // buffer.
    for k in 0..3 {
        s.water_night_color_adjustment[k] = adj.get(k).copied().unwrap_or(0.0);
    }
    let mean = {
        let mut m = K_MEAN_CITY_EDGE_LAYER_HEIGHTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        prop_vec_f32(h, 0x29ab_15c6, &mut m);
        m.clone()
    };
    // Two parallel arrays are indexed by `k`; the bound is fixed at 2, not the slice length.
    #[allow(clippy::needless_range_loop, reason = "two parallel arrays are indexed by k; the bound is fixed at 2")]
    for k in 0..2 {
        s.city_edge_tex_tiling_factors[k] = 1.0f32 / mean[k];
    }
    s.city_edge_tex_tiling_factors[2] = f32::from_bits(0x3c80_0000);
    initialize_city_edge_layer_heights(s);
    prop_f32(h, 0x29ab_15c7, &mut s.city_edge_brightness_kludge_factor);
}

impl TerrainView3D {
    /// Returns the class identifier of this view.
    pub fn get_gz_clsid(&self) -> u32 {
        CLSID_TERRAIN_VIEW3D
    }

    /// Stores the grid-display flag, then asks the terrain to redraw the entire city (redisplay from (0, 0) across all cells).
    pub fn set_display_grid_flag(&mut self, display: bool) {
        let rect = with_view_statics(|s| {
            if s.display_grid == display {
                return None;
            }
            s.display_grid = display;
            Some(GridRect {
                x1: 0,
                y1: 0,
                x2: s.geom.size.cell_count_x.cast_signed(),
                y2: s.geom.size.cell_count_z.cast_signed(),
            })
        });
        if let Some(rect) = rect {
            self.terrain.as_ref().expect("+0x40 terrain").redisplay_terrain(false, false, &rect, 0);
        }
    }

    /// Fills the height points for the rectangle (inclusive) from terrain altitudes, and the city's edges via `UpdateBorderHeight` with the sea level.
    pub fn obtain_height_field_info(&self, r: &GridRect<i32>) {
        let terrain = self.terrain.clone().expect("+0x40 terrain");
        let sea = terrain.sea_level();
        if r.y1 > r.y2 {
            return;
        }
        let mut pts = lock_points(&POINTS);
        with_view_statics(|s| {
            let mut row = r.y1;
            loop {
                if r.x1 <= r.x2 {
                    let mut col = r.x1;
                    let mut idx = (s.geom.size.vertex_count_x.cast_signed()).wrapping_mul(row).wrapping_add(col);
                    loop {
                        let alt = terrain.vertex_altitude(i64::from(idx));
                        pts[idx.wrap::<usize>()].y = alt;
                        if row == s.geom.size.cell_count_z.cast_signed() {
                            update_border_height(s, 0, col, alt, sea);
                        }
                        if col == s.geom.size.cell_count_x.cast_signed() {
                            update_border_height(
                                s,
                                1,
                                (s.geom.size.cell_count_z.cast_signed()).wrapping_sub(row),
                                alt,
                                sea,
                            );
                        }
                        if row == 0 {
                            update_border_height(
                                s,
                                2,
                                (s.geom.size.cell_count_x.cast_signed()).wrapping_sub(col),
                                alt,
                                sea,
                            );
                        }
                        if col == 0 {
                            update_border_height(s, 3, row, alt, sea);
                        }
                        idx = idx.wrapping_add(1);
                        let more = col < r.x2;
                        col += 1;
                        if !more {
                            break;
                        }
                    }
                }
                let more = row < r.y2;
                row += 1;
                if !more {
                    break;
                }
            }
        });
        drop(pts);
        // Port-only: a registered chunk-diagonal provider may answer from the altitudes, so the cells
        // touching the changed vertices are re-split. The original's split depends on the flags alone and
        // it re-splits only when they change.
        if crate::cell_diagonal::split_follows_altitudes() {
            crate::cell_diagonal::invalidate_chunk_diagonals();
            with_view_statics(|s| resplit_cells_around(s, &*terrain, r));
        }
    }

    pub fn obtain_water_surface_info(&mut self, r: &GridRect<i32>) {
        let grad = with_view_statics(|s| s.water_color_depth_gradient.clone());
        self.obtain_water_surface_info_with(r, &|x, y| {
            grad.as_ref().expect("spWaterColorDepthGradient").get_pixel(x, y)
        });
    }

    /// Water height is depth plus altitude where depth is positive, otherwise the sea level, and is written to sWaterPoints. The water box at the edges is colored by depth using the `GetPixel` (slot 23) of spWaterColorDepthGradient given by `pixel`, and the water color rectangle is updated.
    pub fn obtain_water_surface_info_with(&mut self, r: &GridRect<i32>, pixel: &dyn Fn(u32, u32) -> u32) {
        let terrain = self.terrain.clone().expect("+0x40 terrain");
        let water = self.water.clone().expect("+0x48 water");
        let sea = terrain.sea_level();
        {
            let mut wp = lock_points(&WATER_POINTS);
            let vx = with_view_statics(|s| s.geom.size.vertex_count_x.cast_signed());
            let mut row = r.y1;
            while row <= r.y2 {
                if r.x1 <= r.x2 {
                    let mut idx = r.x1.wrapping_add(vx.wrapping_mul(row));
                    let mut col = r.x1 - 1;
                    loop {
                        let d = water.water_depth(i64::from(idx));
                        wp[idx.wrap::<usize>()].y =
                            if d > 0.0f32 { d + terrain.vertex_altitude(i64::from(idx)) } else { sea };
                        idx = idx.wrapping_add(1);
                        col += 1;
                        if col >= r.x2 {
                            break;
                        }
                    }
                }
                let more = row < r.y2;
                row += 1;
                if !more {
                    break;
                }
            }
            with_view_statics(|s| {
                for side in 0..4 {
                    let count = (if side & 1 == 0 { s.geom.size.vertex_count_x } else { s.geom.size.vertex_count_z })
                        .cast_signed();
                    let mut v = s.geom.vert_start[side];
                    for i in 0..count.max(0).wrap::<usize>() {
                        let wb = &mut s.geom.water_box_points[side];
                        wb[i].y = wp[v.wrap::<usize>()].y;
                        let diff = wb[i].y - wb[i + count.wrap::<usize>()].y;
                        if diff > 0.0f32 {
                            let scaled_diff = diff * s.water_depth_to_color_gradient_factor;
                            let grad_idx = cvtt_i32(scaled_diff).cast_unsigned();
                            let y = if s.geom.water_box_gradient_ht < grad_idx {
                                s.geom.water_box_gradient_ht
                            } else {
                                grad_idx
                            };
                            let p = pixel(0, y);
                            let c = &mut s.geom.water_box_points[side][i + count.wrap::<usize>()].color;
                            c[0] = (p >> 16).trunc::<u8>();
                            c[1] = (p >> 8).trunc::<u8>();
                            c[2] = p.trunc::<u8>();
                        }
                        v = v.wrapping_add(s.geom.vert_increment[side]);
                    }
                }
            });
        }
        if self.water_color_rect_empty {
            self.water_color_rect_empty = false;
            self.water_color_update_rect = *r;
        } else {
            self.water_color_update_rect = union_rect(&self.water_color_update_rect, r);
        }
    }

    pub fn do_message(&mut self, msg: &dyn framework::message2::Message2) -> bool {
        let rect_of = |m: &dyn framework::message2::Message2| {
            let a = m.get_data(1).trunc::<u32>();
            let b = m.get_data(2).trunc::<u32>();
            GridRect {
                x1: (a >> 16).cast_signed(),
                y1: (b >> 16).cast_signed(),
                x2: (a & 0xffff).cast_signed(),
                y2: (b & 0xffff).cast_signed(),
            }
        };
        match_msg!(msg {
            msg::LightingChanged(_) => {
                self.set_lighting_update_rect(None);
                self.set_water_color_update_rect(None);
                self.night_factor_bits = msg.get_data(2).trunc::<i32>();
                return true;
            }
            // MSG_TERRAIN_HEIGHT_CHANGED
            msg::TerrainEditA(_) => {
                let r = rect_of(msg);
                self.obtain_height_field_info(&r);
            }
            // MSG_TOGGLE_DISPLAY_GRID
            msg::ZoneNotification(_) => {
                let on = with_view_statics(|s| s.display_grid);
                self.set_display_grid_flag(!on);
                return true;
            }
            // MSG_WATER_SURFACE_CHANGED
            msg::RectChangedB(_) => {
                let r = rect_of(msg);
                self.obtain_water_surface_info(&r);
            }
            msg::PostViewZoom(_) | msg::PostViewRotate(_) => {}
            _ => return true,
        });
        self.view_rows_dirty = true;
        true
    }

    /// Draws the terrain rows inside the drawing frustum, without texture.
    pub fn draw_texture_less_terrain_surface_with_vert_buf_extension(&self) -> bool {
        use crate::vert_buf_extn as vb;
        vb::create_buffer();
        let mut row = self.draw_rows.terrain_start;
        while row < self.draw_rows.terrain_last {
            let r = row.wrap::<usize>();
            let (draw, start, end) = with_view_statics(|s| {
                (
                    s.geom.draw.draw_terrain[r] || s.geom.draw.draw_terrain[r + 1],
                    s.geom.draw.col_start[r],
                    s.geom.draw.col_end[r],
                )
            });
            if draw {
                let last = end - 1;
                if last > start {
                    vb::draw_prims_indexed_using_vert_buf(row, start, last);
                }
            }
            row += 1;
        }
        vb::flush_buffer();
        true
    }

    pub fn get_next_texture_to_draw(
        &self,
        rows: &[i32],
        idx: &mut i32,
        done: &std::collections::BTreeSet<u32>,
        texture: &mut u32,
        out: &mut Vec<TRenderTexInfo>,
    ) {
        with_view_statics(|s| get_next_texture_to_draw(s, rows, idx, done, texture, out));
    }

    /// Draws the terrain surface row spans texture by texture. For each span, the texture's alpha at the vertices of rows `row` and `row + 1` is written into the point data, then the span is drawn.
    pub fn draw_terrain_surface_rows_with_vert_buf_extension(&self, dc: &dyn TerrainDrawContext, rows: &[i32]) {
        use crate::vert_buf_extn as vb;
        let terrain = self.terrain.clone().expect("+0x40 terrain");
        let mut out = Vec::new();
        let mut done = std::collections::BTreeSet::new();
        let mut idx = 0i32;
        let mut tex = 0u32;
        loop {
            self.get_next_texture_to_draw(rows, &mut idx, &done, &mut tex, &mut out);
            if out.is_empty() {
                break;
            }
            vb::flush_buffer();
            vb::create_buffer();
            done.insert(tex);
            let slot = (tex & 0xffff_0fff) as usize;
            let frame = (tex >> 12) & 0xf;
            let binding =
                with_view_statics(|s| s.terrain_texture_binding[s.geom.cur_zoom.wrap::<usize>()][slot].clone());
            dc.set_terrain_texture(binding.as_ref(), frame, 0);
            let vx = with_view_statics(|s| s.geom.size.vertex_count_x.cast_signed());
            for info in &out {
                let base = info.row.wrapping_mul(vx);
                for sp in &info.spans {
                    let (first, last) = (sp.start.wrapping_add(base), sp.end.wrapping_add(base));
                    write_span_alpha(&*terrain, &mut lock_points(&POINTS), tex, first, last, vx);
                    if sp.end > sp.start {
                        // spVertexData is sPoints itself (`VertexData::Points`): the alphas just
                        // written are what the row loads read, as in the original.
                        vb::draw_prims_indexed_using_vert_buf(info.row, sp.start, sp.end);
                    }
                }
            }
        }
    }

    pub fn set_terrain_size(&self, cells_x: u32, cells_z: u32) {
        with_view_statics(|s| set_terrain_size(s, cells_x, cells_z));
    }

    pub fn mark_texture_span_info_dirty(&self, first: i32, last: i32) {
        mark_texture_span_info_dirty(first, last);
    }

    pub fn set_triangle_indices_for_cell(&self, row: i32, col: i32) {
        let terrain = self.terrain.clone().expect("+0x40 terrain");
        with_view_statics(|s| set_triangle_indices_for_cell(s, &*terrain, row, col));
    }

    pub fn set_triangle_indices_for_all_rows(&self) {
        let (cx, cz) = with_view_statics(|s| (s.geom.size.cell_count_x, s.geom.size.cell_count_z));
        for row in 0..cz {
            for col in 0..cx {
                self.set_triangle_indices_for_cell(row.cast_signed(), col.cast_signed());
            }
        }
    }

    /// Returns the overlay manager registered for `kind`.
    pub fn get_overlay_manager(&self, kind: u32) -> Option<Rc<dyn OverlayManagerInterface>> {
        self.overlay_managers[kind as usize].clone().map(|m| m as Rc<dyn OverlayManagerInterface>)
    }

    pub fn mark_selected_cells(&self, cells: &[GridPoint<i32>], color: u32, clear: bool) -> bool {
        self.selected_area.as_ref().is_some_and(|a| a.borrow_mut().mark_selected_cells(cells, color, clear))
    }

    pub fn mark_selected_rect(&self, rect: &GridRect<i32>, color: u32, clear: bool) -> bool {
        self.selected_area.as_ref().is_some_and(|a| a.borrow_mut().mark_selected_rect(rect, color, clear))
    }

    pub fn mark_selected_point(&self, p: &GridPoint<i32>, color: u32, clear: bool) -> bool {
        self.selected_area.as_ref().is_some_and(|a| a.borrow_mut().mark_selected_point(p, color, clear))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn mark_selected_textured(
        &self,
        p: &GridPoint<i32>,
        key: &PersistResourceKey,
        rotation: u8,
        flip: bool,
        color: u32,
        alpha: u8,
        clear: bool,
    ) -> bool {
        self.selected_area
            .as_ref()
            .is_some_and(|a| a.borrow_mut().mark_selected_textured(p, key, rotation, flip, color, alpha, clear))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn mark_selected_textured_combiner(
        &self,
        p: &GridPoint<i32>,
        key: &PersistResourceKey,
        rotation: u8,
        flip: bool,
        rgba: u32,
        op: u32,
        clear: bool,
    ) -> bool {
        self.selected_area
            .as_ref()
            .is_some_and(|a| a.borrow_mut().mark_selected_textured_combiner(p, key, rotation, flip, rgba, op, clear))
    }

    /// Forwards to the five-argument pick without considering water.
    pub fn pick4(&self, origin: &[f32; 3], dir: &[f32; 3], out: Option<&mut [f32; 3]>) -> bool {
        self.pick(origin, dir, out, false)
    }

    /// Casts the ray against the city's box, then steps up to 768 cells from cell to cell (each step tests three cells in the dominant direction). It tests the two triangles of each cell, with the water on top if `with_water`. When the automatic cell cursor update flag is set, it marks the cell found.
    /// This exists only in Avenue: over a city larger than the original's largest the steps go up to three times its
    /// longer side ([`pick_step_limit`]) instead of 768.
    pub fn pick(&self, origin: &[f32; 3], dir: &[f32; 3], mut out: Option<&mut [f32; 3]>, with_water: bool) -> bool {
        let (csx, csz, cx, cz, vx, vz) = with_view_statics(|s| {
            (
                s.geom.size.city_size_x,
                s.geom.size.city_size_z,
                s.geom.size.cell_count_x,
                s.geom.size.cell_count_z,
                s.geom.size.vertex_count_x,
                s.geom.size.vertex_count_z,
            )
        });
        let bmax = [csx, 32768.0f32, csz];
        let mut hit = *origin;
        if !GeometryUtilities::ray_intersects_bounding_box(
            origin,
            dir,
            &PT_CITY_BOUNDING_BOX_MIN,
            &bmax,
            Some(&mut hit),
        ) {
            return false;
        }
        let half_x = csx * 0.5f32;
        let half_z = csz * 0.5f32;
        let off_x = if hit[0] < half_x { 4.0f32 } else { -4.0f32 };
        let off_z = if hit[2] < half_z { 4.0f32 } else { -4.0f32 };
        let mut p = [(off_x + hit[0]) * 0.0625f32, (off_z + hit[2]) * 0.0625f32];
        let neg_x = dir[0] < 0.0;
        let dir_z = dir[2];
        let neg_z = dir_z < 0.0;
        let abs_z = dir_z.abs();
        let abs_x = dir[0].abs();
        let terrain = self.terrain.clone().expect("+0x40 terrain");
        let water = if with_water { self.water.clone() } else { None };
        let step = if abs_x > abs_z {
            [1.0f32, abs_z / abs_x]
        } else {
            [if 0.0f32 == dir_z { 0.0 } else { abs_x / abs_z }, 1.0]
        };
        let step_x = if neg_x { -step[0] } else { step[0] };
        let step_z = if neg_z { -step[1] } else { step[1] };
        let height = |i: i64| -> f32 {
            let a = terrain.vertex_altitude(i);
            match &water {
                Some(w) => {
                    let d = w.water_depth(i);
                    f32::midpoint(d.abs(), d) + a
                }
                None => a,
            }
        };
        let mut found = None;
        'outer: for _ in 0..pick_step_limit(cx, cz) {
            let cell_x = cvtt_i32(p[0]);
            if cell_x < 0 {
                return false;
            }
            let mut cell_z = cvtt_i32(p[1]);
            if cell_z < 0 || cx <= cell_x.cast_unsigned() || cz <= cell_z.cast_unsigned() {
                return false;
            }
            let (mut edge_x, mut edge_z);
            let mut cand = [[0f32; 2]; 2];
            if abs_z > abs_x {
                edge_x = (cell_x - 1).to_f32_lossy();
                edge_z = cell_z.to_f32_lossy();
                cand[0] = [cell_x.to_f32_lossy(), edge_z];
                cand[1][0] = (cell_x + 1).to_f32_lossy();
            } else {
                edge_x = cell_x.to_f32_lossy();
                edge_z = (cell_z - 1).to_f32_lossy();
                cand[0] = [edge_x, cell_z.to_f32_lossy()];
                cand[1][0] = edge_x;
                cell_z += 1;
            }
            p = [p[0] + step_x, p[1] + step_z];
            cand[1][1] = cell_z.to_f32_lossy();
            let mut k = 0usize;
            loop {
                let frac_x = cvtt_i32(edge_x);
                let frac_z = cvtt_i32(edge_z);
                if (frac_z | frac_x) >= 0 {
                    let step_count = (frac_x + 1).cast_unsigned();
                    let hit_dist = (frac_z + 1).cast_unsigned();
                    if step_count < vx && hit_dist < vz {
                        let x0 = frac_x.to_f32_lossy() * 16.0f32;
                        let z0 = frac_z.to_f32_lossy() * 16.0f32;
                        let z1 = hit_dist.cast_signed().to_f32_lossy() * 16.0f32;
                        let x1 = step_count.cast_signed().to_f32_lossy() * 16.0f32;
                        let i0 = i64::from(
                            vx.wrapping_mul(frac_z.cast_unsigned()).wrapping_add(frac_x.cast_unsigned()).cast_signed(),
                        );
                        let i1 = i64::from(
                            vx.wrapping_mul(frac_z.cast_unsigned())
                                .wrapping_add(frac_x.cast_unsigned())
                                .wrapping_add(vx),
                        );
                        let i2 = i64::from(
                            vx.wrapping_add(
                                vx.wrapping_mul(frac_z.cast_unsigned()).wrapping_add(frac_x.cast_unsigned()),
                            )
                            .wrapping_add(1),
                        );
                        let i3 = i64::from(
                            vx.wrapping_mul(frac_z.cast_unsigned())
                                .wrapping_add(frac_x.cast_unsigned())
                                .wrapping_add(1)
                                .cast_signed(),
                        );
                        let l120 = [x0, height(i0), z0];
                        let l108 = [x0, height(i1), z1];
                        let l96 = [x1, height(i2), z1];
                        let l84 = [x1, height(i3), z0];
                        let alt = (terrain.vertex_flags(i0) >> 8) as u8 & 0x30 != 0;
                        let (a, b) = if alt {
                            ((&l120, &l108, &l84), (&l84, &l108, &l96))
                        } else {
                            ((&l120, &l108, &l96), (&l120, &l96, &l84))
                        };
                        if GeometryUtilities::ray_intersects_triangle(origin, dir, a.0, a.1, a.2, out.as_deref_mut())
                            || GeometryUtilities::ray_intersects_triangle(
                                origin,
                                dir,
                                b.0,
                                b.1,
                                b.2,
                                out.as_deref_mut(),
                            )
                        {
                            found = Some((frac_x, frac_z));
                            break 'outer;
                        }
                    }
                }
                if k > 1 {
                    continue 'outer;
                }
                edge_x = cand[k][0];
                edge_z = cand[k][1];
                k += 1;
            }
        }
        let Some((x, y)) = found else { return false };
        if !self.auto_cell_cursor_update {
            return true;
        }
        if let Some(a) = &self.selected_area {
            a.borrow_mut().mark_selected_cells(&[GridPoint { x, y }], 2, true);
        }
        true
    }

    /// Sets the internal flag to 1. If the stream has no error, reads a u16 version (only 1 is valid) and the display-grid flag (a nonzero byte is true). Returns true if the stream has no error.
    pub fn read(&mut self, stream: &dyn IStream) -> bool {
        self.display_grid_read = true;
        if !stream.get_error() {
            let mut version = 0u16;
            stream.get_uint16(&mut version);
            if version != 1 {
                return false;
            }
            let mut b = 0u8;
            stream.get_uint8(&mut b);
            with_view_statics(|s| s.display_grid = b != 0);
        }
        !stream.get_error()
    }

    /// Passes the culling values (two scalar fields and the draw-column start and end arrays) to the closure. The arrays stay in thread-local storage and are only lent out for the call.
    pub fn get_culling_info<R>(&self, f: impl FnOnce(i32, i32, &[i32], &[i32]) -> R) -> R {
        let (a, b) = (self.draw_rows.row_start, self.draw_rows.row_end);
        with_view_statics(|s| f(a, b, &s.geom.draw.col_start, &s.geom.draw.col_end))
    }

    /// Swaps the automatic cell cursor update flag and returns the previous value.
    pub fn set_automatic_cell_cursor_update_status(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.auto_cell_cursor_update, on)
    }
}

// Drawing of the terrain and water mesh. Draw calls go through `TerrainRenderContext`, because the av_scene3d draw context is not a dependency of this crate. Pointers to the statics become `TerrainVerts`/`TerrainIndices` (which array and from which element), which the adapter resolves. No lock is held during the calls.

/// O ponteiro de vértices que o original passa ao `DrawContext`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerrainVerts {
    /// &sPoints[i] (formato 11).
    Points(usize),
    /// &sWaterPoints[i] (formato 11).
    WaterPoints(usize),
    /// &sLevelCellQuads[linha][quad] (formato 11, 4 vértices por quad).
    LevelCellQuads { row: usize, quad: usize },
    /// The local quad (`l184`, 4 vertices) of `DrawMixedMeshSubset`*; the content goes through
    /// `set_local_quad` before each draw (the original writes into the buffer already pointed to).
    LocalQuad,
    /// Border points indexed by side and layer, in vertex format 10 (used for side cliffs).
    BorderPoints { side: usize, layer: usize },
    /// Water box points for each border side, in vertex format 1.
    WaterBoxPoints(usize),
    /// The local triangles used when drawing plumbing info (up to six format-1 vertices held on the stack). `set_colored_verts` writes them before each draw.
    Colored,
}

thread_local! {
    /// DrawPlumbingInfo's `l248` (6 vertices of format 1).
    static COLORED_VERTS: Cell<[WaterBoxPoint; 6]> =
        const { Cell::new([WaterBoxPoint { x: 0.0, y: 0.0, z: 0.0, color: [0; 4] }; 6]) };
    /// Highlight colors for plumbing. They start at the default palette on first use, and afterwards hold whatever the plumbing tuning-data load leaves in them.
    static HIGHLIGHT_COLORS: Cell<[u32; 4]> = const { Cell::new(PLUMBING_HIGHLIGHT_COLORS) };
}

/// Initial plumbing highlight colors (four 32-bit values).
pub const PLUMBING_HIGHLIGHT_COLORS: [u32; 4] = [0x6600_2fb6, 0x66ff_ffa7, 0x66ff_837d, 0x6674_77b6];
/// Highlight color table indexed by `[building found][watered]`.
pub const PLUMBING_HIGHLIGHT_COLOR_TABLE: [[i32; 2]; 2] = [[3, 2], [0, 1]];
/// Corner indices of a cell's two triangles, for an unflipped cell.
pub const PLUMBING_TRIANGLES: [usize; 6] = [0, 1, 2, 0, 2, 3];
/// Corner indices of a cell's two triangles, for a flipped cell.
pub const PLUMBING_FLIPPED_TRIANGLES: [usize; 6] = [0, 1, 3, 1, 2, 3];
/// Occupant type code that marks a building in a cell, as searched for by the plumbing draw.
const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;

/// Writes what [`TerrainVerts::Colored`] points to.
pub fn set_colored_verts(v: &[WaterBoxPoint; 6]) {
    COLORED_VERTS.with(|q| q.set(*v));
}

/// What [`TerrainVerts::Colored`] points to now.
pub fn colored_verts() -> [WaterBoxPoint; 6] {
    COLORED_VERTS.with(Cell::get)
}

/// O ponteiro de índices que o original passa ao `DrawContext::SetIndexBuffer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerrainIndices {
    /// &sAllTriangleIndices[i].
    AllTriangles(usize),
    /// sTriangleIndices.
    Triangles,
    /// Flipped triangle indices used for terrain quads.
    FlippedTriangles,
    /// sTriQuadIndices / sFlippedTriQuadIndices.
    TriQuad,
    FlippedTriQuad,
    /// The edge walls along Z of a terrain that is not square ([`TerrainIndexLists::z_side_triangle_indices`]).
    ZSideTriangles,
}

/// What these functions call on the `DrawContext` (R-O0-01). The default of each method is the panic:
/// whoever implements the seam completes it.
pub trait TerrainRenderContext: TerrainDrawContext {
    /// `DrawContext::SetVertexBuffer(eGDVertexFormat`, unsigned, void const*).
    fn set_vertex_buffer(&self, format: i32, count: u32, verts: TerrainVerts);
    /// O conteúdo de `TerrainVerts::LocalQuad` no momento do desenho seguinte.
    fn set_local_quad(&self, quad: &[ViewPoint; 4]);
    /// Sets the index buffer with `count` indices.
    fn set_index_buffer(&self, count: u32, indices: TerrainIndices);
    /// `DrawContext::DrawPrimsIndexed(eGDPrimType`, int, int).
    fn draw_prims_indexed(&self, prim: i32, first: i32, count: i32);
    /// `DrawContext::DrawPrims(eGDPrimType`, eGDVertexFormat, unsigned, void const*).
    fn draw_prims(&self, prim: i32, format: i32, count: u32, verts: TerrainVerts);
    /// `DrawContext::SetTexture(int`, int) com a textura da água sWaterSurfaceTexture[sCurZoom].
    fn set_water_surface_texture(&self, zoom: i32, stage: i32);
    /// Turns blending on or off.
    fn enable_blend_state_flag(&self, on: bool);
    /// Turns depth-mask writing on or off (used when drawing plumbing info).
    fn enable_depth_mask_flag(&self, on: bool);
    /// Sets the source and destination blend factors.
    fn set_blend_func(&self, src: i32, dst: i32);
    /// Sets the texture environment mode for a stage.
    fn set_tex_env_mode(&self, mode: i32, stage: i32);
    /// Turns face culling on or off (used when drawing the water box).
    fn enable_cull_face_flag(&self, on: bool);
    /// `DrawContext::SetDepthFunc(int)`.
    fn set_depth_func(&self, func: i32);
    /// `DrawContext::EnableTextureStateFlag(bool`, int).
    fn enable_texture_state_flag(&self, on: bool, stage: i32);
    /// `DrawContext::SetTexFiltering(eGDTextureParam`, eGDTextureParam, int).
    fn set_tex_filtering(&self, min: i32, mag: i32, stage: i32);
    /// `DrawContext::SetTexWrapModes(eGDTextureParam`, eGDTextureParam, int).
    fn set_tex_wrap_modes(&self, s: i32, t: i32, stage: i32);
    /// The render-terrain flag, read from the render properties.
    fn render_terrain_flag(&self) -> bool;
    /// Graphics driver reached through the vertex buffer extension.
    fn driver(&self) -> Rc<dyn Object>;
    /// The current depth offset, read directly.
    fn depth_offset(&self) -> i32;
    /// R-O1-07b: `DrawContext::SetDepthOffset(int)`.
    fn set_depth_offset(&self, v: i32);
    /// R-O1-07b: `DrawContext::SetRenderState(PackedRenderStateBits` const&).
    fn set_render_state(&self, rs: &crate::terrain_selection_view::PackedRenderState);
    /// R-O1-07b: `DrawContext::ResetModelViewTransform()`.
    fn reset_model_view_transform(&self);
    /// The byte is not zero during the water pass; Update chooses the layers by it.
    fn water_pass(&self) -> bool;
    /// A bool of the render properties; `DrawGrid` reads index 28, and the overlay passes 9, 10, 11
    /// and 28.
    fn render_property_bool(&self, index: u32) -> bool;
    /// Turns vertex colour and vertex alpha on or off on the graphics driver.
    fn enable_vertex_colors(&self, color: bool, alpha: bool);
    /// Sets the 4x4 texture transform for the given texture stage.
    fn set_tex_transform4(&self, m: &Matrix4, stage: i32);
    /// Clears the texture transform for the given texture stage.
    fn clear_tex_transform(&self, stage: i32);
    /// Returns the current model-view matrix as 16 floats, row by row.
    fn get_model_view_matrix(&self) -> Matrix4;
    /// Reads the global lighting manager, which is not a member of the draw context.
    /// No null check is performed.
    fn lighting_manager(&self) -> Rc<dyn LightingManagerInterface> {
        ctx().lighting_manager()
    }
}

/// The terrain of the drawing functions.
pub trait TerrainRenderTerrain: TerrainViewTerrain {
    /// The 36 bytes of the vertex `vertex`: RGB colors at bytes 16 and 19, and the layers (texture
    /// as u16, alpha) starting at byte 22 with a stride of 4 per layer.
    fn vertex_record(&self, vertex: i64) -> [u8; 36];
    /// Reports whether the triangulation is flipped for the given x and z coordinates.
    fn is_triangulation_flipped(&self, x: u32, z: u32) -> bool;
    /// Returns the terrain type identifier.
    fn terrain_type(&self) -> i32;
    /// Returns whether the water surface is displayed.
    fn water_surface_display_state(&self) -> bool;
    /// The minimum height of the terrain map (a float).
    fn min_height(&self) -> f32;
    /// The maximum height of the terrain map (a float).
    fn max_height(&self) -> f32;
    /// Reports whether the whole cell at the given x and z is hidden.
    fn is_whole_cell_hidden(&self, x: u32, z: u32) -> bool;
    /// Number of cells along the X axis.
    fn cell_count_x(&self) -> u32;
    /// Number of cells along the Z axis.
    fn cell_count_z(&self) -> u32;
    /// Returns the same terrain object viewed as the `TerrainInterface` interface.
    fn as_terrain(&self) -> Rc<dyn TerrainInterface>;
    /// Reads the shared plumbing-info display flag directly, as the water-layer drawing and update paths do.
    fn display_plumbing_info(&self) -> bool {
        crate::terrain::sb_display_plumbing_info()
    }
    /// This exists only in Avenue: writes the colour bytes `colours` of each vertex of `rect` ([`Self::vertex_record`])
    /// into the first three colour bytes of its point. A terrain that can read its vertices in bulk overrides this;
    /// the result must be byte for byte the vertex-by-vertex one.
    fn fill_vertex_colours(&self, colours: VertexColours, rect: &PointRect, points: &mut [ViewPoint]) {
        fill_vertex_colours_per_vertex(self, colours, rect, points);
    }
}

// ---------------------------------------------------------------------------------------------
// M-avenue-02: os seams acima sobre as classes reais (DrawContext do av_scene3d e Terrain).
// ---------------------------------------------------------------------------------------------

thread_local! {
    /// The local quad `l184` of DrawMixedMeshSubset* (4 vertices on the original's stack): the
    /// SetVertexBuffer points here and `set_local_quad` writes before each draw.
    static LOCAL_QUAD: Cell<[ViewPoint; 4]> = const { Cell::new([ViewPoint { x: 0.0, y: 0.0, z: 0.0, color: [0; 4], u: 0.0, v: 0.0, scale_x: 0, scale_y: 0 }; 4]) };
}

/// The pointer that the original passes to the `DrawContext` for `verts`. The static vectors are not
/// reallocated between the `SetVertexBuffer` and the draw (as in the original, which keeps the pointer).
fn terrain_verts_ptr(verts: TerrainVerts) -> *const u8 {
    match verts {
        TerrainVerts::Points(i) => lock_points(&POINTS)[i..].as_ptr().cast::<u8>(),
        TerrainVerts::WaterPoints(i) => lock_points(&WATER_POINTS)[i..].as_ptr().cast::<u8>(),
        TerrainVerts::LevelCellQuads { row, quad } => with_view_statics(|s| {
            s.geom.level_cell_quads.as_ref().expect("sLevelCellQuads")[row][quad..].as_ptr().cast::<u8>()
        }),
        TerrainVerts::LocalQuad => LOCAL_QUAD.with(|q| q.as_ptr().cast_const().cast::<u8>()),
        TerrainVerts::BorderPoints { side, layer } => {
            with_view_statics(|s| s.geom.border_points[side][layer].as_ptr().cast::<u8>())
        }
        TerrainVerts::WaterBoxPoints(i) => with_view_statics(|s| s.geom.water_box_points[i].as_ptr().cast::<u8>()),
        TerrainVerts::Colored => COLORED_VERTS.with(|q| q.as_ptr().cast_const().cast::<u8>()),
    }
}

/// O ponteiro de índices que o original passa ao `DrawContext::SetIndexBuffer`.
fn terrain_indices_ptr(idx: TerrainIndices) -> *const u16 {
    with_view_statics(|s| match idx {
        TerrainIndices::AllTriangles(i) => s.geom.indices.all_triangle_indices[i..].as_ptr(),
        TerrainIndices::Triangles => s.geom.indices.triangle_indices.as_ptr(),
        TerrainIndices::FlippedTriangles => s.geom.indices.flipped_triangle_indices.as_ptr(),
        TerrainIndices::TriQuad => s.tri_quad_indices.as_ptr(),
        TerrainIndices::FlippedTriQuad => s.flipped_tri_quad_indices.as_ptr(),
        TerrainIndices::ZSideTriangles => s.geom.indices.z_side_triangle_indices.as_ptr(),
    })
}

/// The view utilities of the context (from the render context) as the game's interface. The
/// original reads its fields without a null check.
fn with_dc_view_utilities<R>(
    dc: &::av_scene3d::draw_context::DrawContext,
    f: impl FnOnce(&dyn av_iface::ViewUtilitiesInterface) -> R,
) -> R {
    let vu = dc.view_utilities.borrow();
    let vu = vu.as_ref().expect("SC4DrawContext +0x28 (SC4ViewUtilities)");
    f(vu.view_utilities().expect("SC4DrawContext +0x28 is the cSC43DRender's SC4ViewUtilities"))
}

/// The texture `frame` of the TextureBindingRef (`(*binding)[frame]`). The original does not
/// check for null.
fn binding_texture(b: Option<&Rc<TextureBindingRef>>, frame: u32) -> i32 {
    let b = b.expect("cS3DTextureBinding null");
    b.texture(frame as usize).cast_signed()
}

impl TerrainDrawContext for ::av_scene3d::draw_context::DrawContext {
    /// The zoom level, from the draw context's view parameters.
    fn zoom(&self) -> i32 {
        self.view_params.get()[4].cast_signed()
    }
    /// The rotation, from the draw context's view parameters.
    fn rotation(&self) -> i32 {
        self.view_params.get()[5].cast_signed()
    }
    /// The draw frustum, from the view utilities' draw frustum box.
    fn draw_frustum(&self) -> TerrainFrustum {
        with_dc_view_utilities(self, |v| {
            let (min, max) = v.draw_frustum_box();
            TerrainFrustum::of(min[2], max[2], v.draw_frustum_edges())
        })
    }
    /// The view frustum, from the view utilities' view frustum box.
    fn view_frustum(&self) -> TerrainFrustum {
        with_dc_view_utilities(self, |v| {
            let (min, max) = v.view_frustum_box();
            TerrainFrustum::of(min[2], max[2], v.view_frustum_edges())
        })
    }
    /// Writes the visible edge values into the two output parameters.
    fn visible_edges(&self, edge1: &mut i32, edge2: &mut i32) {
        (*edge1, *edge2) = with_dc_view_utilities(self, av_api::ViewUtilitiesInterface::visible_edges);
    }
    /// Binds the frame `(*binding)[frame]` of the terrain texture binding to the given stage.
    fn set_terrain_texture(&self, binding: Option<&Rc<TextureBindingRef>>, frame: u32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_texture(self, binding_texture(binding, frame), stage);
    }
}

impl TerrainRenderContext for ::av_scene3d::draw_context::DrawContext {
    /// Sets the vertex buffer for the given vertex format and vertex count.
    fn set_vertex_buffer(&self, format: i32, count: u32, verts: TerrainVerts) {
        // SAFETY: the statics are not reallocated until the draw that reads the pointer.
        unsafe {
            ::av_scene3d::draw_context::DrawContext::set_vertex_buffer(
                self,
                format.cast_unsigned(),
                count,
                terrain_verts_ptr(verts),
            );
        }
    }
    fn set_local_quad(&self, quad: &[ViewPoint; 4]) {
        LOCAL_QUAD.with(|q| q.set(*quad));
    }
    /// Sets the index buffer from the given indices, count entries.
    fn set_index_buffer(&self, count: u32, indices: TerrainIndices) {
        // SAFETY: the index vectors are not reallocated until the indexed draws.
        unsafe { ::av_scene3d::draw_context::DrawContext::set_index_buffer(self, count, terrain_indices_ptr(indices)) }
    }
    /// Draws indexed primitives of the given type, starting at `first`, for `count` entries.
    fn draw_prims_indexed(&self, prim: i32, first: i32, count: i32) {
        // SAFETY: the previous SetIndexBuffer points to a static vector with the indices.
        unsafe { self.draw_prims_indexed_range(prim.cast_unsigned(), first, count) }
    }
    /// Draws primitives of the given type and vertex format directly from the vertex array.
    fn draw_prims(&self, prim: i32, format: i32, count: u32, verts: TerrainVerts) {
        // SAFETY: the pointer points to `count` vertices of the format.
        unsafe { self.draw_prims_buffer(prim.cast_unsigned(), format.cast_unsigned(), count, terrain_verts_ptr(verts)) }
    }
    /// Binds the water surface texture for the given zoom level, `sWaterSurfaceTexture[zoom]`, to the stage.
    fn set_water_surface_texture(&self, zoom: i32, stage: i32) {
        let index = water_surface_zoom_index(zoom);
        let b = with_view_statics(|s| s.water_surface_texture[index].clone());
        ::av_scene3d::draw_context::DrawContext::set_texture(self, binding_texture(b.as_ref(), 0), stage);
    }
    /// Enables or disables blending.
    fn enable_blend_state_flag(&self, on: bool) {
        ::av_scene3d::draw_context::DrawContext::enable_blend_state_flag(self, on);
    }
    /// Enables or disables writing to the depth buffer.
    fn enable_depth_mask_flag(&self, on: bool) {
        ::av_scene3d::draw_context::DrawContext::enable_depth_mask_flag(self, on);
    }
    /// Sets the source and destination blend factors.
    fn set_blend_func(&self, src: i32, dst: i32) {
        ::av_scene3d::draw_context::DrawContext::set_blend_func(self, src, dst);
    }
    /// Sets the texture environment mode for the given stage.
    fn set_tex_env_mode(&self, mode: i32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_tex_env_mode(self, mode, stage);
    }
    /// Enables or disables face culling.
    fn enable_cull_face_flag(&self, on: bool) {
        ::av_scene3d::draw_context::DrawContext::enable_cull_face_flag(self, on);
    }
    /// Sets the depth comparison function.
    fn set_depth_func(&self, func: i32) {
        ::av_scene3d::draw_context::DrawContext::set_depth_func(self, func);
    }
    /// Enables or disables texturing for the given stage.
    fn enable_texture_state_flag(&self, on: bool, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::enable_texture_state_flag(self, on, stage);
    }
    /// Sets the minification and magnification filters for the given stage.
    fn set_tex_filtering(&self, min: i32, mag: i32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_tex_filtering(self, min, mag, stage);
    }
    /// Sets the texture wrap modes for the S and T axes of the given stage.
    fn set_tex_wrap_modes(&self, s: i32, t: i32, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_tex_wrap_modes(self, s, t, stage);
    }
    /// The render-terrain flag: bool 15 (kRenderTerrain) of the render properties.
    fn render_terrain_flag(&self) -> bool {
        self.render_properties.borrow().clone().expect("SC4DrawContext +0x50").bool_value(15)
    }
    /// The driver, a GDriverInterface.
    fn driver(&self) -> Rc<dyn Object> {
        self.driver.borrow().clone().expect("SC4DrawContext +0x40 (driver)")
    }
    fn depth_offset(&self) -> i32 {
        self.depth_offset.get()
    }
    /// Sets the depth offset.
    fn set_depth_offset(&self, v: i32) {
        ::av_scene3d::draw_context::DrawContext::set_depth_offset(self, v);
    }
    /// Applies the given packed render state.
    fn set_render_state(&self, rs: &crate::terrain_selection_view::PackedRenderState) {
        let s = ::av_scene3d::packed_render_state::PackedRenderStateBits { state: rs.state, mask: rs.mask };
        ::av_scene3d::draw_context::DrawContext::set_render_state(self, &s);
    }
    /// Resets the model-view transform.
    fn reset_model_view_transform(&self) {
        ::av_scene3d::draw_context::DrawContext::reset_model_view_transform(self);
    }
    /// Returns true when the field is non-zero.
    fn water_pass(&self) -> bool {
        self.draw_phase.get() != 0
    }
    /// Returns the boolean render property at the given index.
    fn render_property_bool(&self, index: u32) -> bool {
        let rp = self.render_properties.borrow().clone().expect("SC4DrawContext +0x50");
        rp.bool_value(index)
    }
    /// Calls `EnableVertexColors` on the driver. The driver `Rc` is cloned out of the cell before the
    /// call.
    fn enable_vertex_colors(&self, color: bool, alpha: bool) {
        let d = self.driver.borrow().clone().expect("SC4DrawContext +0x40 (driver)");
        d.enable_vertex_colors(color, alpha);
    }
    /// Sets the 4x4 texture transform for the given texture stage.
    fn set_tex_transform4(&self, m: &Matrix4, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::set_tex_transform4(self, m, stage);
    }
    /// Clears the texture transform for the given texture stage.
    fn clear_tex_transform(&self, stage: i32) {
        ::av_scene3d::draw_context::DrawContext::clear_tex_transform(self, stage);
    }
    /// Returns the current model-view matrix as 16 floats, row by row.
    fn get_model_view_matrix(&self) -> Matrix4 {
        let mut f = [0.0f32; 16];
        ::av_scene3d::draw_context::DrawContext::get_model_view_matrix(self, &mut f);
        Matrix4 { m: std::array::from_fn(|r| std::array::from_fn(|c| f[r * 4 + c])) }
    }
}

impl TerrainViewTerrain for crate::terrain::Terrain {
    /// The u16 texture value of the vertex at the given layer.
    fn vertex_texture(&self, vertex: i64, layer: usize) -> u16 {
        self.vertices.borrow()[vertex.wrap::<usize>()].land[layer][0]
    }
    /// Applies lighting to the given rectangle, using the global lighting manager.
    fn do_lighting(&self, rect: &GridRect<i32>) {
        let lm = ctx().lighting_manager();
        self.do_lighting_with(&*lm, rect);
    }
    /// Returns the sea level.
    fn sea_level(&self) -> f32 {
        self.get_sea_level()
    }
    /// The altitude (a float) of the vertex.
    fn vertex_altitude(&self, vertex: i64) -> f32 {
        self.vertices.borrow()[vertex.wrap::<usize>()].altitude
    }
    /// The u16 flags of the vertex.
    fn vertex_flags(&self, vertex: i64) -> u16 {
        self.vertices.borrow()[vertex.wrap::<usize>()].flags
    }
    /// The alpha byte of the vertex at the given layer.
    fn vertex_texture_alpha(&self, vertex: i64, layer: usize) -> u8 {
        self.vertices.borrow()[vertex.wrap::<usize>()].land[layer][1].trunc::<u8>()
    }
    /// Writes the u16 flags of the vertex.
    fn set_vertex_flags(&self, vertex: i64, flags: u16) {
        self.vertices.borrow_mut()[vertex.wrap::<usize>()].flags = flags;
    }
    fn redisplay_terrain(&self, a: bool, b: bool, rect: &GridRect<i32>, flags: u32) {
        self.redisplay_terrain_rect(a, b, rect, flags);
    }
    /// A render-only terrain lights with the view's lighting manager; the open city's with the game's.
    fn do_lighting_using(&self, lighting: &dyn LightingManagerInterface, rect: &GridRect<i32>) {
        if self.render_only.get() {
            self.do_lighting_with(lighting, rect);
        } else {
            TerrainViewTerrain::do_lighting(self, rect);
        }
    }
    fn light_seam_if_due(&self) {
        if self.seam_colours_due() {
            crate::terrain::Terrain::light_seam_if_due(self, &*ctx().lighting_manager());
        }
    }
    /// The vertices are borrowed once for the whole run ([`crate::ste_terrain::Terrain::fill_texture_alpha_with`]).
    fn fill_texture_alpha(&self, texture: u32, first: usize, out: &mut [ViewPoint]) {
        self.fill_texture_alpha_with(fill_threads(out.len()), texture, first, out);
    }
}

impl TerrainRenderTerrain for crate::terrain::Terrain {
    /// The 36 bytes of the vertex record, with the seamless colour of an edge vertex while the region horizon is
    /// drawn ([`crate::ste_terrain::Terrain::drawn_seam_colour`]).
    fn vertex_record(&self, vertex: i64) -> [u8; 36] {
        let i = vertex.wrap::<usize>();
        let mut record = self.vertices.borrow()[i].to_bytes();
        if let Some(colour) = self.drawn_seam_colour(i) {
            record[0x10..0x10 + colour.len()].copy_from_slice(&colour);
        }
        record
    }
    fn is_triangulation_flipped(&self, x: u32, z: u32) -> bool {
        crate::terrain::Terrain::is_triangulation_flipped(self, x, z)
    }
    fn terrain_type(&self) -> i32 {
        crate::terrain::Terrain::terrain_type(self)
    }
    fn water_surface_display_state(&self) -> bool {
        self.get_water_surface_display_state()
    }
    fn min_height(&self) -> f32 {
        crate::terrain::Terrain::min_height(self)
    }
    fn max_height(&self) -> f32 {
        crate::terrain::Terrain::max_height(self)
    }
    fn is_whole_cell_hidden(&self, x: u32, z: u32) -> bool {
        crate::terrain::Terrain::is_whole_cell_hidden(self, x, z)
    }
    fn cell_count_x(&self) -> u32 {
        crate::terrain::Terrain::cell_count_x(self)
    }
    fn cell_count_z(&self) -> u32 {
        crate::terrain::Terrain::cell_count_z(self)
    }
    /// The terrain as the terrain interface. Unlike the original game, the port's terrain does not implement the
    /// trait `TerrainInterface`; the same object as `SL::spTerrain` (`city->GetTerrain()`) is returned in its place.
    /// A render-only terrain (a neighbouring city of the region) is not the city's and returns itself.
    fn as_terrain(&self) -> Rc<dyn TerrainInterface> {
        if self.render_only.get() {
            return self.me.borrow().upgrade().expect("a render-only terrain lives in an Rc")
                as Rc<dyn TerrainInterface>;
        }
        ctx().terrain()
    }
    /// The shared plumbing-info flag, which shows the open city's pipes: never on a render-only terrain.
    fn display_plumbing_info(&self) -> bool {
        !self.render_only.get() && crate::terrain::sb_display_plumbing_info()
    }
    /// The vertices and the seamless edge colours are borrowed once for the whole rectangle, and a large rectangle is
    /// split by rows across the job pool ([`crate::ste_terrain::Terrain::fill_vertex_colours_with`]).
    fn fill_vertex_colours(&self, colours: VertexColours, rect: &PointRect, points: &mut [ViewPoint]) {
        self.fill_vertex_colours_with(fill_threads(rect.len()), colours, rect, points);
    }
}

/// The 32 bytes of each vertex, laid out as the vertex buffer reads them.
fn points_bytes(pts: &[ViewPoint]) -> Rc<[u8]> {
    let mut v = Vec::with_capacity(pts.len() * 32);
    for p in pts {
        for f in [p.x, p.y, p.z] {
            v.extend_from_slice(&f.to_le_bytes());
        }
        v.extend_from_slice(&p.color);
        for f in [p.u, p.v] {
            v.extend_from_slice(&f.to_le_bytes());
        }
        v.extend_from_slice(&p.scale_x.to_le_bytes());
        v.extend_from_slice(&p.scale_y.to_le_bytes());
    }
    v.into()
}

impl TerrainView3D {
    fn render_terrain(&self) -> Rc<dyn TerrainRenderTerrain> {
        self.terrain_render.clone().expect("+0x40 terrain")
    }

    /// Common body of the draw-frustum and view-frustum subset drawing. `rows` is the pair of row bounds:
    /// the draw pair in the drawing one and the view pair in the view one. `level_stride` is the vertex
    /// count in X in the drawing one and the cell count in X plus 1 in the view one, as the original reads.
    fn draw_terrain_mesh_subset(dc: &dyn TerrainRenderContext, rect: [i32; 4], rows: (i32, i32), view: bool) {
        let (vx, vz, cx, nti) = with_view_statics(|s| {
            (
                s.geom.size.vertex_count_x.cast_signed(),
                s.geom.size.vertex_count_z.cast_signed(),
                s.geom.size.cell_count_x.cast_signed(),
                s.geom.indices.num_triangle_indices_per_row,
            )
        });
        let y1 = rect[1].max(0);
        let y2 = if vz > rect[3] { rect[3] } else { vz };
        let x2 = if vx > rect[2] { rect[2] } else { vx };
        let mut row = if y1 < rows.0 { rows.0 } else { y1 };
        let last = (if rows.1 < y2 { rows.1 } else { y2 }) - 1;
        let x1 = rect[0].max(0);
        while row < last {
            let r = row.wrap::<usize>();
            if let Some((col_start, col_end)) = terrain_row_columns(view, r) {
                let c0 = if col_start < x1 { x1 } else { col_start };
                let c1 = if col_end > x2 { x2 } else { col_end };
                if c1 > c0 {
                    dc.set_vertex_buffer(
                        11,
                        (vx << 1).cast_unsigned(),
                        TerrainVerts::Points(vx.wrapping_mul(row).cast_unsigned() as usize),
                    );
                    dc.set_index_buffer(
                        nti,
                        TerrainIndices::AllTriangles(nti.wrapping_mul(row.cast_unsigned()) as usize),
                    );
                    let n = ((c1 - c0) << 1) - 2;
                    if n > 0 {
                        dc.draw_prims_indexed(0, (c0 << 1) * 3, n * 3);
                    }
                    let stride = if view { cx + 1 } else { vx };
                    let (first, end) = with_view_statics(|s| {
                        let ix = &s.geom.indices.all_level_cell_indices;
                        (ix[(c0 + stride * row).wrap::<usize>()], ix[(c1 + stride * row - 1).wrap::<usize>()])
                    });
                    if end > first {
                        let count = ((i32::from(end) - i32::from(first)) << 2).cast_unsigned();
                        dc.draw_prims(6, 11, count, TerrainVerts::LevelCellQuads { row: r, quad: first as usize });
                    }
                }
            }
            row += 1;
        }
    }

    /// `rect` is (x1, y1, x2, y2).
    pub fn draw_terrain_mesh_subset_in_draw_frustum(&self, rect: [i32; 4], dc: &dyn TerrainRenderContext) {
        Self::draw_terrain_mesh_subset(dc, rect, (self.draw_rows.terrain_start, self.draw_rows.terrain_end), false);
    }

    /// Uses the view-frustum rows rather than the terrain rows, and the cell count X + 1 in the indices of the leveled cell.
    pub fn draw_terrain_mesh_subset_in_view_frustum(&self, rect: [i32; 4], dc: &dyn TerrainRenderContext) {
        Self::draw_terrain_mesh_subset(dc, rect, (self.view_rows.row_start, self.view_rows.row_end), true);
    }

    /// Corpo comum de DrawMixedMeshSubsetIn{Draw,View}Frustum.
    fn draw_mixed_mesh_subset(&self, rect: &[i32; 4], dc: &dyn TerrainRenderContext, rows: (i32, i32), view: bool) {
        let terrain = self.render_terrain();
        // Faithful to the original: the view variant tests the terrain and water in-view frustum
        // checks,
        // but clips the columns by the draw frustum's start and end columns.
        let (vx, vz, cols) = with_view_statics(|s| {
            let mut c = if view { s.geom.view.clone() } else { s.geom.draw.clone() };
            c.col_start = s.geom.draw.col_start.clone();
            c.col_end = s.geom.draw.col_end.clone();
            (s.geom.size.vertex_count_x, s.geom.size.vertex_count_z.cast_signed(), c)
        });
        let corner: [u32; 4] = [0, 1, vx, vx.wrapping_add(1)];
        let mut quad = [ViewPoint::default(); 4];
        dc.set_vertex_buffer(11, 4, TerrainVerts::LocalQuad);
        let y1 = if rect[1] > 0 { rect[1] } else { 0 };
        let y2 = if rect[3] < vz { rect[3] } else { vz };
        let mut row = if y1 < rows.0 { rows.0 } else { y1 };
        let last = (if rows.1 < y2 { rows.1 } else { y2 }) - 1;
        while row < last {
            let r = row.wrap::<usize>();
            if cols.draw_terrain[r] || cols.draw_terrain[r + 1] || cols.draw_water[r] || cols.draw_water[r + 1] {
                let mut col = if rect[0] < cols.col_start[r] { cols.col_start[r] } else { rect[0] };
                let end = if cols.col_end[r] < rect[2] { cols.col_end[r] } else { rect[2] };
                while col < end {
                    let base = vx.wrapping_mul(row.cast_unsigned()).wrapping_add(col.cast_unsigned());
                    {
                        let pts = lock_points(&POINTS);
                        let wpts = lock_points(&WATER_POINTS);
                        for k in 0..4 {
                            // Unlike the original game, with the draw column end equal to the vertex
                            // count in X, the corner column plus 1 of the last row falls one vertex
                            // past the end of the points list; the original then reads the heap that
                            // follows, while the port reads a zeroed point.
                            let i = corner[k].wrapping_add(base) as usize;
                            quad[k] = pts.get(i).copied().unwrap_or_default();
                            let wy = wpts.get(i).map_or(0.0, |w| w.y);
                            if wy > quad[k].y {
                                quad[k].y = wy;
                            }
                        }
                    }
                    let flipped = terrain.is_triangulation_flipped(col.cast_unsigned(), row.cast_unsigned());
                    dc.set_local_quad(&quad);
                    dc.set_index_buffer(
                        6,
                        if flipped { TerrainIndices::FlippedTriQuad } else { TerrainIndices::TriQuad },
                    );
                    dc.draw_prims_indexed(0, 0, 6);
                    col += 1;
                }
            }
            row += 1;
        }
    }

    /// Draws one quad per cell, with each corner's height the greater of terrain and water. The return value is unused.
    pub fn draw_mixed_mesh_subset_in_draw_frustum(&self, rect: &[i32; 4], dc: &dyn TerrainRenderContext) {
        self.draw_mixed_mesh_subset(rect, dc, (self.draw_rows.row_start, self.draw_rows.row_end), false);
    }

    /// Same as the draw-frustum variant, but uses the view-frustum rows and view-frustum draw flags. The columns still come from the draw-frustum column range.
    pub fn draw_mixed_mesh_subset_in_view_frustum(&self, rect: &[i32; 4], dc: &dyn TerrainRenderContext) {
        self.draw_mixed_mesh_subset(rect, dc, (self.view_rows.row_start, self.view_rows.row_end), true);
    }

    /// Works on the stored rows, without checking that the index count is greater than zero.
    pub fn draw_texture_less_terrain_surface(&self, dc: &dyn TerrainRenderContext) -> bool {
        let mut row = self.draw_rows.terrain_start;
        while row < self.draw_rows.terrain_last {
            let r = row.wrap::<usize>();
            let (draw, vx, nti, c0, c1) = with_view_statics(|s| {
                (
                    s.geom.draw.draw_terrain[r] || s.geom.draw.draw_terrain[r + 1],
                    s.geom.size.vertex_count_x,
                    s.geom.indices.num_triangle_indices_per_row,
                    s.geom.draw.col_start[r],
                    s.geom.draw.col_end[r],
                )
            });
            if draw {
                dc.set_vertex_buffer(11, vx << 1, TerrainVerts::Points(vx.wrapping_mul(row.cast_unsigned()) as usize));
                dc.set_index_buffer(nti, TerrainIndices::AllTriangles(nti.wrapping_mul(row.cast_unsigned()) as usize));
                dc.draw_prims_indexed(0, (c0 << 1) * 3, (((c1 - c0) * 3) << 1) - 6);
            }
            row += 1;
        }
        true
    }

    /// Draws texture by texture (via `GetNextTextureToDraw`). For each span, writes the texture's layer alpha into the alpha byte of `sPoints` in the span's two vertex rows, then draws the span's triangles. Tracks already-drawn textures in a set.
    pub fn draw_terrain_surface_rows(&self, dc: &dyn TerrainRenderContext, rows: &[i32]) {
        let terrain = self.terrain.clone().expect("+0x40 terrain");
        let mut infos: Vec<TRenderTexInfo> = Vec::new();
        let mut drawn = std::collections::BTreeSet::new();
        let mut index: i32 = 0;
        let mut tex: u32 = 0;
        loop {
            self.get_next_texture_to_draw(rows, &mut index, &drawn, &mut tex, &mut infos);
            if infos.is_empty() {
                break;
            }
            drawn.insert(tex);
            let binding = with_view_statics(|s| {
                s.terrain_texture_binding[s.geom.cur_zoom.wrap::<usize>()]
                    .get((tex & 0xffff_0fff) as usize)
                    .cloned()
                    .flatten()
            });
            dc.set_terrain_texture(binding.as_ref(), tex >> 12 & 0xf, 0);
            for info in &infos {
                let (vx, nti) = with_view_statics(|s| {
                    (s.geom.size.vertex_count_x.cast_signed(), s.geom.indices.num_triangle_indices_per_row)
                });
                let base = (info.row.cast_unsigned()).wrapping_mul(vx.cast_unsigned()).cast_signed();
                dc.set_vertex_buffer(
                    11,
                    (vx << 1).cast_unsigned(),
                    TerrainVerts::Points(base.cast_unsigned() as usize),
                );
                dc.set_index_buffer(
                    nti,
                    TerrainIndices::AllTriangles((info.row.cast_unsigned()).wrapping_mul(nti) as usize),
                );
                for span in &info.spans {
                    let (c0, c1) = (span.start, span.end);
                    write_span_alpha(&*terrain, &mut lock_points(&POINTS), tex, c0 + base, c1 + base, vx);
                    if c1 > c0 {
                        dc.draw_prims_indexed(0, (c0 << 1) * 3, ((c1 - c0) << 1) * 3);
                    }
                }
            }
        }
    }

    /// Draws the visible rows, redoing the spans of the dirty ones. `vbe` is true when a vertex buffer extension is present. The methods are static.
    pub fn draw_textured_terrain_surface(&self, dc: &dyn TerrainRenderContext, vbe: bool) -> bool {
        let mut rows: Vec<i32> = Vec::new();
        if vbe {
            crate::vert_buf_extn::create_buffer();
        }
        let mut row = self.draw_rows.terrain_start;
        while row < self.draw_rows.terrain_last {
            let r = row.wrap::<usize>();
            if with_view_statics(|s| s.geom.draw.draw_terrain[r] || s.geom.draw.draw_terrain[r + 1]) {
                let dirty = TEX_SPAN_INFO_DIRTY
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(r)
                    .copied()
                    .unwrap_or(false);
                if dirty {
                    self.compute_texture_spans_for_row(row);
                }
                rows.push(row);
            }
            row += 1;
        }
        if !rows.is_empty() {
            if vbe {
                self.draw_terrain_surface_rows_with_vert_buf_extension(dc, &rows);
            } else {
                self.draw_terrain_surface_rows(dc, &rows);
            }
        }
        if vbe {
            crate::vert_buf_extn::flush_buffer();
        }
        true
    }

    /// Copies the colour bytes `colours` of the terrain's vertices into the points of the draw rows and draw columns
    /// (the loops of `DrawTerrainSurface`), through the terrain's bulk fill.
    fn copy_vertex_colors(&self, terrain: &dyn TerrainRenderTerrain, colours: VertexColours) {
        let vx = with_view_statics(|s| s.geom.size.vertex_count_x);
        let rows = &self.draw_rows;
        // The draw rows and columns are clamped to the grid (`compute_draw_rects`), so none is negative.
        let (Ok(stride), Ok(r0), Ok(r1), Ok(c0), Ok(c1)) = (
            usize::try_from(vx),
            usize::try_from(rows.terrain_start),
            usize::try_from(rows.terrain_end),
            usize::try_from(rows.col_min),
            usize::try_from(rows.col_max),
        ) else {
            return;
        };
        if r0 >= r1 || c0 >= c1 {
            return;
        }
        let rect = PointRect { stride, rows: r0..r1, cols: c0..c1 };
        terrain.fill_vertex_colours(colours, &rect, &mut lock_points(&POINTS));
    }

    /// Draws the untextured pass using the terrain's colour bytes, and the textured pass (blend 4,1) using the texture bytes. `spVertexData` points at `sPoints` directly, so the buffer reads the colours without copying the array. [`crate::vert_buf_extn::VertexData::Points`]
    pub fn draw_terrain_surface(&self, dc: &dyn TerrainRenderContext, vbe: bool) -> bool {
        if vbe {
            crate::vert_buf_extn::STATE
                .with(|s| s.borrow_mut().vertex_data = crate::vert_buf_extn::VertexData::Points(&POINTS));
            let idx: Rc<[u16]> = with_view_statics(|s| s.shared_all_triangle_indices());
            crate::vert_buf_extn::set_index_buffer(idx, true);
        }
        let terrain = self.render_terrain();
        self.copy_vertex_colors(&*terrain, VertexColours::Haze);
        dc.enable_texture_state_flag(false, 0);
        if vbe {
            self.draw_texture_less_terrain_surface_with_vert_buf_extension();
        } else {
            self.draw_texture_less_terrain_surface(dc);
        }
        self.copy_vertex_colors(&*terrain, VertexColours::Diffuse);
        dc.enable_blend_state_flag(true);
        dc.set_blend_func(4, 1);
        dc.enable_texture_state_flag(true, 0);
        dc.set_tex_env_mode(1, 0);
        dc.set_tex_filtering(1, 7, 0);
        dc.set_tex_wrap_modes(3, 3, 0);
        self.draw_textured_terrain_surface(dc, vbe);
        dc.enable_blend_state_flag(false);
        true
    }

    /// Draws the water rows of `sWaterPoints` with blend 4,5 and depth function 1. Unlike [`draw_terrain_surface`], `spVertexData` receives a copy of `sWaterPoints`.
    pub fn draw_water_surface(&self, dc: &dyn TerrainRenderContext, vbe: bool) -> bool {
        dc.enable_blend_state_flag(true);
        dc.set_blend_func(4, 5);
        dc.set_tex_env_mode(1, 0);
        dc.set_water_surface_texture(with_view_statics(|s| s.geom.cur_zoom), 0);
        dc.set_depth_func(1);
        let mut row = self.draw_rows.water_start;
        if vbe {
            crate::vert_buf_extn::create_buffer();
            crate::vert_buf_extn::STATE.with(|s| {
                s.borrow_mut().vertex_data = crate::vert_buf_extn::VertexData::Points(&WATER_POINTS);
            });
            let idx: Rc<[u16]> = with_view_statics(|s| s.shared_all_triangle_indices());
            crate::vert_buf_extn::set_index_buffer(idx, true);
            while row < self.draw_rows.water_last {
                let r = row.wrap::<usize>();
                let (draw, c0, c1) = with_view_statics(|s| {
                    (
                        s.geom.draw.draw_water[r] || s.geom.draw.draw_water[r + 1],
                        s.geom.draw.col_start[r],
                        s.geom.draw.col_end[r],
                    )
                });
                if draw {
                    let last = c1 - 1;
                    if last > c0 {
                        crate::vert_buf_extn::draw_prims_indexed_using_vert_buf(row, c0, last);
                    }
                }
                row += 1;
            }
            crate::vert_buf_extn::flush_buffer();
        } else {
            while row < self.draw_rows.water_last {
                let r = row.wrap::<usize>();
                let (draw, vx, nti, c0, c1) = with_view_statics(|s| {
                    (
                        s.geom.draw.draw_water[r] || s.geom.draw.draw_water[r + 1],
                        s.geom.size.vertex_count_x,
                        s.geom.indices.num_triangle_indices_per_row,
                        s.geom.draw.col_start[r],
                        s.geom.draw.col_end[r],
                    )
                });
                if draw {
                    let n = ((c1 - c0) << 1) - 2;
                    if n > 0 {
                        dc.set_index_buffer(
                            nti,
                            TerrainIndices::AllTriangles(nti.wrapping_mul(row.cast_unsigned()) as usize),
                        );
                        dc.set_vertex_buffer(
                            11,
                            vx,
                            TerrainVerts::WaterPoints(vx.wrapping_mul(row.cast_unsigned()) as usize),
                        );
                        dc.draw_prims_indexed(0, (c0 << 1) * 3, n * 3);
                    }
                }
                row += 1;
            }
        }
        dc.set_depth_func(3);
        dc.enable_blend_state_flag(false);
        true
    }

    /// Corpo comum de DrawWaterSurfaceSubsetIn{Draw,View}Frustum.
    fn draw_water_surface_subset(dc: &dyn TerrainRenderContext, rect: [i32; 4], rows: (i32, i32), view: bool) -> bool {
        let (vx, vz, nti) = with_view_statics(|s| {
            (
                s.geom.size.vertex_count_x.cast_signed(),
                s.geom.size.vertex_count_z.cast_signed(),
                s.geom.indices.num_triangle_indices_per_row,
            )
        });
        let y1 = if rect[1] > 0 { rect[1] } else { 0 };
        let y2 = if vz > rect[3] { rect[3] } else { vz };
        let x2 = if vx > rect[2] { rect[2] } else { vx };
        let mut row = if y1 < rows.0 { rows.0 } else { y1 };
        let end = if rows.1 < y2 { rows.1 } else { y2 };
        if row >= end {
            return true;
        }
        dc.set_index_buffer(nti, TerrainIndices::Triangles);
        let last = end - 1;
        let x1 = rect[0].max(0);
        while row < last {
            let r = row.wrap::<usize>();
            if let Some((col_start, col_end)) = water_row_columns(view, r) {
                let c0 = if col_start < x1 { x1 } else { col_start };
                let c1 = if col_end > x2 { x2 } else { col_end };
                let n = ((c1 - c0) << 1) - 2;
                if n > 0 {
                    dc.set_vertex_buffer(
                        11,
                        vx.cast_unsigned(),
                        TerrainVerts::WaterPoints((row.cast_unsigned()).wrapping_mul(vx.cast_unsigned()) as usize),
                    );
                    dc.draw_prims_indexed(0, (c0 << 1) * 3, n * 3);
                }
            }
            row += 1;
        }
        true
    }

    /// Uses the water rows for the draw frustum.
    pub fn draw_water_surface_subset_in_draw_frustum(&self, rect: [i32; 4], dc: &dyn TerrainRenderContext) -> bool {
        Self::draw_water_surface_subset(dc, rect, (self.draw_rows.water_start, self.draw_rows.water_end), false)
    }

    /// Uses the view-frustum water rows and view-frustum arrays.
    pub fn draw_water_surface_subset_in_view_frustum(&self, rect: [i32; 4], dc: &dyn TerrainRenderContext) -> bool {
        Self::draw_water_surface_subset(dc, rect, (self.view_rows.water_start, self.view_rows.water_end), true)
    }

    /// Shared helper for the side cliffs and the water box: intersects the edge line (origin `origin`, direction towards the vertex `cells`) with the two 2D edges of the drawing frustum. Returns the visible vertex interval [start, end], clamped to [0, n - 1], where n is the vertex count along the edge. Edges 1 and 2 run backwards (cells - x). The previous values are kept when there is no cut.
    fn side_visible_range(
        f: &TerrainFrustum,
        side: usize,
        origin: [f32; 2],
        dir: [f32; 2],
        cells: i32,
        n: i32,
        l80: &mut [f32; 2],
        l88: &mut [f32; 2],
    ) -> (i32, i32) {
        let hit1 = GeometryUtilities::rays_intersect_2d(&origin, &dir, &f.edge1_origin, &f.edge1_dir, Some(l80));
        let hit2 = GeometryUtilities::rays_intersect_2d(&origin, &dir, &f.edge2_origin, &f.edge2_dir, Some(l88));
        if !hit1 && !hit2 && (side & 1) != 0 && !framework::clock::deterministic() {
            // `port_region_edges` sets vertical frustum edges (`[0, 1]`), parallel to east/west
            // borders (`side = 1, 3`). This exists only in Avenue. Fall back to `[f.min_z,
            // f.max_z]` so stale `l80`/`l88` from `side = 0` never truncate side cliffs or the
            // water box.
            l80[1] = f.min_z;
            l88[1] = f.max_z;
        }
        let k = side & 1;
        let a = l80[k];
        let lo = floor_magic((if a < l88[k] { a } else { l88[k] }) * 0.0625f32);
        let hi = ceil_magic((if l88[k] > a { l88[k] } else { a }) * 0.0625f32);
        let (b, e) = if (side.trunc::<u32>()).wrapping_sub(1) < 2 { (cells - hi, cells - lo) } else { (lo, hi) };
        let last = n - 1;
        let start = if b < 0 {
            0
        } else if b < n {
            b
        } else {
            last
        };
        let end = if e >= n {
            last
        } else if e > 0 {
            e
        } else {
            0
        };
        (start, end)
    }

    /// The loop of DrawSideCliffs/DrawWaterBox: the vertices `start..=end` where the upper line
    /// (`top(i)`) is past the lower one form strips, each drawn with 6 indices per column from the column
    /// before the start; `n` = vertices along the edge.
    /// `walls` holds the side's segment bits of the [`EdgeWallMask`]: a strip's columns on a segment without a wall
    /// are left out, so with every bit set the calls are exactly the original's. `steps` holds the side's columns
    /// walled anyway (a real step down to the neighbouring city, see [`TerrainGeometry::step_walls`]).
    fn draw_side_strips(
        dc: &dyn TerrainRenderContext,
        start: i32,
        end: i32,
        n: i32,
        walls: u64,
        steps: &[u64],
        above: &dyn Fn(i32) -> bool,
    ) {
        let mut strip: i32 = -1;
        let mut i = start;
        if start <= end {
            loop {
                if above(i) {
                    if strip < 0 {
                        strip = if i > 1 { i - 1 } else { 0 };
                    }
                } else if strip >= 0 {
                    if i - strip > 0 {
                        Self::draw_wall_columns(dc, walls, steps, strip, i);
                    }
                    strip = -1;
                }
                let more = i < end;
                i += 1;
                if !more {
                    break;
                }
            }
        }
        let stop = if n > i { i } else { n - 1 };
        if strip >= 0 && stop > strip {
            Self::draw_wall_columns(dc, walls, steps, strip, stop);
        }
    }

    /// Draws the side columns `first..end` (6 indices each), split into the runs whose segment has a wall or whose
    /// column is one of `steps`.
    fn draw_wall_columns(dc: &dyn TerrainRenderContext, walls: u64, steps: &[u64], first: i32, end: i32) {
        if walls == u64::MAX {
            dc.draw_prims_indexed(0, (first << 1) * 3, ((end - first) << 1) * 3);
            return;
        }
        let walled = |column: i32| {
            walls & (1u64 << (column / EdgeWallMask::SEGMENT_CELLS).clamp(0, 63)) != 0
                || terrain_geometry::cell_bit(steps, column)
        };
        let mut column = first;
        while column < end {
            if !walled(column) {
                column += 1;
                continue;
            }
            let run = column;
            while column < end && walled(column) {
                column += 1;
            }
            dc.draw_prims_indexed(0, (run << 1) * 3, ((column - run) << 1) * 3);
        }
    }

    /// On a terrain that is not square, binds the index list of `side`'s edge walls: `sTriangleIndices` along X, the
    /// list laid out along Z on sides 1 and 3. A square terrain keeps the `sTriangleIndices` bound once for every
    /// side, so its calls are the original's.
    fn bind_side_indices(dc: &dyn TerrainRenderContext, side: usize) {
        let (size, nti) = with_view_statics(|s| (s.geom.size, s.geom.indices.num_triangle_indices_per_row));
        if size.cell_count_x == size.cell_count_z {
            return;
        }
        if side & 1 == 0 {
            dc.set_index_buffer(nti, TerrainIndices::Triangles);
        } else {
            dc.set_index_buffer(size.cell_count_z * 6, TerrainIndices::ZSideTriangles);
        }
    }

    /// The edge wall mask the cliffs and the water box follow: the installed geometry's while the region horizon is
    /// drawn or the `region_edge_walls` rule is off, every wall otherwise (deterministic runs, thumbnails and saved
    /// images look as the original's).
    fn edge_walls() -> EdgeWallMask {
        if crate::horizon_rules::edge_walls_follow_geometry() {
            with_view_statics(|s| s.geom.edge_walls)
        } else {
            EdgeWallMask::ALL
        }
    }

    /// Draws the side cliffs on the two visible edges: the three layers of `sBorderPoints` (format 10, 2 * sVertexCountX or sVertexCountZ vertices per layer), each with its layer's strata texture where the upper line is past the lower one. Uses a depth offset of 1 while drawing.
    pub fn draw_side_cliffs(&self, dc: &dyn TerrainRenderContext) -> bool {
        /// Resource IDs of the strata textures for the three cliff layers.
        const STRATA_TEXTURE_RES_ID: [usize; 3] = [17, 16, 21];
        let saved = dc.depth_offset();
        dc.set_depth_offset(1);
        dc.set_tex_env_mode(1, 0);
        let nti = with_view_statics(|s| s.geom.indices.num_triangle_indices_per_row);
        dc.set_index_buffer(nti, TerrainIndices::Triangles);
        let f = dc.draw_frustum();
        let walls = Self::edge_walls();
        let mut l80 = [0f32; 2];
        let mut l88 = [0f32; 2];
        for side in 0..4usize {
            if side.trunc::<i32>() != self.visible_edge1 && side.trunc::<i32>() != self.visible_edge2 {
                continue;
            }
            let (origin, dir, cells, n) = with_view_statics(|s| {
                let p = &s.geom.border_points[side][0];
                let odd = side & 1 != 0;
                let cells = (if odd { s.geom.size.cell_count_z } else { s.geom.size.cell_count_x }).cast_signed();
                let n = (if odd { s.geom.size.vertex_count_z } else { s.geom.size.vertex_count_x }).cast_signed();
                let q = &p[cells.wrap::<usize>()];
                ([p[0].x, p[0].z], [q.x - p[0].x, q.z - p[0].z], cells, n)
            });
            let (start, end) = Self::side_visible_range(&f, side, origin, dir, cells, n, &mut l80, &mut l88);
            Self::bind_side_indices(dc, side);
            let steps = if walls.segments[side] == u64::MAX {
                Vec::new()
            } else {
                with_view_statics(|s| s.geom.step_walls[side].clone())
            };
            // `layer` is also passed to the vertex buffer selector; the bound is fixed at 3.
            #[allow(clippy::needless_range_loop, reason = "layer is also passed to the vertex buffer selector")]
            for layer in 0..3usize {
                dc.set_vertex_buffer(10, (n << 1).cast_unsigned(), TerrainVerts::BorderPoints { side, layer });
                let binding = with_view_statics(|s| {
                    // `cur_zoom` is 5 (past the last table) until a draw context selects a zoom; no texture then.
                    s.terrain_texture_binding
                        .get(s.geom.cur_zoom.wrap::<usize>())
                        .and_then(|table| table.get(STRATA_TEXTURE_RES_ID[layer]))
                        .cloned()
                        .flatten()
                });
                dc.set_terrain_texture(binding.as_ref(), 0, 0);
                if start <= end {
                    let above = |i: i32| {
                        with_view_statics(|s| {
                            let p = &s.geom.border_points[side][layer];
                            p[i.wrap::<usize>()].y > p[(i + n).wrap::<usize>()].y
                        })
                    };
                    Self::draw_side_strips(dc, start, end, n, walls.segments[side], &steps, &above);
                }
            }
        }
        dc.set_depth_offset(saved);
        true
    }

    /// Draws only if the minimum terrain height is not above sea level. Draws the four edges of `sWaterBoxPoints` (format 1), with depth offset -1 on the visible edges and -5 on the others, with no cull face or texture. The origin of each edge's line is (p[0].x, p[1].z), and the vertex buffer gets 2 * sVertexCountX on all edges.
    pub fn draw_water_box(&self, dc: &dyn TerrainRenderContext) -> bool {
        let terrain = self.render_terrain();
        let sea = terrain.sea_level();
        let min = terrain.min_height();
        if min > sea {
            return true;
        }
        dc.enable_cull_face_flag(false);
        dc.enable_texture_state_flag(false, 0);
        let nti = with_view_statics(|s| s.geom.indices.num_triangle_indices_per_row);
        dc.set_index_buffer(nti, TerrainIndices::Triangles);
        dc.set_depth_func(1);
        let saved = dc.depth_offset();
        let f = dc.draw_frustum();
        let walls = Self::edge_walls();
        let mut l80 = [0f32; 2];
        let mut l88 = [0f32; 2];
        for side in 0..4usize {
            let visible = side.trunc::<i32>() == self.visible_edge1 || side.trunc::<i32>() == self.visible_edge2;
            dc.set_depth_offset(if visible { -1 } else { -5 });
            let (origin, dir, cells, n, vx) = with_view_statics(|s| {
                let p = &s.geom.water_box_points[side];
                let odd = side & 1 != 0;
                let cells = (if odd { s.geom.size.cell_count_z } else { s.geom.size.cell_count_x }).cast_signed();
                let n = (if odd { s.geom.size.vertex_count_z } else { s.geom.size.vertex_count_x }).cast_signed();
                let q = &p[cells.wrap::<usize>()];
                ([p[0].x, p[1].z], [q.x - p[0].x, q.z - p[0].z], cells, n, s.geom.size.vertex_count_x)
            });
            let (start, end) = Self::side_visible_range(&f, side, origin, dir, cells, n, &mut l80, &mut l88);
            Self::bind_side_indices(dc, side);
            dc.set_vertex_buffer(1, vx << 1, TerrainVerts::WaterBoxPoints(side));
            let above = |i: i32| {
                with_view_statics(|s| {
                    let p = &s.geom.water_box_points[side];
                    p[i.wrap::<usize>()].y > p[(i + n).wrap::<usize>()].y
                })
            };
            Self::draw_side_strips(dc, start, end, n, walls.segments[side], &[], &above);
        }
        dc.set_depth_offset(saved);
        dc.set_depth_func(3);
        dc.enable_texture_state_flag(true, 0);
        dc.enable_cull_face_flag(true);
        true
    }
}

// Updates the terrain and water layers, the standalone quads (DrawTerrainQuad, DrawTexturedTerrainQuad) and Init.

thread_local! {
    /// Set once the terrain render state has been packed, on the first update.
    static RENDER_STATE_OBJECT_INITED: Cell<bool> = const { Cell::new(false) };
}

/// Packed terrain render state. Sets bits 0..2, bit 5 (= 1) and bit 6; field 7 = 3 (shifted left 7); field 8 = 1 (shifted left 13); field 9 = 1 (shifted left 17); field 10 = 0 and the float field = 0. The -1 fields take bits 25..27 and 29..31 out of the mask. The packing is computed in av_scene3d, which avenue does not depend on.
pub const TERRAIN_PACKED_RENDER_STATE: [u32; 2] = [0x0002_21e7, 0x11ff_ffff];

thread_local! {
    /// DrawGrid's cached render state, packed on the first call.
    static GRID_RENDER_STATE: Cell<Option<[u32; 2]>> = const { Cell::new(None) };
}

/// The bool of RenderProperties `DrawGrid` tests (`cmpb $0x0, 0x738(%rax)`, 28 * 0x40 + 0x38):
/// set, no grid.
pub const GRID_RENDER_PROPERTY: u32 = 28;

/// The texture matrix that `DrawGrid` multiplies the inverse model-view by: row 0 {0.0625, 0, 0, 0}, row 1 zero, row 2 {0, 0.0625, 1, 0}, row 3 {0, 0, 0, 1}.
pub const GRID_TEX_MATRIX: [[f32; 4]; 4] =
    [[0.0625, 0.0, 0.0, 0.0], [0.0; 4], [0.0, 0.0625, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// Grid render state, packed with arguments (1, 0, 1, 0, 1, 1, 1, 3, 4, 5, -1, -1.0f, 1, -1).
pub fn grid_packed_render_state() -> [u32; 2] {
    let mut p = ::av_scene3d::packed_render_state::PackedRenderStateBits::default();
    p.pack_render_state(true, false, true, false, true, 1, true, 3, 4, 5, -1, -1.0, 1, -1);
    [p.state, p.mask]
}

/// Builds the grid texture transform: computes the cofactors of the model-view `mv`, and the determinant along row 0 (`((m0 c0 + m1 c1) + m2 c2) + m3 c3`, in single precision in that order). The inverse is the transposed cofactors times `1.0f / det`, and the result is `inverse * GRID_TEX_MATRIX`.
pub fn grid_tex_transform(mv: &Matrix4) -> Matrix4 {
    let c = crate::overlay_manager::cofactors(mv);
    let m = &mv.m;
    let det = m[0][0] * c.m[0][0] + m[0][1] * c.m[0][1];
    let det = m[0][2] * c.m[0][2] + det;
    let det = m[0][3] * c.m[0][3] + det;
    let k = 1.0f32 / det;
    let mut inv = Matrix4 { m: [[0.0; 4]; 4] };
    for i in 0..4 {
        for j in 0..4 {
            inv.m[i][j] = c.m[j][i] * k;
        }
    }
    inv.mul_assign_matrix(&Matrix4 { m: GRID_TEX_MATRIX });
    inv
}

/// For each row of `rows`, the vertices from `col_start[row] + row * vx` to `col_end[row] + row * vx` get [`grid_vertex_alpha`] in their alpha byte. The bounds use wrapping integer math, comparing signed values first. There is no bounds check: an index outside the vectors panics.
pub fn set_grid_alphas(
    pts: &mut [ViewPoint],
    water: &[ViewPoint],
    vx: u32,
    rows: (i32, i32),
    col_start: &[i32],
    col_end: &[i32],
) {
    let (first, end) = rows;
    let mut base = (first.cast_unsigned()).wrapping_mul(vx).cast_signed();
    for row in first..end {
        let a = col_start[row.wrap::<usize>()].wrapping_add(base);
        let b = base.wrapping_add(col_end[row.wrap::<usize>()]);
        for i in a..b {
            let i = i.wrap::<usize>();
            pts[i].color[3] = grid_vertex_alpha(pts[i].y, water[i].y);
        }
        base = base.wrapping_add(vx.cast_signed());
    }
}

/// Alpha of a grid vertex, with `d = land_y - water_y - 2.0f`. `d >= 2` gives 255 and `d < 0` gives 0. A NaN falls through to the computed case. Otherwise the bits of `d * 0.5f + 49152.0f` minus 0x47400000 give round(d * 128) (the ulp of 49152 is 2^-8 after halving), and `v - (v >> 8)` is taken, keeping the low byte.
pub fn grid_vertex_alpha(land_y: f32, water_y: f32) -> u8 {
    let d = land_y - water_y + -2.0f32;
    if d >= 2.0 {
        255
    } else if d < 0.0 {
        0
    } else {
        let v = (d * 0.5f32 + 49152.0f32).to_bits().wrapping_add(0xb8c0_0000);
        v.wrapping_sub(v >> 8).trunc::<u8>()
    }
}

/// Alpha of a textured quad: the bits of `x1 + 49152.0f` minus 0x47400000 (1195376640) give round(x1 * 256) (the ulp of 49152 is 2^-8), and `v - (v >> 8)` maps 256 to 255.
pub fn textured_quad_alpha(x1: f32) -> u8 {
    let bits = (x1 + 49152.0f32).to_bits().wrapping_sub(1_195_376_640);
    bits.wrapping_sub(bits >> 8).trunc::<u8>()
}

impl TerrainView3D {
    /// The common test of the quad drawing functions: the row is outside the draw rows (comparison
    /// without sign), the column is outside the draw column start and end of the row, or neither the row
    /// nor the next one has terrain in the drawing frustum.
    fn quad_outside_draw_frustum(&self, col: u32, row: u32) -> bool {
        let r = row as usize;
        (self.draw_rows.terrain_start.cast_unsigned()) > row
            || (self.draw_rows.terrain_end.cast_unsigned()) <= row
            || with_view_statics(|s| {
                (s.geom.draw.col_start[r].cast_unsigned()) > col
                    || (s.geom.draw.col_end[r].cast_unsigned()) <= col
                    || (!s.geom.draw.draw_terrain[r] && !s.geom.draw.draw_terrain[r + 1])
            })
    }

    /// The flip bits of the vertex (bits 8 to 13) are set: the cell uses the alternative
    /// triangulation.
    fn quad_flipped(&self, vertex: u32) -> bool {
        let t = self.terrain.as_ref().expect("+0x40 terrain");
        (t.vertex_flags(i64::from(vertex)) >> 8) & 0x30 != 0
    }

    /// Draws the cell (col, row) using the row of `sPoints` and the row's indices, either normal or inverted according to a flag byte (mask 0x30). Uses 6 indices starting at col * 6.
    pub fn draw_terrain_quad(&self, dc: &dyn TerrainRenderContext, col: u32, row: u32) {
        if self.quad_outside_draw_frustum(col, row) {
            return;
        }
        let (vx, nti) =
            with_view_statics(|s| (s.geom.size.vertex_count_x, s.geom.indices.num_triangle_indices_per_row));
        let base = row.wrapping_mul(vx);
        let cell_idx = base.wrapping_add(col);
        dc.set_vertex_buffer(11, vx, TerrainVerts::Points(base as usize));
        let idx =
            if self.quad_flipped(cell_idx) { TerrainIndices::FlippedTriangles } else { TerrainIndices::Triangles };
        dc.set_index_buffer(nti, idx);
        dc.draw_prims_indexed(0, (col << 1).wrapping_mul(3).cast_signed(), 6);
    }

    /// `force` skips the frustum test. The four vertices of the cell (v, v+1, v+vx, v+vx+1) are copied from `sPoints` into a local array, with texture coordinates `uv` and alpha `textured_quad_alpha(alpha)`.
    pub fn draw_textured_terrain_quad(
        &self,
        dc: &dyn TerrainRenderContext,
        col: u32,
        row: u32,
        uv: &[[f32; 2]; 4],
        alpha: f32,
        force: bool,
    ) {
        if !force && self.quad_outside_draw_frustum(col, row) {
            return;
        }
        let vx = with_view_statics(|s| s.geom.size.vertex_count_x);
        let cell_idx = row.wrapping_mul(vx).wrapping_add(col);
        let idx = if self.quad_flipped(cell_idx) { TerrainIndices::FlippedTriQuad } else { TerrainIndices::TriQuad };
        dc.set_index_buffer(6, idx);
        let mut quad = {
            let pts = lock_points(&POINTS);
            let (a, b) = (cell_idx as usize, (vx as usize).wrapping_add(cell_idx as usize));
            [pts[a], pts[a + 1], pts[b], pts[b + 1]]
        };
        let a = textured_quad_alpha(alpha);
        for (p, t) in quad.iter_mut().zip(uv) {
            p.u = t[0];
            p.v = t[1];
        }
        for p in &mut quad {
            p.color[3] = a;
        }
        dc.set_local_quad(&quad);
        dc.set_vertex_buffer(11, 4, TerrainVerts::LocalQuad);
        dc.draw_prims_indexed(0, 0, 6);
    }

    /// Draws the terrain layers: makes sure the frustums, terrain type, zoom and rotation are up to date, then sets the light, draws the surface, edge cliffs and the grid. The grid returns the packed render state.
    pub fn draw_terrain_layers(&mut self, dc: &dyn TerrainRenderContext, vbe: bool) {
        self.compute_draw_frustum_optimization_info(dc);
        self.compute_view_frustum_optimization_info(dc);
        let terrain_type = self.render_terrain().terrain_type();
        if with_view_statics(|s| s.cur_terrain_type) != terrain_type {
            with_view_statics(|s| change_terrain_type(s, terrain_type));
        }
        if with_view_statics(|s| s.geom.cur_zoom) != dc.zoom() {
            self.change_zoom_level(dc);
        }
        if with_view_statics(|s| s.geom.cur_rotation) != dc.rotation() {
            self.change_rotation(dc);
        }
        if !self.lighting_done {
            let lm = dc.lighting_manager();
            self.do_lighting(&*lm);
        }
        // This exists only in Avenue: the open city's seamless edge colours, drawn in place of its stored ones while the
        // region horizon is drawn, are lit once for each new apron. Thumbnails never trigger a relight here.
        if let Some(terrain) = self.terrain.as_ref() {
            terrain.light_seam_if_due();
        }
        if with_view_statics(|s| s.display_terrain_surface) {
            self.draw_terrain_surface(dc, vbe);
        }
        self.draw_side_cliffs(dc);
        if !with_view_statics(|s| s.display_grid) {
            return;
        }
        self.draw_grid(dc, vbe);
        let [state, mask] = *PACKED_RENDER_STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        dc.set_render_state(&crate::terrain_selection_view::PackedRenderState { state, mask });
    }

    /// Does nothing while plumbing info is displayed or when water is not on display. Sets the water colour if there is a pending rectangle, then draws the box and the surface.
    pub fn draw_water_layers(&mut self, dc: &dyn TerrainRenderContext, vbe: bool) {
        let terrain = self.render_terrain();
        if terrain.display_plumbing_info() {
            return;
        }
        if !terrain.water_surface_display_state() || !with_view_statics(|s| s.display_water_surface) {
            return;
        }
        if !self.water_color_rect_empty {
            self.set_color_of_water_surface();
        }
        self.draw_water_box(dc);
        self.draw_water_surface(dc, vbe);
    }

    /// Does nothing without the render-terrain flag. Stores the terrain's max and min heights, sets a depth offset of -3, and uses the packed render state (packed on first use). Draws the layers for the pass (water when in the water pass) and, outside the water pass, the plumbing info. Always returns true.
    pub fn update(&mut self, dc: &dyn TerrainRenderContext) -> bool {
        if !dc.render_terrain_flag() {
            return true;
        }
        if let Some(t) = self.terrain_render.clone() {
            self.max_height = t.max_height();
            self.min_height = t.min_height();
        }
        let vbe = crate::vert_buf_extn::get_vertex_buffer_extension(&dc.driver());
        let prev_offset = dc.depth_offset();
        dc.set_depth_offset(-3);
        if !RENDER_STATE_OBJECT_INITED.with(std::cell::Cell::get) {
            *PACKED_RENDER_STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                TERRAIN_PACKED_RENDER_STATE;
            RENDER_STATE_OBJECT_INITED.with(|c| c.set(true));
        }
        let [state, mask] = *PACKED_RENDER_STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        dc.set_render_state(&crate::terrain_selection_view::PackedRenderState { state, mask });
        dc.reset_model_view_transform();
        if dc.water_pass() {
            self.draw_water_layers(dc, vbe);
        } else {
            self.draw_terrain_layers(dc, vbe);
        }
        if vbe {
            crate::vert_buf_extn::release_vertex_buffer_extension();
        }
        dc.set_depth_offset(prev_offset);
        if dc.water_pass() || !self.render_terrain().display_plumbing_info() {
            return true;
        }
        self.draw_plumbing_info(dc);
        true
    }

    /// Draws the plumbing info over the real vertex points: [`Self::draw_plumbing_info_with`] reads each vertex under a short lock, and no lock is held across a call to the context.
    pub fn draw_plumbing_info(&self, dc: &dyn TerrainRenderContext) -> bool {
        self.draw_plumbing_info_with(dc, &|i| lock_points(&POINTS)[i])
    }

    /// Enables blending with (4, 5), turns off the depth mask and texture stage 0, and sets a depth offset of -2, restoring the previous offset at the end. Takes the watered grid from the plumbing simulator and uses a static table of four ARGB8 highlight colors (set once). Reads the tuning data with the 'draw dry cells' flag starting true.
    /// For each cell in the draw frustum's terrain rows that has terrain (in that row or the next) and lies in the row's column range, skipping cells hidden as a whole:
    /// - Takes the watered grid's value. If bit 8 (a pipe) is set, collects the hidden triangles of the pipe or of its connection, with the first in/out argument set from whether triangulation is flipped. When exactly one triangle is hidden, picks the color row from the cell's occupants (any building in the cell counts as watered buildings) or from whether the cell is watered, through highlightColorTable.
    /// - Bit 1 gives color 2 minus bit 2; bit 2 alone gives color 0; the dry-cell flag gives color 3.
    /// - Draws one or two triangles (16-byte format, with the vertex position raised by 0.2 and the color).
    ///   Turns blending off and the depth mask back on at the end. Always returns true. `point(i)` is `sPoints[i]`.
    pub fn draw_plumbing_info_with(&self, dc: &dyn TerrainRenderContext, point: &dyn Fn(usize) -> ViewPoint) -> bool {
        let vx = with_view_statics(|s| s.geom.size.vertex_count_x);
        // l72: the offsets of the cell's four corners in sPoints.
        let corners: [i32; 4] = [0, vx.cast_signed(), vx.wrapping_add(1).cast_signed(), 1];
        dc.enable_blend_state_flag(true);
        dc.set_blend_func(4, 5);
        dc.enable_depth_mask_flag(false);
        dc.enable_texture_state_flag(false, 0);
        let old_offset = dc.depth_offset();
        dc.set_depth_offset(-2);
        let plumbing = ctx().plumbing_sim();
        let grid = plumbing.get_watered_grid().expect("GetWateredGrid (the original does not test)");
        let mut colors = HIGHLIGHT_COLORS.with(std::cell::Cell::get);
        let mut draw_dry = true;
        read_plumbing_tuning_data(&mut colors, &mut draw_dry);
        HIGHLIGHT_COLORS.with(|c| c.set(colors));
        let terrain = self.render_terrain();
        let (row_start, row_last) = (self.draw_rows.row_start, self.draw_rows.row_last);
        if row_start < row_last {
            let om = ctx().occupant_manager();
            let cols = with_view_statics(|s| s.geom.draw.clone());
            for z in i64::from(row_start)..i64::from(row_last) {
                let zi = z.wrap::<usize>();
                if !cols.draw_terrain[zi] && !cols.draw_terrain[zi + 1] {
                    continue;
                }
                let x_end = i64::from(cols.col_end[zi]) - 1;
                for x in i64::from(cols.col_start[zi])..x_end {
                    let (xc, zc) = (x.trunc::<i32>(), z.trunc::<i32>());
                    if terrain.is_whole_cell_hidden(xc.cast_unsigned(), zc.cast_unsigned()) {
                        continue;
                    }
                    let mut flipped = terrain.is_triangulation_flipped(xc.cast_unsigned(), zc.cast_unsigned());
                    let (mut hide_a, mut hide_b) = (false, false);
                    let value = grid.get_cell_value(xc, zc);
                    let (mut both_or_colored, any_shown, mut color): (bool, bool, i32);
                    if value & 8 == 0 {
                        color = -1;
                        any_shown = true;
                        both_or_colored = false;
                    } else {
                        let mut shown;
                        let nm = ::av_lib::sl_accessor::network_manager()
                            .expect("SL::NetworkManager() (the original does not test)");
                        if let Some(p) = nm.find_pipe_occupant(xc, zc) {
                            let u = p
                                .as_underground_occupant()
                                .expect("cSC4PipeOccupant is a cSC4UndergroundOccupant (+0x378)");
                            u.get_hidden_triangles(&mut flipped, &mut hide_a, &mut hide_b);
                            shown = !hide_a || !hide_b;
                            both_or_colored = hide_a && hide_b;
                        } else if nm.find_pipe_connection_occupant(xc, zc).is_some() {
                            av_iface::underground_connection_hidden_triangles(&mut flipped, &mut hide_a, &mut hide_b);
                            shown = !hide_a || !hide_b;
                            both_or_colored = hide_a && hide_b;
                        } else {
                            shown = true;
                            both_or_colored = false;
                        }
                        color = -1;
                        if hide_a != hide_b {
                            let cell = [xc, zc];
                            let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
                            let mut row = 0usize;
                            let mut col = None;
                            if om.get_occupants_by_standard_city_cells_filter(
                                &mut list,
                                Some(&cell),
                                Some(&cell),
                                None,
                                0xffff_ffff,
                            ) && !list.is_empty()
                            {
                                let building = list.iter().any(|o| o.get_type() == OCCUPANT_TYPE_BUILDING);
                                if building {
                                    row = 1;
                                    col = Some(usize::from(plumbing.are_watered_buildings_in_cell(xc, zc)));
                                }
                            }
                            let col = match col {
                                Some(c) => c,
                                None if plumbing.is_cell_watered(xc, zc) => 1,
                                None => {
                                    shown = draw_dry && shown;
                                    0
                                }
                            };
                            color = PLUMBING_HIGHLIGHT_COLOR_TABLE[row][col];
                            list.clear();
                            both_or_colored = true;
                        }
                        any_shown = shown;
                    }
                    if value & 1 != 0 && !both_or_colored {
                        color = 2 - i32::from((value >> 1) & 1);
                        both_or_colored = true;
                    }
                    let keep_color = value & 2 == 0 || both_or_colored;
                    if !keep_color {
                        both_or_colored = true;
                    }
                    if !any_shown || !(both_or_colored || draw_dry) {
                        continue;
                    }
                    let table = if flipped { &PLUMBING_FLIPPED_TRIANGLES } else { &PLUMBING_TRIANGLES };
                    let first = if hide_a { 3 } else { 0 };
                    let count = if hide_a || hide_b { 3 } else { 6 };
                    let picked = if keep_color { i64::from(color) } else { 0 };
                    let index = if both_or_colored || !draw_dry { picked } else { 3 };
                    // -1 is not reachable here (both triangles hidden leave nothing to draw).
                    let c = colors[index.wrap::<usize>()].to_le_bytes();
                    let base = (i64::from(vx.wrapping_mul(zc.cast_unsigned())) + x).wrap::<usize>();
                    let mut verts = [WaterBoxPoint { x: 0.0, y: 0.0, z: 0.0, color: [0; 4] }; 6];
                    for (d, v) in verts.iter_mut().enumerate().take(count) {
                        let p = point(base.wrapping_add((corners[table[first + d]] as isize).cast_unsigned()));
                        *v = WaterBoxPoint { x: p.x, y: p.y + 0.2f32, z: p.z, color: c };
                    }
                    set_colored_verts(&verts);
                    dc.draw_prims(0, 1, count.trunc::<u32>(), TerrainVerts::Colored);
                }
            }
        }
        dc.set_depth_offset(old_offset);
        dc.enable_blend_state_flag(false);
        dc.enable_depth_mask_flag(true);
        true
    }

    /// Draws nothing and returns false without the grid binding, or when render property bool 28 is set. Sets the packed render state, binds the grid texture on stage 0 with filtering (1, 7) and wraps (3, 3), and sets the texture transform from the inverse model-view ([`grid_tex_transform`]). Sets the alpha of every vertex of the draw frustum's terrain rows (in the column range) from its height over the water points ([`grid_vertex_alpha`]). Disables vertex colors for the pass, draws the whole mesh (IntRect(0, 0, sVertexCountX, sVertexCountZ)) through the vertex buffer extension when there is one, re-enables vertex colors, and clears the texture transform. Returns true.
    /// No lock nor the statics' borrow is held across a call to the context: the columns are copied out first and both point locks end before the mesh is drawn (the mesh functions lock sPoints themselves).
    pub fn draw_grid(&mut self, dc: &dyn TerrainRenderContext, vbe: bool) -> bool {
        if self.grid_texture.is_none() || dc.render_property_bool(GRID_RENDER_PROPERTY) {
            return false;
        }
        let [state, mask] = GRID_RENDER_STATE.with(|c| {
            if let Some(v) = c.get() {
                v
            } else {
                let v = grid_packed_render_state();
                c.set(Some(v));
                v
            }
        });
        dc.set_render_state(&crate::terrain_selection_view::PackedRenderState { state, mask });
        dc.set_terrain_texture(self.grid_texture.as_ref(), 0, 0);
        dc.set_tex_filtering(1, 7, 0);
        dc.set_tex_wrap_modes(3, 3, 0);
        dc.reset_model_view_transform();
        let mv = dc.get_model_view_matrix();
        dc.set_tex_transform4(&grid_tex_transform(&mv), 0);
        let (vx, vz, col_start, col_end) = with_view_statics(|s| {
            (
                s.geom.size.vertex_count_x,
                s.geom.size.vertex_count_z,
                s.geom.draw.col_start.clone(),
                s.geom.draw.col_end.clone(),
            )
        });
        let (first, end) = (self.draw_rows.terrain_start, self.draw_rows.terrain_end);
        if first < end {
            // sPoints before sWaterPoints, the order every double lock here takes.
            let mut pts = lock_points(&POINTS);
            let water = lock_points(&WATER_POINTS);
            set_grid_alphas(&mut pts, &water, vx, (first, end), &col_start, &col_end);
        }
        dc.enable_vertex_colors(false, true);
        let rect = [0, 0, vx.cast_signed(), vz.cast_signed()];
        if vbe {
            self.draw_terrain_mesh_subset_with_vert_buf_extension_in_draw_frustum(dc, rect);
        } else {
            self.draw_terrain_mesh_subset_in_draw_frustum(rect, dc);
        }
        dc.enable_vertex_colors(true, true);
        dc.clear_tex_transform(0);
        true
    }
}

/// The objects that Init registers with the renderer, passing the subobject (`p == 0 ? 0 : p + 8` for the overlay managers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerrainInitViewObject {
    /// O próprio TerrainView3D (this, ViewObject3DInterface primário).
    TerrainView,
    /// The OverlayManager of the overlay list at index i (its sub-object).
    Overlay(usize),
    /// The selected terrain area.
    SelectedArea,
    /// The water ripple.
    WaterRipple,
    Fb0,
}

/// The services that `init` does not yet bind to COM objects. Neither the terrain view nor the overlay manager implement the view-object and message-target interfaces here, and `SL::spPreferences`, `spMS2` and `spRenderer` are `dyn Any` in av_iface. Structural difference: whoever creates the view (and keeps it in an Rc) makes the calls that would otherwise go through these pointers, in the order `init` requests them.
pub trait TerrainViewInitHost {
    /// Reads the grid-display preference byte from the preferences service (whether the grid is shown).
    fn preferences_display_grid(&self) -> bool;
    /// Returns the surface water service. The caller takes a reference to it without testing for null.
    fn surface_water(&self) -> Rc<dyn TerrainViewWater>;
    /// The terrain view that the overlay manager stores when it is initialised.
    fn terrain_view(&self) -> Option<Rc<dyn TerrainViewInterface>>;
    /// `SL::spMS2` != 0.
    fn has_ms2(&self) -> bool;
    /// Adds a notification with message `msg` to MS2, using this view's COM object as the sender.
    fn ms2_add_notification(&self, msg: u32);
    /// `SL::spRenderer` != 0.
    fn has_renderer(&self) -> bool;
    /// Adds the view object to the renderer at the given layer and priority.
    fn renderer_add_view_object(&self, obj: TerrainInitViewObject, layer: i32, priority: u32);
}

/// The 6 messages that init subscribes to on the message server, in this order.
pub const INIT_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::ZoneNotification,
    msg::TerrainEditA,
    msg::RectChangedB,
    msg::PostViewZoom,
    msg::PostViewRotate,
    msg::LightingChanged,
];

/// The id of the texture binding of the grid that init requests from the factory.
pub const GRID_TEXTURE_ID: u32 = 0xa990_b2f0;

impl TerrainView3D {
    /// Initialises the view. Runs static init if needed, and returns false if the view is already initialised. Sets up the preferences grid display, the city, the terrain and the surface water. Sets the terrain size from the cell counts, changes the terrain type, and sets rotation 4 and zoom 5. Takes the zone/lot manager of the city, and creates the selected-area and water-ripple helpers if they are missing. Always creates 4 new overlay managers, releasing any old one, and initialises them at (0, 0), (0, 1), (1, 0) and (1, 1). Updates height-field, water-surface and lighting info for the whole city, marks rows 0 to the cell count Z dirty for texture spans, and sets triangle indices for all rows. Zeroes the all-level cell indices (vertex count X times cell count Z u16) and empties the level cell quad and info vectors. Subscribes to the 6 notifications, registers the 9 render objects, zeroes the alpha of the water points, and binds the grid texture.
    /// Differences from the original: `terrain` is passed in as the drawing seam. Services without a trait go through the `host` (see [`TerrainViewInitHost`]). A missing city panics here with `expect`, where the original would crash at the zone manager lookup.
    // The caller hands over its reference; changing the signature would touch other crates.
    #[allow(clippy::needless_pass_by_value, reason = "1179 call sites pass the terrain by value")]
    pub fn init(&mut self, terrain: Rc<dyn TerrainRenderTerrain>, host: &dyn TerrainViewInitHost) -> bool {
        if !with_view_statics(|s| s.inited) {
            static_init();
        }
        if self.is_initialized {
            return false;
        }
        self.is_initialized = true;
        if !self.display_grid_read {
            let g = host.preferences_display_grid();
            with_view_statics(|s| s.display_grid = g);
        }
        if self.city.is_none() {
            self.city = ctx().try_city();
        }
        if self.terrain_render.is_none() {
            self.terrain = Some(terrain.clone());
            self.terrain_render = Some(terrain.clone());
        }
        if self.water.is_none() {
            self.water = Some(host.surface_water());
        }
        let t = self.render_terrain();
        let (cx, cz) = (t.cell_count_x(), t.cell_count_z());
        self.set_terrain_size(cx, cz);
        let ty = t.terrain_type();
        with_view_statics(|s| {
            change_terrain_type(s, ty);
            s.geom.cur_rotation = 4;
            s.geom.cur_zoom = 5;
        });
        let city = ctx().try_city();
        if self.zone_manager.is_none() {
            self.zone_manager = city.as_ref().expect("SL::spCity").get_zone_manager();
        }
        if self.lot_manager.is_none() {
            self.lot_manager = city.as_ref().expect("SL::spCity").get_lot_manager();
        }
        if self.selected_area.is_none() {
            let a = Rc::new(RefCell::new(SelectedTerrainArea::new()));
            self.selected_area = Some(a.clone());
            self.selected_area_view =
                Some(crate::terrain_selection_view::SelectedTerrainAreaViewObject::new(a.clone()));
            a.borrow_mut().init(terrain.as_terrain());
        }
        if self.water_ripple.is_none() {
            let r = crate::water_ripple::WaterRippleEffect::new();
            self.water_ripple = Some(r.clone());
            r.init();
        }
        let mut managers = Vec::with_capacity(4);
        for i in 0..4 {
            let m = crate::overlay_manager::OverlayManager::new();
            self.overlay_managers[i] = Some(m.clone());
            managers.push(m);
        }
        let view = host.terrain_view();
        for (m, (a, b)) in managers.iter().zip([(false, false), (false, true), (true, false), (true, true)]) {
            m.init(view.clone(), a, b);
        }
        let whole = with_view_statics(|s| GridRect {
            x1: 0,
            y1: 0,
            x2: s.geom.size.cell_count_x.cast_signed(),
            y2: s.geom.size.cell_count_z.cast_signed(),
        });
        self.obtain_height_field_info(&whole);
        self.obtain_water_surface_info(&whole);
        self.set_lighting_update_rect(Some(&whole));
        let cz = with_view_statics(|s| s.geom.size.cell_count_z).cast_signed();
        if cz > 0 {
            let mut dirty = TEX_SPAN_INFO_DIRTY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            for i in 0..cz.wrap::<usize>() {
                dirty[i] = true;
            }
        }
        self.set_triangle_indices_for_all_rows();
        with_view_statics(|s| {
            let n = s.geom.size.vertex_count_x.wrapping_mul(s.geom.size.cell_count_z).cast_signed();
            if n > 0 {
                // memset(sAllLevelCellIndices, 0, 2 * n): `(n + max(~n, -2)) << 1) + 4`.
                for v in s.geom.indices.all_level_cell_indices.iter_mut().take(n.wrap::<usize>()) {
                    *v = 0;
                }
            }
            let cz = s.geom.size.cell_count_z as usize;
            if let Some(q) = s.geom.level_cell_quads.as_mut() {
                for v in q.iter_mut().take(cz) {
                    v.clear();
                }
            }
            if let Some(q) = s.geom.level_cell_infos.as_mut() {
                for v in q.iter_mut().take(cz) {
                    v.clear();
                }
            }
        });
        if host.has_ms2() {
            for &m in INIT_NOTIFICATIONS.ids() {
                host.ms2_add_notification(m);
            }
        }
        if host.has_renderer() {
            use TerrainInitViewObject as O;
            host.renderer_add_view_object(O::TerrainView, 0, 0);
            host.renderer_add_view_object(O::Overlay(0), 2, 0);
            host.renderer_add_view_object(O::TerrainView, 2, 1000);
            host.renderer_add_view_object(O::Overlay(1), 2, 1100);
            host.renderer_add_view_object(O::SelectedArea, 5, 1000);
            host.renderer_add_view_object(O::Overlay(2), 5, 1000);
            if self.water_ripple.is_some() {
                host.renderer_add_view_object(O::WaterRipple, 5, 1100);
            }
            if self.water_wave.is_some() {
                host.renderer_add_view_object(O::Fb0, 5, 1100);
            }
            host.renderer_add_view_object(O::Overlay(3), 5, 1100);
        }
        let nv = with_view_statics(|s| s.geom.size.num_vertices) as usize;
        {
            let mut wp = lock_points(&WATER_POINTS);
            for p in wp.iter_mut().take(nv) {
                p.color[3] = 0;
            }
        }
        let factory = with_view_statics(|s| s.texture_binding_factory.clone())
            .expect("cSTETerrainView3D::spTextureBindingFactory");
        self.grid_texture = None;
        let b = factory.get_binding_by_id(GRID_TEXTURE_ID);
        self.grid_texture = b;
        true
    }
}

/// The SL services that shutdown uses (`SL::spRenderer`, `SL::spMS2`, `SL::spPreferences`), as the view calls them. This is the counterpart of init's [`TerrainViewInitHost`]. The game reads them from the context ([`SlTerrainViewShutdownHost`]). A unit test may install its own host (`set_terrain_view_shutdown_host`, test builds only).
pub trait TerrainViewShutdownHost {
    /// `SL::spRenderer` != 0.
    fn has_renderer(&self) -> bool;
    /// Removes the view object from the renderer. The overlays and the selected area
    /// are removed even when null (the original passes a null-checked `p + 8` and the selected
    /// area's face without testing).
    /// `view` is the view shutting down.
    fn renderer_remove_view_object(&self, view: &TerrainView3D, obj: TerrainInitViewObject);
    /// `SL::spMS2` != 0.
    fn has_ms2(&self) -> bool;
    fn ms2_remove_notification(&self, view: &TerrainView3D, msg: u32);
    /// `SL::spPreferences` != 0.
    fn has_preferences(&self) -> bool;
    /// Writes the grid-display flag into the preferences service's byte.
    fn set_preferences_display_grid(&self, on: bool);
}

#[cfg(test)]
thread_local! {
    static SHUTDOWN_HOST: RefCell<Option<Rc<dyn TerrainViewShutdownHost>>> = const { RefCell::new(None) };
}

/// A unit test's own Shutdown services (None: the context's, [`SlTerrainViewShutdownHost`]).
#[cfg(test)]
pub fn set_terrain_view_shutdown_host(h: Option<Rc<dyn TerrainViewShutdownHost>>) {
    SHUTDOWN_HOST.with(|s| *s.borrow_mut() = h);
}

/// The Shutdown services: the context's SL slots, read at each call as the original's globals.
fn shutdown_host() -> Rc<dyn TerrainViewShutdownHost> {
    #[cfg(test)]
    if let Some(h) = SHUTDOWN_HOST.with(|s| s.borrow().clone()) {
        return h;
    }
    Rc::new(SlTerrainViewShutdownHost)
}

/// The SL services of shutdown are read at each call, from the context slots `SL::spRenderer`, `SL::spMS2` and `SL::spPreferences`. Nothing they do borrows the view (shutdown holds it mutably). The renderer and the message server only compare and drop the `Rc`s they hold, and the faces come from the view's `com` (`Weak`).
pub struct SlTerrainViewShutdownHost;

impl SlTerrainViewShutdownHost {
    /// The view object that Init gave the renderer for `obj`: the view's view-object face, the
    /// water ripple, the overlay managers and the selected area's face. An entry is never created,
    /// so Init never added it: removing it does nothing.
    fn view_object(
        view: &TerrainView3D,
        obj: TerrainInitViewObject,
    ) -> Option<Rc<dyn av_iface::ViewObject3DInterface>> {
        use TerrainInitViewObject as O;
        match obj {
            O::TerrainView => view.com.upgrade().map(|c| c as Rc<dyn av_iface::ViewObject3DInterface>),
            O::WaterRipple => view.water_ripple.clone().map(|w| w as Rc<dyn av_iface::ViewObject3DInterface>),
            O::Overlay(i) => view.overlay_managers[i].clone().map(|m| m as Rc<dyn av_iface::ViewObject3DInterface>),
            O::SelectedArea => view.selected_area_view.clone().map(|a| a as Rc<dyn av_iface::ViewObject3DInterface>),
            O::Fb0 => None,
        }
    }
}

impl TerrainViewShutdownHost for SlTerrainViewShutdownHost {
    fn has_renderer(&self) -> bool {
        ctx().try_renderer().is_some()
    }
    fn renderer_remove_view_object(&self, view: &TerrainView3D, obj: TerrainInitViewObject) {
        let Some(o) = Self::view_object(view, obj) else { return };
        if let Some(r) = ctx().try_renderer() {
            r.remove_view_object(Some(&o));
        }
    }
    fn has_ms2(&self) -> bool {
        ctx().try_ms2().is_some()
    }
    /// The view's message target face is its COM object (`com`); a view whose COM object is
    /// gone (the destructor's Shutdown) is in no notification list (the message service holds its
    /// targets).
    fn ms2_remove_notification(&self, view: &TerrainView3D, msg: u32) {
        let Some(c) = view.com.upgrade() else { return };
        let t = c as framework::message2::TargetRef;
        if let Some(ms2) = ctx().try_ms2() {
            ms2.remove_notification(&t, msg);
        }
    }
    fn has_preferences(&self) -> bool {
        ctx().try_preferences().is_some()
    }
    /// Writes the grid-display flag into the preferences service's byte.
    fn set_preferences_display_grid(&self, on: bool) {
        if let Some(p) = ctx().try_preferences() {
            p.bytes_mut()[1] = u8::from(on);
        }
    }
}

/// The 6 messages that shutdown removes from `SL::spMS2`, in this order. This is not the order in which init subscribes.
pub const SHUTDOWN_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::RectChangedB,
    msg::TerrainEditA,
    msg::ZoneNotification,
    msg::PostViewZoom,
    msg::PostViewRotate,
    msg::LightingChanged,
];

impl TerrainView3D {
    /// Shuts the view down. Only runs if the view is still initialised, and clears that flag.
    /// Through the renderer, removes the 4 overlay objects, the two water objects (if not null), the selected-area object and the view itself. Through the message server, removes the 6 notifications of `SHUTDOWN_NOTIFICATIONS`. If the overlay managers exist, shuts down all 4 (without checking the other 3) and then releases them, zeroing each one before its release. Then shuts down and releases the water wave, shuts down the water ripple and the selected-area, and releases the remaining handles one after another in a fixed order. Writes the grid-display flag to the preferences, and releases the grid texture binding last.
    /// Differences from the original: the services come from the registered `TerrainViewShutdownHost`. The terrain's two fields (`terrain`, `terrain_render`) are released together. A missing overlay manager panics here with `expect`, where the original would crash.
    pub fn shutdown(&mut self) {
        if !self.is_initialized {
            return;
        }
        self.is_initialized = false;
        let host = shutdown_host();
        let host = Some(&*host);
        if let Some(h) = host.filter(|h| h.has_renderer()) {
            use TerrainInitViewObject as O;
            for i in 0..4 {
                h.renderer_remove_view_object(self, O::Overlay(i));
            }
            if self.water_wave.is_some() {
                h.renderer_remove_view_object(self, O::Fb0);
            }
            if self.water_ripple.is_some() {
                h.renderer_remove_view_object(self, O::WaterRipple);
            }
            h.renderer_remove_view_object(self, O::SelectedArea);
            h.renderer_remove_view_object(self, O::TerrainView);
        }
        if let Some(h) = host.filter(|h| h.has_ms2()) {
            for &m in SHUTDOWN_NOTIFICATIONS.ids() {
                h.ms2_remove_notification(self, m);
            }
        }
        if self.overlay_managers[0].is_some() {
            for i in 0..4 {
                self.overlay_managers[i].as_ref().expect("cSTETerrainView3D+0xb8 cSTEOverlayManager").shutdown();
            }
            for i in 0..4 {
                drop(self.overlay_managers[i].take());
            }
        }
        if let Some(w) = self.water_wave.clone() {
            w.shutdown();
            drop(w);
            self.water_wave = None;
        }
        if let Some(r) = self.water_ripple.clone() {
            r.shutdown();
            drop(r);
            self.water_ripple = None;
        }
        if let Some(a) = self.selected_area.clone() {
            a.borrow_mut().shutdown();
            drop(a);
            self.selected_area = None;
            self.selected_area_view = None;
        }
        drop(self.zone_manager.take());
        drop(self.lot_manager.take());
        drop(self.water.take());
        drop(self.terrain.take());
        drop(self.terrain_render.take());
        drop(self.city.take());
        if let Some(h) = host.filter(|h| h.has_preferences()) {
            h.set_preferences_display_grid(with_view_statics(|s| s.display_grid));
        }
        drop(self.grid_texture.take());
    }
}

impl Drop for TerrainView3D {
    /// On drop, runs shutdown if the view is still initialised. The grid texture binding and the overlay managers are then released, here by dropping the fields.
    fn drop(&mut self) {
        if self.is_initialized {
            self.shutdown();
        }
        drop(self.grid_texture.take());
        for i in (0..4).rev() {
            drop(self.overlay_managers[i].take());
        }
    }
}

impl Default for TerrainView3D {
    fn default() -> Self {
        Self::new()
    }
}

// ================================================================================================
// R-O0-20b (refeitura): DrawTerrainMeshSubsetWithVertBufExtension*, StaticInit, StaticShutdown.
// ================================================================================================

/// Interface id of the vertex buffer extension, requested from the graphics driver when drawing a terrain mesh subset with the extension. It is the same id the extension lookup uses.
pub const IID_GDRIVER_VERTEX_BUFFER_EXTENSION: u32 = 0x09cd_86f9;

/// The vertex buffer extension interface as the mesh-subset drawing uses it: slots 3, 6, 8 and 10 of [`crate::vert_buf_extn::VertexBufferExtension`], plus slot 7, which that trait does not have.
pub trait TerrainVertexBufferExtension: crate::vert_buf_extn::VertexBufferExtension {
    /// Extends the open vertex mapping of `name` by `count` more vertices. The returned pointer continues the previous one; here the bytes stay in the same `Vec` given to `unlock`. Returns false for a null result.
    fn continue_vertices(&self, name: i32, count: i32) -> bool;
}
framework::interface_id!(dyn TerrainVertexBufferExtension = IID_GDRIVER_VERTEX_BUFFER_EXTENSION);

impl TerrainView3D {
    /// Shared body of the two mesh-subset draws (the drawing-frustum and view-frustum variants, which differ only in the row and column ranges they read). `rect` is (x1, y1, x2, y2) of the rectangle.
    /// First pass: draws the rows through the vertex buffer extension, with the terrain points as vertex data and all triangle indices of the whole city. Second: the quads of leveled cells (4 vertices of 32 bytes per cell) are accumulated in a buffer of the extension. The buffer is opened with `GetVertices`, extended with `ContinueVertices` while `(tri + 2n) * 3 <= sNumTriangleIndicesPerRow` (unsigned), then released and drawn with `ReleaseVertices` and `DrawPrimsIndexed` (primitive 0, `tri * 3` indices of the level-cell quad triangle indices, `32 * vertices` bytes). If `GetVertices` returns null, the row is skipped and the buffer stays closed.
    /// Differences: the ATI path (48-byte vertices with color in four floats) does not exist here, since the ATI fast-path check is always false in `ste_vert_buf_extn.rs`. The third argument of `GetVertices` is not meaningful with only two slots, so 0 is passed. The vertex pointer given to `DrawPrimsIndexed` is ignored by the primitive manager. No return value is produced, because no caller reads one. The interface query is not checked, and here it is `expect`.
    fn draw_terrain_mesh_subset_with_vbe(dc: &dyn TerrainRenderContext, rect: [i32; 4], rows: (i32, i32), view: bool) {
        use crate::vert_buf_extn as vb;
        if !vb::create_buffer() {
            return;
        }
        vb::STATE.with(|st| st.borrow_mut().vertex_data = vb::VertexData::Points(&POINTS));
        let all = with_view_statics(|s| s.shared_all_triangle_indices());
        vb::set_index_buffer(all, true);
        let (vx, vz, cx, nti) = with_view_statics(|s| {
            (
                s.geom.size.vertex_count_x.cast_signed(),
                s.geom.size.vertex_count_z.cast_signed(),
                s.geom.size.cell_count_x.cast_signed(),
                s.geom.indices.num_triangle_indices_per_row,
            )
        });
        let z0 = rect[1].max(0);
        let z_end = if vz > rect[3] { rect[3] } else { vz };
        let x0 = if rect[0] > 0 { rect[0] } else { 0 };
        let x_end = if vx > rect[2] { rect[2] } else { vx };
        let start = if z0 < rows.0 { rows.0 } else { z0 };
        let end = (if rows.1 <= z_end { rows.1 } else { z_end }).wrapping_sub(1);
        let mut row = start;
        while row < end {
            let r = row.wrap::<usize>();
            if let Some((col_start, col_end)) = terrain_row_columns(view, r) {
                let cs = if col_start >= x0 { col_start } else { x0 };
                let ce = if col_end <= x_end { col_end } else { x_end };
                let last = ce.wrapping_sub(1);
                if last > cs {
                    vb::draw_prims_indexed_using_vert_buf(row, cs, last);
                }
            }
            row += 1;
        }
        vb::flush_buffer();

        let driver = dc.driver();
        let ext = framework::concrete_slot::role_of::<dyn TerrainVertexBufferExtension, _>(&driver)
            .expect("QI 0x09cd86f9 of the cIGZGDriver (the original does not check)");
        let name = ext.gen_buffer(11);
        if start >= end {
            return;
        }
        let tri = with_view_statics(|s| s.geom.indices.level_cell_quad_tri_indices.clone());
        let mut buf: Option<Vec<u8>> = None;
        let mut num_verts: i32 = 0;
        let mut acc: u32 = 0;
        let mut row = start;
        while row < end {
            let r = row.wrap::<usize>();
            row += 1;
            let Some((col_start, col_end)) = terrain_row_columns(view, r) else { continue };
            let cs = if col_start < x0 { x0 } else { col_start };
            let ce = if col_end > x_end { x_end } else { col_end };
            if ce <= cs {
                continue;
            }
            let base = (r.trunc::<i32>()).wrapping_mul(cx.wrapping_add(1));
            let (a, b) = with_view_statics(|s| {
                let ix = &s.geom.indices.all_level_cell_indices;
                (ix[cs.wrapping_add(base).wrap::<usize>()], ix[ce.wrapping_add(base).wrapping_sub(1).wrap::<usize>()])
            });
            if b <= a {
                continue;
            }
            let n = i32::from(b - a);
            let nv = n.wrapping_mul(4);
            let nt = (n.cast_unsigned()).wrapping_mul(2);
            let mut appended = false;
            if let Some(data) = buf.as_ref() {
                let grown = nt.wrapping_add(acc);
                if grown.wrapping_mul(3) <= nti && ext.continue_vertices(name, nv) {
                    acc = grown;
                    appended = true;
                } else {
                    ext.unlock(name, data);
                    ext.draw_indexed(
                        name,
                        0,
                        acc.wrapping_mul(3).cast_signed(),
                        &tri,
                        0,
                        32i32.wrapping_mul(num_verts),
                    );
                }
            }
            if !appended {
                num_verts = 0;
                acc = nt;
                if !ext.lock(name, nv, 0) {
                    buf = None;
                    continue;
                }
                buf = Some(Vec::new());
            }
            // The vertex array support check has no effect in this port; it copies n * 128 bytes.
            let quads: Vec<ViewPoint> = with_view_statics(|s| {
                let q = &s.geom.level_cell_quads.as_ref().expect("sLevelCellQuads")[r];
                q[a as usize..b as usize].iter().flatten().copied().collect()
            });
            buf.as_mut().expect("aberto").extend_from_slice(&points_bytes(&quads));
            num_verts = num_verts.wrapping_add(nv);
        }
        if let Some(data) = buf {
            ext.unlock(name, &data);
            ext.draw_indexed(name, 0, acc.wrapping_mul(3).cast_signed(), &tri, 0, 32i32.wrapping_mul(num_verts));
        }
    }

    /// Draws the terrain mesh subset for the drawing frustum through the vertex buffer extension. Reads the drawing frustum's terrain rows and its column start/end and terrain-presence arrays. The vertex buffer extension statics live in `ste_vert_buf_extn.rs`.
    pub fn draw_terrain_mesh_subset_with_vert_buf_extension_in_draw_frustum(
        &self,
        dc: &dyn TerrainRenderContext,
        rect: [i32; 4],
    ) {
        Self::draw_terrain_mesh_subset_with_vbe(
            dc,
            rect,
            (self.draw_rows.terrain_start, self.draw_rows.terrain_end),
            false,
        );
    }

    /// Same as the drawing-frustum variant, but for the view frustum: reads the view frustum's rows and its view column arrays.
    pub fn draw_terrain_mesh_subset_with_vert_buf_extension_in_view_frustum(
        &self,
        dc: &dyn TerrainRenderContext,
        rect: [i32; 4],
    ) {
        Self::draw_terrain_mesh_subset_with_vbe(
            dc,
            rect,
            (self.view_rows.terrain_start, self.view_rows.terrain_end),
            true,
        );
    }
}

/// Callback `bool (*)(void*)` que `StaticInit` registra no app e `StaticShutdown` remove.
fn static_shutdown_callback(_data: *mut c_void) -> bool {
    static_shutdown()
}

/// Gets the image factory class object from the COM, as `ste_terrain.rs` does (interface id `0xa2ffb5d3`, class id `0x02ffbb60`). Returns None on failure.
fn gimex_factory_class_object() -> Option<Rc<dyn GimexFactoryInterface>> {
    ctx().create::<dyn GimexFactoryInterface>(CLSID_GZ_GIMEX_FACTORY)
}

/// Gradient buffers for the water box and the water color-depth gradient.
pub const WATER_BOX_GRADIENT_INSTANCE: u32 = 0xc9ef_b727;
pub const WATER_COLOR_DEPTH_GRADIENT_INSTANCE: u32 = 0x69ef_b6f8;
/// Instance ids of the water textures (`0x09187301 + i - 1`) and of the polluted water textures (`0x09187401 + i - 1`), for i in 0..5, and the instance id of the lot texture.
pub const WATER_SURFACE_TEXTURE_INSTANCE: u32 = 0x0918_7300;
pub const POLLUTED_WATER_SURFACE_TEXTURE_INSTANCE: u32 = 0x0918_7400;
pub const LOT_TEXTURE_BINDING_ID: u32 = 0x0912_220f;

/// Static initialisation, in this order: registers `StaticShutdown` on the game app, gets the image factory (failure: false), `ReadTuningParameters`, the texture binding factory, five terrain texture binding arrays each sized to the maximum terrain texture id, the driver of the graphics service (null: false), the 10 water textures, the gradients, the lot texture, and 256 sTextureSpansForRows/sTexSpanInfoDirty
/// entries.
/// Quirk kept deliberately: the height of sWaterColorDepthGradient is only read if sWaterColorDepthGradientHt is already non-zero, which it never is.
/// Unlike the original game, the texture binding factory is held in a shared slot; a null value panics via `expect` rather than being dereferenced. A null the game app likewise panics via `expect`.
pub fn static_init() -> bool {
    if with_view_statics(|s| s.inited) {
        return false;
    }
    ctx().sc4().register_shutdown_callback_function(Some(static_shutdown_callback), std::ptr::null_mut());
    let Some(gimex) = gimex_factory_class_object() else { return false };
    with_view_statics(|s| {
        s.gimex_factory = Some(gimex);
        read_tuning_parameters(s);
    });
    let factory = ctx().texture_binding_factory();
    let max = crate::terrain::with_read_statics_19d(|r| r.s_max_texture_id);
    with_view_statics(|s| {
        s.texture_binding_factory = Some(factory.clone());
        for z in 0..5 {
            s.terrain_texture_binding[z] = vec![None; max as usize];
        }
    });
    let Some(gs2) = ctx().try_gs2() else { return false };
    let Some(driver) = gs2.get_gdriver() else { return false };
    with_view_statics(|s| {
        s.driver = Some(driver);
        let mut key =
            PersistResourceKey { type_id: TERRAIN_TEXTURE_TYPE, group_id: TERRAIN_TEXTURE_GROUP, instance_id: 0 };
        for i in 0..5usize {
            key.instance_id = WATER_SURFACE_TEXTURE_INSTANCE.wrapping_add(i.trunc::<u32>());
            s.water_surface_texture[i] = factory.get_binding_by_key(&key);
            key.instance_id = POLLUTED_WATER_SURFACE_TEXTURE_INSTANCE.wrapping_add(i.trunc::<u32>());
            s.polluted_water_surface_texture[i] = factory.get_binding_by_key(&key);
        }
        s.water_box_gradient = get_buffer(s, WATER_BOX_GRADIENT_INSTANCE, 8);
        s.water_color_depth_gradient = get_buffer(s, WATER_COLOR_DEPTH_GRADIENT_INSTANCE, 8);
        if let Some(b) = &s.water_box_gradient {
            s.geom.water_box_gradient_ht = b.height().wrapping_sub(1);
        }
        if s.geom.water_color_depth_gradient_ht != 0 {
            let h = s
                .water_color_depth_gradient
                .as_ref()
                .expect("spWaterColorDepthGradient (the original calls through null)")
                .height();
            s.geom.water_color_depth_gradient_ht = h.wrapping_sub(1);
        }
        s.lot_texture_binding = factory.get_binding_by_id(LOT_TEXTURE_BINDING_ID);
        s.geom.texture_spans_for_rows.resize_with(256, Vec::new);
    });
    TEX_SPAN_INFO_DIRTY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).resize(256, false);
    with_view_statics(|s| s.inited = true);
    true
}

/// Static teardown. If static init has not run, returns true. Otherwise removes the callback from the game service, frees the terrain-size structures, and releases the gradients, glare mask, loaded textures, water and polluted-water textures, terrain texture binding arrays, lot texture, the 16 zone textures, the factories and the driver, in that order. Zeroes the counts. Always returns true.
pub fn static_shutdown() -> bool {
    if !with_view_statics(|s| std::mem::replace(&mut s.inited, false)) {
        return true;
    }
    ctx().sc4().unregister_shutdown_callback_function(Some(static_shutdown_callback), std::ptr::null_mut());
    with_view_statics(|s| {
        delete_terrain_size_specific_data_structures(s);
        s.water_color_depth_gradient = None;
        s.water_box_gradient = None;
        s.water_glare_mask_buf = std::ptr::null_mut();
        s.water_glare_mask = None;
        release_loaded_terrain_textures(s);
        for i in 0..5 {
            s.water_surface_texture[i] = None;
            s.polluted_water_surface_texture[i] = None;
            s.terrain_texture_binding[i] = Vec::new();
        }
        s.lot_texture_binding = None;
        for z in &mut s.zone_texture_binding {
            *z = None;
        }
        s.zone_textures_loaded = false;
        s.texture_binding_factory = None;
        s.gimex_factory = None;
        s.driver = None;
        s.geom.size.cell_count_x = 0;
        s.geom.size.cell_count_z = 0;
        s.geom.size.vertex_count_x = 0;
        s.geom.size.vertex_count_z = 0;
        s.geom.size.num_vertices = 0;
        s.geom.size.city_size_x = 0.0;
        s.geom.size.city_size_z = 0.0;
    });
    true
}

#[cfg(test)]
mod tests_draw_quads;

/// The subset draws read the frustum's columns row by row; their calls are those of the copying version.
#[cfg(test)]
mod tests_subset_rows;

// ---------------------------------------------------------------------------------------------
// TerrainView3D (card R-O0-20c): leveled cells (LevelCell/RemoveCellLevelling and the quads), the
// grid, the cheat command, the water color and the light/glare rectangles, Write.
// ---------------------------------------------------------------------------------------------

/// The four corners of a leveled cell, as records of the points at (col, row), (col, row + 1), (col + 1, row + 1) and (col + 1, row), with the cell's height. 128 bytes.
pub type CellQuad = [ViewPoint; 4];

/// Info for a leveled cell (8 bytes): the cell's column, then the leveled height.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct LevelCellInfo {
    pub col: u32,
    pub height: f32,
}

use framework::cast::*;
use framework::x86::cvttss2si;

/// atoi of the Mac's libc (`(int)strtol(s, 0, 10)`): spaces, sign and digits; strtol saturates at
/// `LONG_MIN/LONG_MAX` and the int keeps the low 32 bits.
fn c_atoi(s: &str) -> i32 {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r') {
        i += 1;
    }
    let neg = i < b.len() && b[i] == b'-';
    if i < b.len() && matches!(b[i], b'+' | b'-') {
        i += 1;
    }
    let mut v: i64 = 0;
    let mut sat = false;
    while i < b.len() && b[i].is_ascii_digit() {
        match v.checked_mul(10).and_then(|x| x.checked_add(i64::from(b[i] - b'0'))) {
            Some(x) => v = x,
            None => sat = true,
        }
        i += 1;
    }
    let v = if sat {
        if neg { i64::MIN } else { i64::MAX }
    } else if neg {
        v.wrapping_neg()
    } else {
        v
    };
    v.trunc::<i32>()
}

/// Like atof of the Mac's C library (strtod, correct rounding like Rust's `parse`): the longest
/// decimal prefix `[spaces][sign]digits[.digits][e[sign]digits]`. Unlike the original game, the
/// hex/inf/nan forms of strtod give 0 (the cheat command only receives decimal heights).
fn c_atof(s: &str) -> f64 {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r') {
        i += 1;
    }
    let start = i;
    if i < b.len() && matches!(b[i], b'+' | b'-') {
        i += 1;
    }
    let mut digits = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return 0.0;
    }
    let mut end = i;
    if i < b.len() && matches!(b[i], b'e' | b'E') {
        let mut j = i + 1;
        if j < b.len() && matches!(b[j], b'+' | b'-') {
            j += 1;
        }
        if j < b.len() && b[j].is_ascii_digit() {
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            end = j;
        }
    }
    s[start..end].parse::<f64>().unwrap_or(0.0)
}

/// Updates the leveled cell quads for [start, end) in `row`. Each quad copies the 4 corner points of its cell (found from the level-cell info's column), and the y of each corner becomes the leveled height. Does not use the view itself, only the statics.
pub fn update_level_cells_from_terrain(s: &mut ViewStatics, row: i32, start: i32, end: i32) {
    let vx = s.geom.size.vertex_count_x;
    let pts = lock_points(&POINTS);
    let quads = &mut s.geom.level_cell_quads.as_mut().expect("sLevelCellQuads")[row.wrap::<usize>()];
    let infos = &s.geom.level_cell_infos.as_ref().expect("sLevelCellInfos")[row.wrap::<usize>()];
    let base = vx.wrapping_mul(row.cast_unsigned());
    let mut i = start;
    while i < end {
        let info = infos[i.wrap::<usize>()];
        let c = info.col;
        let q = &mut quads[i.wrap::<usize>()];
        q[0] = pts[base.wrapping_add(c) as usize];
        q[1] = pts[vx.wrapping_add(base).wrapping_add(c) as usize];
        q[2] = pts[vx.wrapping_add(base).wrapping_add(c).wrapping_add(1) as usize];
        q[3] = pts[base.wrapping_add(c).wrapping_add(1) as usize];
        for p in q.iter_mut() {
            p.y = info.height;
        }
        i += 1;
    }
}

/// Updates the lighting of the leveled cell quads for [start, end) in `row`. Does nothing without a lighting manager. Otherwise, for each quad, takes the color from the lighting manager's `GetColor` at the middle of the cell diagonal (corner 0 + corner 2, halved), with normal (0, 1, 0), and writes it with alpha 255 into the 4 corners. Does not use the view itself.
pub fn update_level_cell_lighting(
    s: &mut ViewStatics,
    lighting: Option<&dyn LightingManagerInterface>,
    row: i32,
    start: i32,
    end: i32,
) {
    let Some(lm) = lighting else { return };
    let normal = Vector3 { x: 0.0, y: 1.0, z: 0.0 };
    if start >= end {
        return;
    }
    let quads = &mut s.geom.level_cell_quads.as_mut().expect("sLevelCellQuads")[row.wrap::<usize>()];
    let mut i = start;
    loop {
        let q = &mut quads[i.wrap::<usize>()];
        let sum_x = q[0].x + q[2].x;
        let sum_y = q[0].y + q[2].y;
        let sum_z = q[0].z + q[2].z;
        let pos = Vector3 { x: sum_x * 0.5f32, y: sum_y * 0.5f32, z: sum_z * 0.5f32 };
        let (mut r, mut g, mut b) = (0u8, 0u8, 0u8);
        lm.get_color_vector_normal_rgb(&pos, &normal, &mut r, &mut g, &mut b);
        for p in q.iter_mut() {
            p.color = [r, g, b, 255];
        }
        i += 1;
        if i == end {
            break;
        }
    }
}

impl TerrainView3D {
    /// Whether water glare is enabled.
    pub fn is_water_glare_enabled(&self) -> bool {
        self.is_water_glare_enabled
    }

    /// Whether the grid display flag is set.
    pub fn get_display_grid_flag(&self) -> bool {
        with_view_statics(|s| s.display_grid)
    }

    /// Sets whether water glare is enabled. If the value changes, the whole city is reset to the water color rectangle.
    pub fn set_water_glare_status(&mut self, on: bool) {
        if on == self.is_water_glare_enabled {
            return;
        }
        self.is_water_glare_enabled = on;
        self.set_water_color_update_rect(None);
    }

    /// Writes the view's state to the stream, if the stream has no error: the version as u16 1, then the grid display flag as a bool (written as a uint8). Returns true if the stream has no error.
    pub fn write(&self, stream: &dyn OStream) -> bool {
        if !stream.get_error() {
            stream.set_uint16(1);
            stream.set_uint8(u8::from(with_view_statics(|s| s.display_grid)));
        }
        !stream.get_error()
    }

    /// Levels the cell at (col, row) to `height`. Does nothing if (col, row) is outside [0, sVertexCountX) x [0, sVertexCountZ).
    /// If the cell is not yet leveled (its index entry equals col + 1), the row's indices from col + 1 through sCellCountX move up by one,
    /// and a zeroed quad and a level-cell info for col are inserted at that index. The height goes into the info, the quad is copied out of the points
    /// and filled from the lighting (`lighting` is the lighting manager, if any), the vertex is marked with flag 0x60, and the cell's triangles are rebuilt.
    /// Unlike the original game, with row == sCellCountZ this reads past the end of its arrays into foreign memory. Here it does nothing.
    pub fn level_cell(&mut self, col: i32, row: i32, height: f32, lighting: Option<&dyn LightingManagerInterface>) {
        let terrain = self.terrain.clone().expect("+0x40 terrain");
        with_view_statics(|s| {
            if col < 0
                || row < 0
                || s.geom.size.vertex_count_x <= col.cast_unsigned()
                || s.geom.size.vertex_count_z <= row.cast_unsigned()
            {
                return;
            }
            if row.cast_unsigned() >= s.geom.size.cell_count_z {
                return;
            }
            let cx = s.geom.size.cell_count_x;
            let row_base = cx.wrapping_add(1).wrapping_mul(row.cast_unsigned()) as usize;
            let ix = &mut s.geom.indices.all_level_cell_indices;
            let slot = i32::from(ix[row_base + col.wrap::<usize>()]);
            if slot == i32::from(ix[row_base + col.wrap::<usize>() + 1]) {
                let next_col = col.cast_unsigned() + 1;
                if next_col <= cx {
                    ix[row_base + next_col as usize] = (slot + 1).trunc::<u16>();
                    if cx > next_col {
                        let mut k = col.cast_unsigned() + 2;
                        let mut p = row_base + next_col as usize + 1;
                        loop {
                            ix[p] = ix[p].wrapping_add(1);
                            k += 1;
                            p += 1;
                            if cx < k {
                                break;
                            }
                        }
                    }
                }
                s.geom.level_cell_quads.as_mut().expect("sLevelCellQuads")[row.wrap::<usize>()]
                    .insert(slot.wrap::<usize>(), CellQuad::default());
                // l80.f4 is not initialized before the insert; the height is written right below.
                s.geom.level_cell_infos.as_mut().expect("sLevelCellInfos")[row.wrap::<usize>()]
                    .insert(slot.wrap::<usize>(), LevelCellInfo { col: col.cast_unsigned(), height: 0.0 });
            }
            s.geom.level_cell_infos.as_mut().expect("sLevelCellInfos")[row.wrap::<usize>()][slot.wrap::<usize>()]
                .height = height;
            update_level_cells_from_terrain(s, row, slot, slot + 1);
            update_level_cell_lighting(s, lighting, row, slot, slot + 1);
            let v = i64::from(
                s.geom
                    .size
                    .vertex_count_x
                    .wrapping_mul(row.cast_unsigned())
                    .wrapping_add(col.cast_unsigned())
                    .cast_signed(),
            );
            terrain.set_vertex_flags(v, terrain.vertex_flags(v) | 0x60);
            set_triangle_indices_for_cell(s, &*terrain, row, col);
        });
    }

    /// Removes the levelling of the cell at (col, row), if that cell is levelled. The row's indices from col + 1 through sCellCountX move down by 1, the cell's quad and info entries are removed from their vectors, the vertex loses 0x60 from its field, and the cell's triangles are rebuilt. For row == sCellCountZ this behaves differently from `level_cell`.
    pub fn remove_cell_levelling(&mut self, col: i32, row: i32) {
        let terrain = self.terrain.clone().expect("+0x40 terrain");
        with_view_statics(|s| {
            if col < 0
                || row < 0
                || s.geom.size.vertex_count_x <= col.cast_unsigned()
                || s.geom.size.vertex_count_z <= row.cast_unsigned()
            {
                return;
            }
            if row.cast_unsigned() >= s.geom.size.cell_count_z {
                return;
            }
            let cx = s.geom.size.cell_count_x;
            let row_base = cx.wrapping_add(1).wrapping_mul(row.cast_unsigned()) as usize;
            let ix = &mut s.geom.indices.all_level_cell_indices;
            let slot = ix[row_base + col.wrap::<usize>()];
            let next_idx = ix[row_base + col.wrap::<usize>() + 1];
            if slot == next_idx {
                return;
            }
            let next_col = col.cast_unsigned() + 1;
            if next_col <= cx {
                ix[row_base + next_col as usize] = next_idx.wrapping_sub(1);
                if cx > next_col {
                    let mut k = col.cast_unsigned() + 2;
                    let mut p = row_base + next_col as usize + 1;
                    loop {
                        ix[p] = ix[p].wrapping_sub(1);
                        k += 1;
                        p += 1;
                        if cx < k {
                            break;
                        }
                    }
                }
            }
            s.geom.level_cell_quads.as_mut().expect("sLevelCellQuads")[row.wrap::<usize>()].remove(slot as usize);
            s.geom.level_cell_infos.as_mut().expect("sLevelCellInfos")[row.wrap::<usize>()].remove(slot as usize);
            let v = i64::from(
                s.geom
                    .size
                    .vertex_count_x
                    .wrapping_mul(row.cast_unsigned())
                    .wrapping_add(col.cast_unsigned())
                    .cast_signed(),
            );
            terrain.set_vertex_flags(v, terrain.vertex_flags(v) & 0xff9f);
            set_triangle_indices_for_cell(s, &*terrain, row, col);
        });
    }

    /// Handles a cheat console command. The first argument is the command word, which is taken from the line and removed. `level x z h` with three remaining arguments calls `level_cell` with the parsed integers and a float height. `unlevel x z` with two remaining arguments calls `remove_cell_levelling`. Returns true when a command was handled; any other command, or no arguments, returns false. The `lighting` manager is passed on to `level_cell`.
    pub fn handle_cheat_command(
        &mut self,
        cmd: &mut framework::cmdline::CmdLine,
        lighting: Option<&dyn LightingManagerInterface>,
    ) -> bool {
        if cmd.argc().trunc::<i32>() <= 0 {
            return false;
        }
        let name = cmd.argv(0).unwrap_or("").to_string();
        cmd.erase_argument(0);
        let arg = |cmd: &framework::cmdline::CmdLine, i: usize| cmd.argv(i).unwrap_or("").to_string();
        if name.len() == 5 && name == "level" && cmd.argc().trunc::<i32>() == 3 {
            let x = c_atoi(&arg(cmd, 0));
            let z = c_atoi(&arg(cmd, 1));
            let h = c_atof(&arg(cmd, 2));
            self.level_cell(x, z, h.to_f32_lossy(), lighting);
            return true;
        }
        if name.len() == 7 && name == "unlevel" && cmd.argc().trunc::<i32>() == 2 {
            let x = c_atoi(&arg(cmd, 0));
            let z = c_atoi(&arg(cmd, 1));
            self.remove_cell_levelling(x, z);
            return true;
        }
        false
    }

    /// Recomputes the water surface colours from the water colour depth gradient, the water glare mask and render property 28. Without render properties, property 28 is treated as false.
    pub fn set_color_of_water_surface(&mut self) {
        let (grad, glare) = with_view_statics(|s| (s.water_color_depth_gradient.clone(), s.water_glare_mask.clone()));
        let rp = ctx().try_render_properties().is_some_and(|p| p.bool_value(28));
        let pixel = |x: u32, y: u32| grad.as_ref().expect("spWaterColorDepthGradient").get_pixel(x, y);
        match &glare {
            None => self.set_color_of_water_surface_with(rp, &pixel, None),
            Some(b) => {
                let (w, h, px) =
                    (|| b.width().cast_signed(), || b.height().cast_signed(), |x: u32, y: u32| b.get_pixel(x, y));
                self.set_color_of_water_surface_with(rp, &pixel, Some(GlareMask { width: &w, height: &h, pixel: &px }));
            }
        }
    }
}

/// Máscara de brilho da água (water glare mask), como `SetColorOfWaterSurface` a chama: largura
/// (Width), altura (Height) e `GetPixel`.
pub struct GlareMask<'a> {
    pub width: &'a dyn Fn() -> i32,
    pub height: &'a dyn Fn() -> i32,
    pub pixel: &'a dyn Fn(u32, u32) -> u32,
}

/// Where a water vertex reads the water glare mask: its place on a vertex grid, and that grid's cell and vertex
/// counts (the mask is stretched over the grid).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlareSpot {
    pub vertex: [i32; 2],
    pub cells: [i32; 2],
    pub vertices: [u32; 2],
}

/// Where vertex `(x, z)` of a terrain of `size` reads the water glare mask. The open city (no `frame`) reads it at
/// the vertex itself, on its own grid.
///
/// This exists only in Avenue, live only: a render-only terrain (a neighbouring city of the region, `shift` and
/// `frame` being its [`TerrainGeometry::uv_shift`] and [`TerrainGeometry::uv_frame_size`]) reads it at the open
/// city's vertex on the same world point, on the open city's grid, held at the open city's edges. Its seam vertices
/// then glare exactly as the open city's edge vertices do, and the rest of it keeps the edge's glare, so the water's
/// brightness runs on across the seam instead of restarting from the neighbour's own corner.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
pub fn glare_spot(size: &TerrainSize, shift: [f32; 2], frame: Option<[f32; 2]>, x: i32, z: i32) -> GlareSpot {
    let own = GlareSpot {
        vertex: [x, z],
        cells: [size.cell_count_x.cast_signed(), size.cell_count_z.cast_signed()],
        vertices: [size.vertex_count_x, size.vertex_count_z],
    };
    let Some(frame) = frame else { return own };
    if size.cell_count_x == 0 || size.cell_count_z == 0 {
        return own;
    }
    let cell_m = [size.city_size_x / size.cell_count_x as f32, size.city_size_z / size.cell_count_z as f32];
    let axis = |i: usize, v: i32| {
        let cells = (frame[i] / cell_m[i]).round() as i32;
        let at = ((v as f32 * cell_m[i] + shift[i]) / cell_m[i]).round() as i32;
        (at.clamp(0, cells), cells)
    };
    let ((ax, cx), (az, cz)) = (axis(0, x), axis(1, z));
    GlareSpot { vertex: [ax, az], cells: [cx, cz], vertices: [(cx + 1).cast_unsigned(), (cz + 1).cast_unsigned()] }
}

impl TerrainView3D {
    /// Fills the water surface vertex colours. `rp` is render property 28, `grad` is the gradient's pixel lookup, and `glare` is the water glare mask (None if absent).
    /// At night (night factor > 0) each channel uses the factor 1 - (1 - kWaterNightColorAdjustment[i]) * night. With no mask, nothing is done.
    /// Otherwise, for each vertex in `water_color_update_rect` (inclusive bounds), the colour is the gradient row at
    /// min(max((int)(kWaterDepthToColorGradientFactor * depth), 0), sWaterColorDepthGradientHt), multiplied by the night factors.
    /// By day, with glare on and property 28 off, it is instead blended with white by the mask byte at the position rotated by sCurRotation.
    /// RGB is stored in the bytes after the first twelve of each sWaterPoints vertex, and alpha in the last byte.
    /// Alpha is 255 at kWaterDepthForMaxAlpha, kWaterMinAlpha for depths down to 0, and otherwise depth * (255 - min) / max + min, rounded via the 12582912.0f trick. With property 28 set, the rectangle's alpha stays 255.
    /// The update flag is set to 1. The alpha loop steps 32 bytes per vertex, sets the alpha byte, and covers x1..=x2 inclusive for each row y1..=y2.
    pub fn set_color_of_water_surface_with(
        &mut self,
        rp: bool,
        grad: &dyn Fn(u32, u32) -> u32,
        glare: Option<GlareMask<'_>>,
    ) {
        let night = f32::from_bits(self.night_factor_bits.cast_unsigned());
        let is_night = night > 0.0f32;
        let no_glare = !self.is_water_glare_enabled;
        let (adj, max_depth, min_alpha, factor, grad_ht, size, shift, frame, rot) = with_view_statics(|s| {
            (
                s.water_night_color_adjustment,
                s.water_depth_for_max_alpha,
                s.water_min_alpha,
                s.water_depth_to_color_gradient_factor,
                s.geom.water_color_depth_gradient_ht,
                s.geom.size,
                s.geom.uv_shift,
                s.geom.uv_frame_size,
                s.geom.cur_rotation,
            )
        });
        let vx = size.vertex_count_x;
        // l68: only read at night.
        let mut l68 = [0f32; 3];
        if is_night {
            for i in 0..3 {
                let night_term = (1.0f32 - adj[i]) * night;
                l68[i] = 1.0f32 - night_term;
            }
        }
        let Some(glare) = glare else { return };
        let depth_max = max_depth;
        let alpha_scale = if depth_max > 0.0f32 { f32::from(!min_alpha) / depth_max } else { 1.0f32 };
        let mask_w = (glare.width)();
        let mask_h = (glare.height)();
        let water = self.water.clone().expect("+0x48 water");
        let r = self.water_color_update_rect;
        let mut pts = lock_points(&WATER_POINTS);
        let mut y = r.y1;
        if y <= r.y2 {
            let flat_alpha = rp || is_night || no_glare;
            let x_max = mask_w.wrapping_sub(1);
            let y_max = mask_h.wrapping_sub(1);
            loop {
                let mut x = r.x1;
                if x <= r.x2 {
                    loop {
                        let idx = (vx.cast_signed()).wrapping_mul(y).wrapping_add(x);
                        let depth = water.water_depth(i64::from(idx));
                        let scaled = factor * depth;
                        let mut row = cvttss2si(scaled);
                        if row < 0 {
                            row = 0;
                        }
                        let mut row_idx = grad_ht;
                        if row.cast_unsigned() <= row_idx {
                            row_idx = row.cast_unsigned();
                        }
                        let pixel = grad(0, row_idx);
                        let mut red = f32::from((pixel >> 16).trunc::<u8>());
                        let mut green = f32::from((pixel >> 8).trunc::<u8>());
                        let mut blue = f32::from(pixel.trunc::<u8>());
                        if night > 0.0f32 {
                            red *= l68[0];
                            green *= l68[1];
                            blue *= l68[2];
                        } else {
                            let spot = glare_spot(&size, shift, frame, x, y);
                            let ([gx, gy], [cx, cz], [gvx, gvz]) = (spot.vertex, spot.cells, spot.vertices);
                            let (alpha, mask_val) = match rot {
                                0 => (gx, gy),
                                1 => (gy, cz.wrapping_sub(gx)),
                                2 => (cx.wrapping_sub(gx), cz.wrapping_sub(gy)),
                                3 => (cx.wrapping_sub(gy), gx),
                                _ => (0, 0),
                            };
                            let mut mask_x = (mask_val.wrapping_mul(y_max).cast_unsigned() / gvz).cast_signed();
                            let mut rot_x = (alpha.wrapping_mul(x_max).cast_unsigned() / gvx).cast_signed();
                            if !flat_alpha {
                                if rot_x > x_max {
                                    rot_x = x_max;
                                }
                                if mask_x > y_max {
                                    mask_x = y_max;
                                }
                                let rot_z = (glare.pixel)(rot_x.cast_unsigned(), mask_x.cast_unsigned()).trunc::<u8>();
                                let blend = f32::from(rot_z) / 255.0f32;
                                let offset = 1.0f32 - blend;
                                let stride = blend * 255.0f32;
                                red = red * offset + stride;
                                green = green * offset + stride;
                                blue = offset * blue + stride;
                            }
                        }
                        let p = &mut pts[i64::from(idx).wrap::<usize>()];
                        p.color[0] = cvttss2si(red).trunc::<u8>();
                        p.color[1] = cvttss2si(green).trunc::<u8>();
                        p.color[2] = cvttss2si(blue).trunc::<u8>();
                        p.color[3] = if depth >= max_depth {
                            255
                        } else if depth <= 0.0f32 {
                            min_alpha
                        } else {
                            let vertex_x = f32::from(min_alpha);
                            let vertex_z = depth * alpha_scale + vertex_x + 12_582_912.0f32;
                            vertex_z.to_bits().trunc::<u8>()
                        };
                        let more = x < r.x2;
                        x += 1;
                        if !more {
                            break;
                        }
                    }
                }
                let more = y < r.y2;
                y += 1;
                if !more {
                    break;
                }
            }
        }
        if rp {
            let mut byte_idx = r.y1;
            if byte_idx <= r.y2 {
                loop {
                    let base = (vx.cast_signed()).wrapping_mul(byte_idx);
                    let mut c = r.x1;
                    while c <= r.x2 {
                        pts[i64::from(base.wrapping_add(c)).wrap::<usize>()].color[3] = 255;
                        c += 1;
                    }
                    let more = byte_idx < r.y2;
                    byte_idx += 1;
                    if !more {
                        break;
                    }
                }
            }
        }
        self.water_color_rect_empty = true;
    }
}

#[cfg(test)]
mod tests_level_cell;

// ---------------------------------------------------------------------------------------------
// J1-F-app: the COM object of TerrainView3D (COM_CreateTerrainView3D, the interface lookup).
// ---------------------------------------------------------------------------------------------

/// The view that the COM layer hands out: the view's methods take `&mut self`, so the
/// object lives in a `RefCell` and this is its COM face (what the terrain keeps as
/// `terrain_view_com`, next to the `terrain_view` it calls).
pub struct TerrainView3DCom {
    pub view: Rc<RefCell<TerrainView3D>>,
}

impl TerrainView3DCom {
    /// Allocates a 0x140-byte object, constructs it with [`TerrainView3D::new`], and returns its TerrainViewInterface interface face at offset 0x18. The class-object query also resolves this face.
    pub fn new() -> Rc<Self> {
        Self::wrap(Rc::new(RefCell::new(TerrainView3D::new())))
    }

    /// The COM face of an existing view. The first wrapper becomes the view's `com` (later ones,
    /// such as `GetView`'s temporary face, leave a living one alone); a view borrowed right now
    /// keeps what it has (`try_borrow_mut`: never a borrow panic here).
    pub fn wrap(view: Rc<RefCell<TerrainView3D>>) -> Rc<Self> {
        let com = Rc::new_cyclic(|me: &std::rc::Weak<TerrainView3DCom>| {
            if let Ok(mut v) = view.try_borrow_mut()
                && v.com.strong_count() == 0
            {
                v.com = me.clone();
            }
            TerrainView3DCom { view }
        });
        VIEW_COMS.with(|s| s.publish(&com));
        framework::concrete_slot::publish_role(&(com.clone() as Rc<dyn av_iface::TerrainViewInterface>));
        framework::concrete_slot::publish_role(&(com.clone() as Rc<dyn av_iface::ViewObject3DInterface>));
        com
    }

    /// This exists only in Avenue: the face of a neighbouring city's render-only view. It is published nowhere and
    /// does not become the view's own `com`, so no lookup of the open city's views can reach it.
    pub fn unpublished(view: Rc<RefCell<TerrainView3D>>) -> Rc<Self> {
        Rc::new(TerrainView3DCom { view })
    }

    /// The wrapper behind a terrain-view interface handle, read from this crate's typed slot: the
    /// overlay managers draw through the view itself. None for a view this crate did not create (a
    /// test double).
    pub fn concrete(v: &Rc<dyn av_iface::TerrainViewInterface>) -> Option<Rc<TerrainView3DCom>> {
        VIEW_COMS.with(|s| s.get(v))
    }
}

thread_local! {
    /// The view wrappers this crate created, kept typed next to the interface the terrain hands out.
    static VIEW_COMS: av_iface::concrete_slot::ConcreteSlot<TerrainView3DCom> =
        const { av_iface::concrete_slot::ConcreteSlot::new() };
}

/// interface answers the class's own IID with `this` as the class object.
impl framework::object::InterfaceId for TerrainView3DCom {
    const IID: u32 = CLSID_TERRAIN_VIEW3D;
}
framework::role_slot!(TerrainView3DCom);

impl Object for TerrainView3DCom {
    // The faces answered by the interface lookup are listed here; the class's own IID is the one missing from that list. AddRef and Release forward to the base unknown's count with no side effect of their own.
    framework::interfaces! { TerrainView3DCom {
        dyn Serializable,
        dyn framework::message2::MessageTarget2Interface,
        dyn av_iface::TerrainViewInterface,
        dyn av_iface::ViewObject3DInterface,
        struct TerrainView3DCom,
        dyn Object,
    } }
}

impl av_iface::ViewObject3DInterface for TerrainView3DCom {
    /// Updates the view via [`TerrainView3D::update`], using the draw context the 3D renderer provides.
    fn update(&self, draw_context: &av_iface::DrawContext) -> bool {
        let dc: &::av_iface::DrawContext = draw_context;
        self.view.borrow_mut().update(dc)
    }
    /// Picks against the terrain via [`TerrainView3D::pick4`].
    fn pick(
        &self,
        ray_start: &av_iface::Vector3,
        ray_end: &av_iface::Vector3,
        _a2: Option<&av_iface::DrawContext>,
        out_hit_point: Option<&mut [f32; 3]>,
    ) -> bool {
        self.view.borrow().pick4(
            &[ray_start.x, ray_start.y, ray_start.z],
            &[ray_end.x, ray_end.y, ray_end.z],
            out_hit_point,
        )
    }
}

impl Serializable for TerrainView3DCom {
    /// Writes the view state to the stream via [`TerrainView3D::write`].
    fn write(&self, s: &dyn OStream) -> bool {
        self.view.borrow().write(s)
    }
    /// Reads the view state from the stream via [`TerrainView3D::read`].
    fn read(&self, s: &dyn IStream) -> bool {
        self.view.borrow_mut().read(s)
    }
    /// Returns this class's CLSID.
    fn get_gzclsid(&self) -> u32 {
        self.view.borrow().get_gz_clsid()
    }
}

impl framework::message2::MessageTarget2Interface for TerrainView3DCom {
    /// Handles an incoming message via [`TerrainView3D::do_message`].
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        self.view.borrow_mut().do_message(&**msg)
    }
}

impl av_iface::TerrainViewInterface for TerrainView3DCom {
    /// Pick variant with an additional boolean argument, implemented by [`TerrainView3D::pick`].
    fn pick(
        &self,
        ray_start: &av_iface::Vector3,
        ray_end: &av_iface::Vector3,
        _a2: Option<&av_iface::DrawContext>,
        out_hit_point: Option<&mut [f32; 3]>,
        clear_selection: bool,
    ) -> bool {
        self.view.borrow().pick(
            &[ray_start.x, ray_start.y, ray_start.z],
            &[ray_end.x, ray_end.y, ray_end.z],
            out_hit_point,
            clear_selection,
        )
    }
    /// Marks the given list of points with the given highlight colour and flag.
    fn mark_selected_points(
        &self,
        out_points: &mut Vec<GridPoint<i32>>,
        highlight_color_type: av_iface::TerrainHilightColorType,
        clear: bool,
    ) -> bool {
        self.view.borrow().mark_selected_cells(out_points, highlight_color_type.0, clear)
    }
    /// Marks the given rectangle with the given highlight colour and flag.
    fn mark_selected_rect(
        &self,
        out_rect: &mut GridRect<i32>,
        highlight_color_type: av_iface::TerrainHilightColorType,
        clear: bool,
    ) -> bool {
        self.view.borrow().mark_selected_rect(out_rect, highlight_color_type.0, clear)
    }
    /// Marks the given point with the given highlight colour and flag.
    fn mark_selected_point(
        &self,
        point: &GridPoint<i32>,
        highlight_color_type: av_iface::TerrainHilightColorType,
        clear: bool,
    ) -> bool {
        self.view.borrow().mark_selected_point(point, highlight_color_type.0, clear)
    }
    /// Marks a point with a textured resource identified by the given key, using the given highlight colour and flags.
    fn mark_selected_textured_point(
        &self,
        point: &GridPoint<i32>,
        key: &PersistResourceKey,
        colour: u8,
        is_selected: bool,
        hilight_color_type: av_iface::TerrainHilightColorType,
        overlay_alpha: u8,
        is_flagged: bool,
    ) -> bool {
        self.view.borrow().mark_selected_textured(
            point,
            key,
            colour,
            is_selected,
            hilight_color_type.0,
            overlay_alpha,
            is_flagged,
        )
    }
    /// Marks a point with a textured resource identified by the given key, combined using the given combiner operation.
    fn mark_selected_textured_point_combiner(
        &self,
        point: &GridPoint<i32>,
        key: &PersistResourceKey,
        rot: u8,
        flag_set: bool,
        value_combined: u32,
        op: av_iface::GDCombinerOp,
        is_flagged: bool,
    ) -> bool {
        self.view.borrow().mark_selected_textured_combiner(point, key, rot, flag_set, value_combined, op.0, is_flagged)
    }
    /// Clears all current selections.
    fn clear_current_selections(&self) {
        self.view.borrow().clear_current_selections();
    }
    /// Sets whether the cell cursor updates automatically.
    fn set_automatic_cell_cursor_update_status(&self, enabled: bool) -> bool {
        self.view.borrow_mut().set_automatic_cell_cursor_update_status(enabled)
    }
    /// Reports whether water glare is enabled.
    fn is_water_glare_enabled(&self) -> bool {
        self.view.borrow().is_water_glare_enabled()
    }
    framework::delegate! { to self.view.borrow_mut();
        /// Enables or disables water glare.
        fn set_water_glare_status(&self, glare_enabled: bool);
        /// Sets the optional rectangle whose lighting is to be updated.
        fn set_lighting_update_rect(&self, update_rect: Option<&GridRect<i32>>);
    }
    /// Draws a terrain quad with the given draw context.
    fn draw_terrain_quad(&self, draw_context: &av_iface::DrawContext, start_index: u32, end_index: u32) {
        let dc: &::av_iface::DrawContext = draw_context;
        self.view.borrow().draw_terrain_quad(dc, start_index, end_index);
    }
    /// Draws a textured terrain quad with the given draw context, texture coordinates and flags.
    fn draw_textured_terrain_quad(
        &self,
        draw_context: &av_iface::DrawContext,
        start_index: u32,
        end_index: u32,
        coordinates: &[av_iface::Vector2; 4],
        opacity: f32,
        is_flagged: bool,
    ) {
        let dc: &::av_iface::DrawContext = draw_context;
        let uv = [
            [coordinates[0].x, coordinates[0].y],
            [coordinates[1].x, coordinates[1].y],
            [coordinates[2].x, coordinates[2].y],
            [coordinates[3].x, coordinates[3].y],
        ];
        self.view.borrow().draw_textured_terrain_quad(dc, start_index, end_index, &uv, opacity, is_flagged);
    }
    /// Levels the given cell to the float height, using the lighting manager.
    fn level_cell(&self, x: i32, z: i32, height: f32) {
        let lm = ctx().try_lighting_manager();
        self.view.borrow_mut().level_cell(x, z, height, lm.as_deref());
    }
    /// Removes levelling from the cell at (col, row).
    fn remove_cell_levelling(&self, col: i32, row: i32) {
        self.view.borrow_mut().remove_cell_levelling(col, row);
    }
    /// Returns the overlay manager of the requested type, as its interface face.
    fn get_overlay_manager(
        &self,
        overlay_manager_type: av_iface::TerrainViewOverlayManagerType,
    ) -> Option<Rc<av_iface::OverlayManager>> {
        self.view.borrow().get_overlay_manager(overlay_manager_type.0)
    }
    /// Handles cheat console commands, passing the lighting manager to `level_cell`.
    fn handle_cheat_command(&self, command_line: &mut av_iface::CmdLine) -> bool {
        let lm = ctx().try_lighting_manager();
        self.view.borrow_mut().handle_cheat_command(command_line, lm.as_deref())
    }
    /// Returns whether the grid display is on.
    fn get_display_grid_flag(&self) -> bool {
        self.view.borrow().get_display_grid_flag()
    }
    /// Turns the grid display on or off.
    fn set_display_grid_flag(&self, on: bool) {
        self.view.borrow_mut().set_display_grid_flag(on);
    }
}

#[cfg(test)]
mod tests_grid_alpha_and_draw;

#[cfg(test)]
mod tests_draw_plumbing_info;

/// The zoom-change benchmark on a large city (ignored by default).
#[cfg(test)]
mod tests_zoom_bench;

#[cfg(test)]
mod tests_side_visible_range {
    use super::*;

    /// When `port_region_edges` sets vertical frustum edges (`edge1_dir = edge2_dir = [0, 1]`)
    /// during Classic VRAM capture or Free Camera, east/west city borders (`side = 1`, `side = 3`)
    /// run parallel to those edges (`dir = [0, ±city_size_z]`). `side_visible_range` must fall back
    /// to `[f.min_z, f.max_z]` instead of reusing stale `l80`/`l88` from `side = 0`.
    #[test]
    fn side_visible_range_uses_frustum_z_for_parallel_port_edges() {
        let f = TerrainFrustum {
            min_z: 0.0,
            max_z: 2048.0,
            edge1_origin: [0.0, 0.0],
            edge1_dir: [0.0, 1.0],
            edge2_origin: [2048.0, 0.0],
            edge2_dir: [0.0, 1.0],
            plane: [0.0, 1.0, 0.0, 1.0e30],
        };
        // Simulate `l80`/`l88` left over after `side = 0` (`z = 2048.0`).
        let mut l80 = [0.0f32, 2048.0];
        let mut l88 = [2048.0f32, 2048.0];
        // East border (`side = 1`): runs from z=2048 to z=0 along x=2048.
        let (start, end) =
            TerrainView3D::side_visible_range(&f, 1, [2048.0, 2048.0], [0.0, -2048.0], 128, 129, &mut l80, &mut l88);
        assert_eq!((start, end), (0, 128));
    }
}

#[cfg(test)]
mod tests_giant_terrain;

/// Index into the five-entry water surface texture table for `zoom`.
///
/// A render-only view keeps the sentinel zoom 5 (past the last table entry) until a draw context
/// selects a real zoom, so the index is clamped to the last entry instead of running off the table.
fn water_surface_zoom_index(zoom: i32) -> usize {
    zoom.clamp(0, 4).cast_unsigned() as usize
}

#[cfg(test)]
mod tests_idiomatic_w80 {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    /// Behaviour: the vertex records handed to the draw context are plain `Send + Sync` data. Why: their storage is shared with the driver by pointer, so they must hold no handles.
    #[test]
    fn vertex_records_are_send_sync() {
        assert_send_sync::<WaterBoxPoint>();
        assert_send_sync::<ViewPoint>();
    }

    /// Behaviour: the coloured-vertex buffer round-trips its six points and the pointer given to the driver addresses that same storage. Why: the draw reads the buffer through the pointer after `set_colored_verts`.
    #[test]
    fn colored_verts_round_trip_and_pointer_aliases_storage() {
        let mut v = [WaterBoxPoint { x: 0.0, y: 0.0, z: 0.0, color: [0; 4] }; 6];
        v[3] = WaterBoxPoint { x: 1.0, y: 2.0, z: 3.0, color: [1, 2, 3, 4] };
        set_colored_verts(&v);
        assert_eq!(colored_verts()[3].x, 1.0);
        let p = terrain_verts_ptr(TerrainVerts::Colored).cast::<WaterBoxPoint>();
        // SAFETY: the pointer addresses the thread-local buffer of six points, alive for the whole test.
        let third = unsafe { *p.add(3) };
        assert_eq!(third.color, [1, 2, 3, 4]);
    }

    /// Behaviour: the water surface texture index stays inside the five-entry table for every zoom, including the sentinel 5. Why: a render-only view keeps zoom 5 until a draw context selects one, and indexing with it panicked.
    #[test]
    fn water_surface_zoom_index_never_leaves_the_table() {
        assert_eq!(water_surface_zoom_index(0), 0);
        assert_eq!(water_surface_zoom_index(4), 4);
        assert_eq!(water_surface_zoom_index(5), 4);
        assert_eq!(water_surface_zoom_index(-1), 0);
    }
}
