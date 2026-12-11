//! What one terrain's mesh is made of, split from the state the terrain view shares between terrains.
//!
//! The view keeps its per-terrain data in [`TerrainGeometry`], installed in the module statics. The active city's
//! geometry is installed all the time. A render-only terrain (a neighbouring city of the region) owns its own
//! geometry and installs it only for the length of a draw, through a [`TerrainGeometryScope`]: the scope exchanges
//! the two in O(1) and puts the active city's back when it ends, even when the draw panics. The active city never
//! enters a scope, so its code path and its numbers are the same as without one.

use std::cell::Cell;
use std::sync::{Mutex, PoisonError};

use super::{
    BorderPoint, CellQuad, EDGE_MAP_WIDTH, FrustumCols, K_MEAN_CITY_EDGE_LAYER_HEIGHTS, LevelCellInfo, POINTS,
    TEX_SPAN_INFO_DIRTY, TTextureSpanInfo, VIEW_STATICS, ViewPoint, WATER_POINTS, WaterBoxPoint,
};

/// The size of a terrain, as the view lays out its vertex arrays.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TerrainSize {
    /// City size on the X and Z axes, in metres.
    pub city_size_x: f32,
    pub city_size_z: f32,
    /// Cell counts on the X and Z axes, vertex counts on the X and Z axes, and the total vertex count.
    pub cell_count_x: u32,
    pub cell_count_z: u32,
    pub vertex_count_x: u32,
    pub vertex_count_z: u32,
    pub num_vertices: u32,
}

/// The triangle index lists of a terrain's mesh.
#[derive(Clone, Debug, Default)]
pub struct TerrainIndexLists {
    /// Number of triangle indices per row, and the index arrays that hold them.
    pub num_triangle_indices_per_row: u32,
    pub triangle_indices: Vec<u16>,
    pub flipped_triangle_indices: Vec<u16>,
    pub all_triangle_indices: Vec<u16>,
    /// Immutable shared copy of `all_triangle_indices`, built on first draw and dropped whenever the list changes.
    pub(super) all_triangle_indices_shared: Option<std::rc::Rc<[u16]>>,
    pub level_cell_quad_tri_indices: Vec<u16>,
    pub all_level_cell_indices: Vec<u16>,
    /// This exists only in Avenue: the triangle indices of the edge walls along Z (sides 1 and 3), one column of
    /// 6 indices per cell along Z between that side's upper and lower lines of points. `triangle_indices` is laid out
    /// along X, which only fits these walls on a square terrain; it is used there, as the original does, and this
    /// list only on a terrain that is not square.
    pub z_side_triangle_indices: Vec<u16>,
}

impl TerrainIndexLists {
    /// The whole-terrain triangle index list as one shared immutable slice. It is copied once and reused by every
    /// draw until a cell's indices change or the terrain is resized.
    pub fn shared_all_triangle_indices(&mut self) -> std::rc::Rc<[u16]> {
        if let Some(shared) = &self.all_triangle_indices_shared {
            return std::rc::Rc::clone(shared);
        }
        let shared: std::rc::Rc<[u16]> = self.all_triangle_indices.as_slice().into();
        self.all_triangle_indices_shared = Some(std::rc::Rc::clone(&shared));
        shared
    }
}

/// This exists only in Avenue: which stretches of a terrain's four edges get the brown cross-section wall (the side
/// cliffs and the water box).
///
/// Each side holds one bit per 64-cell segment along the side, in the side's walk order (side 0: south, x
/// ascending; side 1: east, z descending; side 2: north, x descending; side 3: west, z ascending). A set bit draws
/// the wall on that segment. [`EdgeWallMask::ALL`], the default, draws every wall as the original does; a
/// neighbouring city of the region clears the segments that border another city so the region reads as one
/// landscape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdgeWallMask {
    /// One `u64` of segment bits per side.
    pub segments: [u64; 4],
}

impl EdgeWallMask {
    /// Every wall on every side: the original's look.
    pub const ALL: EdgeWallMask = EdgeWallMask { segments: [u64::MAX; 4] };
    /// No wall anywhere.
    pub const NONE: EdgeWallMask = EdgeWallMask { segments: [0; 4] };
    /// Cells per segment bit.
    pub const SEGMENT_CELLS: i32 = 64;

    /// This mask with every segment of `side` on or off.
    #[must_use]
    pub const fn with_side(mut self, side: usize, on: bool) -> EdgeWallMask {
        self.segments[side] = if on { u64::MAX } else { 0 };
        self
    }

    /// This mask with segment `segment` of `side` on or off.
    #[must_use]
    pub const fn with_segment(mut self, side: usize, segment: u32, on: bool) -> EdgeWallMask {
        let bit = 1u64 << segment;
        self.segments[side] = if on { self.segments[side] | bit } else { self.segments[side] & !bit };
        self
    }

    /// Whether the wall is drawn on walk cell `cell` of `side`.
    #[must_use]
    pub fn is_walled(&self, side: usize, cell: i32) -> bool {
        let segment = (cell / Self::SEGMENT_CELLS).clamp(0, 63);
        self.segments[side] & (1u64 << segment) != 0
    }
}

/// Whether bit `cell` of a per-cell bit set (64 cells per word) is set; a cell past its end is not.
#[must_use]
pub fn cell_bit(bits: &[u64], cell: i32) -> bool {
    usize::try_from(cell).is_ok_and(|c| bits.get(c / 64).is_some_and(|w| w & (1u64 << (c % 64)) != 0))
}

impl Default for EdgeWallMask {
    fn default() -> EdgeWallMask {
        EdgeWallMask::ALL
    }
}

/// Everything the terrain view keeps per terrain: what one city's mesh is made of.
///
/// While a geometry is installed in the module statics, its four vertex vectors (`points`, `water_points`,
/// `tex_span_dirty`, `mean_edge_layer_heights`) live in the module's `static` vectors, which raw-pointer users read,
/// and the fields here stay empty. A parked geometry (a render-only terrain's, outside its draw) holds them itself.
#[derive(Clone, Debug)]
pub struct TerrainGeometry {
    /// The terrain's size.
    pub size: TerrainSize,
    /// The zoom and rotation the terrain was last updated for, and the zoom and rotation its texture coordinates were
    /// last assigned for. They tell each terrain on its own when to relight and remap its textures.
    pub cur_zoom: i32,
    pub cur_rotation: i32,
    pub texture_zoom: i32,
    pub texture_rotation: i32,
    /// The terrain vertices, while parked.
    pub points: Vec<ViewPoint>,
    /// The water vertices, while parked.
    pub water_points: Vec<ViewPoint>,
    /// Dirty flags for the texture span info, one per row, while parked.
    pub tex_span_dirty: Vec<bool>,
    /// Mean heights of the city-edge layers, while parked.
    pub mean_edge_layer_heights: Vec<f32>,
    /// Per-row texture span info; each row holds a list of spans.
    pub texture_spans_for_rows: Vec<Vec<TTextureSpanInfo>>,
    /// The triangle index lists.
    pub indices: TerrainIndexLists,
    /// One list of cell quads and one of level-cell info per row of cells, allocated for the cell count in Z, in
    /// the order of the level-cell indices.
    pub level_cell_quads: Option<Vec<Vec<CellQuad>>>,
    pub level_cell_infos: Option<Vec<Vec<LevelCellInfo>>>,
    /// Border points indexed by edge and layer. Each holds two points per edge vertex.
    pub border_points: [[Vec<BorderPoint>; 3]; 4],
    /// Water box points, one list for each of the four edges.
    pub water_box_points: [Vec<WaterBoxPoint>; 4],
    /// Column bounds of the draw frustum and of the view frustum.
    pub draw: FrustumCols,
    pub view: FrustumCols,
    /// Starting vertex and step for each edge, set when the terrain size changes.
    pub vert_start: [i32; 4],
    pub vert_increment: [i32; 4],
    /// The last row of the water box gradient and of the water colour depth gradient.
    pub water_box_gradient_ht: u32,
    pub water_color_depth_gradient_ht: u32,
    /// Heights for the city edge layers: two layers of one displacement-map row of 257 values each. A terrain wider
    /// than that map reads it tiled, see [`super::ViewStatics::city_edge_layer_height`].
    pub city_edge_layer_heights: [Vec<f32>; 2],
    /// This exists only in Avenue, live only: which edge segments get the brown cross-section wall. All on for the
    /// active city.
    pub edge_walls: EdgeWallMask,
    /// This exists only in Avenue, live only: per side, one bit per walk cell (64 to a word, see [`cell_bit`]) where
    /// the wall is drawn although [`Self::edge_walls`] leaves its segment open: the cells where this terrain's edge
    /// stands above the neighbouring city's by a real step between the two saves, so the step shows its face
    /// instead of a crack. Empty for every side unless the region horizon found such a step.
    pub step_walls: [Vec<u64>; 4],
    /// This exists only in Avenue, live only: where this terrain's origin sits in the active city's world, in metres
    /// along X and Z. A render-only terrain's texture coordinates are those the active city's mapping gives at that
    /// world point, so the texture tiling runs on across the seam. Zero for the active city.
    pub uv_shift: [f32; 2],
    /// This exists only in Avenue, live only: the size (X, Z) of the city whose texture mapping a render-only terrain
    /// continues, which rotations 1 to 3 mirror around. `None` for the active city, which maps with its own size.
    pub uv_frame_size: Option<[f32; 2]>,
}

impl TerrainGeometry {
    /// An empty geometry, as the module starts.
    #[must_use]
    pub fn new() -> TerrainGeometry {
        TerrainGeometry {
            size: TerrainSize::default(),
            cur_zoom: 0,
            cur_rotation: 0,
            texture_zoom: 5,
            texture_rotation: 4,
            points: Vec::new(),
            water_points: Vec::new(),
            tex_span_dirty: Vec::new(),
            mean_edge_layer_heights: Vec::new(),
            texture_spans_for_rows: Vec::new(),
            indices: TerrainIndexLists::default(),
            level_cell_quads: None,
            level_cell_infos: None,
            border_points: Default::default(),
            water_box_points: Default::default(),
            draw: FrustumCols::default(),
            view: FrustumCols::default(),
            vert_start: [0; 4],
            vert_increment: [0; 4],
            water_box_gradient_ht: 0,
            water_color_depth_gradient_ht: 0,
            city_edge_layer_heights: [vec![0.0; EDGE_MAP_WIDTH], vec![0.0; EDGE_MAP_WIDTH]],
            edge_walls: EdgeWallMask::ALL,
            step_walls: Default::default(),
            uv_shift: [0.0; 2],
            uv_frame_size: None,
        }
    }

    /// An empty geometry for a render-only terrain. The values the view derives once from the game's tuning data
    /// (the gradient heights and the city edge layer heights) are copied from the installed geometry, so the
    /// render-only terrain's walls and water read the same tuning as the active city's.
    #[must_use]
    pub fn for_render_only() -> TerrainGeometry {
        let mut geom = TerrainGeometry::new();
        VIEW_STATICS.with(|cell| {
            let s = cell.borrow();
            geom.water_box_gradient_ht = s.geom.water_box_gradient_ht;
            geom.water_color_depth_gradient_ht = s.geom.water_color_depth_gradient_ht;
            geom.city_edge_layer_heights.clone_from(&s.geom.city_edge_layer_heights);
        });
        geom.mean_edge_layer_heights = lock(&K_MEAN_CITY_EDGE_LAYER_HEIGHTS).clone();
        geom
    }
}

impl Default for TerrainGeometry {
    fn default() -> TerrainGeometry {
        TerrainGeometry::new()
    }
}

thread_local! {
    /// How many [`TerrainGeometryScope`]s are open on this thread.
    static SCOPE_DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// While alive, `geom` is the terrain geometry the view draws; the previously installed one (the active city's) is
/// parked in its place and comes back when the scope drops, also on a panic.
///
/// Scopes do not nest: a render-only terrain is drawn from the active city's state, never from another render-only
/// terrain's. Debug builds assert it.
#[must_use = "the geometry is installed only while the scope is alive"]
pub struct TerrainGeometryScope<'a> {
    parked: &'a mut TerrainGeometry,
}

impl<'a> TerrainGeometryScope<'a> {
    /// Installs `geom` until the scope drops. While the scope is open `geom` holds the parked active geometry.
    pub fn enter(geom: &'a mut TerrainGeometry) -> TerrainGeometryScope<'a> {
        let depth = SCOPE_DEPTH.with(Cell::get);
        debug_assert_eq!(depth, 0, "a terrain geometry scope was entered inside another one");
        exchange(geom);
        SCOPE_DEPTH.with(|d| d.set(depth + 1));
        TerrainGeometryScope { parked: geom }
    }

    /// Whether a scope is open on this thread: a render-only terrain is being drawn.
    #[must_use]
    pub fn is_open() -> bool {
        SCOPE_DEPTH.with(Cell::get) != 0
    }
}

impl Drop for TerrainGeometryScope<'_> {
    fn drop(&mut self) {
        exchange(self.parked);
        SCOPE_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// Locks one of the module's static vectors, recovering it when a panic poisoned the lock.
fn lock<T>(m: &'static Mutex<Vec<T>>) -> std::sync::MutexGuard<'static, Vec<T>> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Swaps the installed geometry with `parked`. The installed geometry's vertex vectors live in the module statics and
/// a parked one holds its own, so the exchange is its own inverse: calling it twice restores everything.
fn exchange(parked: &mut TerrainGeometry) {
    VIEW_STATICS.with(|cell| {
        // Borrow first: a refused borrow panics before anything moved.
        let mut s = cell.borrow_mut();
        std::mem::swap(&mut s.geom, parked);
        let incoming = &mut s.geom;
        exchange_vec(&POINTS, &mut incoming.points, &mut parked.points);
        exchange_vec(&WATER_POINTS, &mut incoming.water_points, &mut parked.water_points);
        exchange_vec(&TEX_SPAN_INFO_DIRTY, &mut incoming.tex_span_dirty, &mut parked.tex_span_dirty);
        exchange_vec(
            &K_MEAN_CITY_EDGE_LAYER_HEIGHTS,
            &mut incoming.mean_edge_layer_heights,
            &mut parked.mean_edge_layer_heights,
        );
    });
}

/// After the geometry structs were swapped, `incoming` holds the vector of the geometry being installed and
/// `outgoing` the empty placeholder of the one leaving. Moves the incoming vector into the static and the static's
/// vector into the outgoing geometry, leaving the placeholder in the installed one.
fn exchange_vec<T>(m: &'static Mutex<Vec<T>>, incoming: &mut Vec<T>, outgoing: &mut Vec<T>) {
    std::mem::swap(incoming, outgoing);
    std::mem::swap(&mut *lock(m), outgoing);
}
