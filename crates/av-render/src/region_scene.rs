//! This exists only in Avenue: the other cities of the region drawn around the open city by the same terrain code,
//! each into its own retained GPU scene, for the `endless_horizon` mod's city backdrop.
//!
//! The game side ([`open_city`]) hands over every other city of the region as a [`TileDescriptor`] (where it lies,
//! how large it is, which of its edges are the outer edge of the region) and a channel on which a background thread
//! sends each city's saved records as it reads them. Once per drawn frame [`tick`] takes what arrived and, within a
//! time budget, builds a render-only terrain view for the nearest tiles still missing one. A tile is built from its
//! own saved altitudes, vertex flags and water. Along an edge it shares with another city, a vertex whose two saved
//! copies agree within the seam tolerance takes the seam owner's altitude, and both cities light the seam as one
//! terrain ([`seams`]); where the copies disagree nothing is moved or blended, so a legacy border that never matched
//! its neighbour shows its natural step. A tile already built is stitched again when a city it touches arrives.
//!
//! With the terrain view, each tile's saved buildings, roads, props, trees and lot textures are read with the game's
//! own occupant classes ([`TileOccupants`]); their models are made against the tile's own terrain and drawn with the
//! open city's model code, lit by the tile's own slopes, and at night every building is lit.
//!
//! Inside the city's full redraw the renderer calls [`draw_frame`], which captures each visible tile once per zoom,
//! rotation and day or night into its own region-tile slot of the retained-scene pool, and replays every captured
//! tile in one batch before the city's own scene. The tiles therefore cover the original's blue background grid
//! where the region has land, and the grid stays beyond the region's edge.
//!
//! The open city's own edge walls follow the region too: where another city borders it, its cross-section wall is
//! left out. Everything here is inert, and the open city draws exactly as the original's, while [`enabled`] is
//! false: with the mod off, with its city backdrop setting off, in deterministic runs and inside thumbnail and
//! readback scopes.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::{
    ModelInstanceInterface, OverlayManagerInterface, TerrainInterface, TerrainMapInterface, TerrainViewInterface,
};
use av_lib::placement_scene::{self, PlacementScene};
use av_region::region_tiles::TileSourceData;
use av_terrain::overlay_manager::{OverlayManager, with_s_random};
use av_terrain::surface_water::TWaterInfo;
use av_terrain::terrain::{MoistureLookup, RenderTerrainRecords, Terrain, TerrainApron, read_statics_19d, with_s_rand};
use av_terrain::terrain_view3_d::{
    EdgeWallMask, RenderOnlyTerrainView, TerrainRenderContext, TerrainView3D, with_s_rand_gen, with_view_statics,
};
use framework::cast::ToFloat as _;
use framework::random::Random;
use graphic::wgpu_driver::render::retained::{MAX_REGION_TILE_SLOTS, StaticSlotReplay, region_tile_slot_key};

use crate::lighting_manager::{LightingManager, TerrainLightSource, TileTerrainFrame, broadcast_night_factor};
use crate::model_maker::{KIND_NETWORK, ModelMaker};
use crate::render_3d::{PortStaticSceneDriver, RenderDrawContext, draw_model_list, port_columns, port_mul4};
use crate::view_utilities::{TileFrameGuard, ViewUtilities, enter_tile_frame};

mod occupants;
pub mod seams;
pub use occupants::{OccupantCounts, OccupantReader, TileOccupants, occupant_reader, set_occupant_reader};
use seams::CityHeights;

/// How long a frame may spend building tiles while the camera moves, on the frames that build at all
/// ([`MOVING_FRAMES_PER_BUILD`]).
pub const BUILD_BUDGET_MOVING: Duration = Duration::from_millis(3);
/// How long a frame may spend building tiles while the camera stands still.
pub const BUILD_BUDGET_STILL: Duration = Duration::from_millis(8);
/// While the camera moves, one drawn frame in this many may build a tile. One build takes far longer than a frame,
/// so building on every frame of a pan or a zoom made the whole move stutter; the tiles come in once the camera
/// stops, and a long move still fills in.
pub const MOVING_FRAMES_PER_BUILD: u32 = 12;
/// How long a frame may spend capturing tiles (at least one is captured whenever one is due).
pub const CAPTURE_BUDGET: Duration = Duration::from_millis(8);
/// How long the first frames after a city opens may spend building the touching neighbours' terrain views, so
/// they stand in the first frame. Only the touching neighbours get it ([`SceneCore::build_touching`]).
pub const INITIAL_BUILD_BUDGET: Duration = Duration::from_millis(200);
/// How long the first frames after a city opens may spend capturing the touching neighbours' scenes.
pub const INITIAL_CAPTURE_BUDGET: Duration = Duration::from_millis(200);
/// Cities whose centres are this many region cells apart or less touch the open city.
pub const TOUCHING_DISTANCE: f32 = 1.5;
/// How many drawn frames after a city opens the warm-up budgets may apply, counted on every frame tick (also the
/// frames that only restore the saved frame), so the warm-up always ends.
const WARMUP_FRAMES: u32 = 8;
/// The most tiles drawn in one frame, nearest first: fewer than the pool's region-tile slots, so the tiles of one
/// view never evict each other.
pub const MAX_DRAWN_TILES: usize = MAX_REGION_TILE_SLOTS - 8;
/// The most tiles holding a built terrain view at once; the farthest one no frame needs is let go first. As many as
/// the drawn tiles, so every drawn tile keeps the view its live water is drawn from.
pub const MAX_HOT_TILES: usize = MAX_DRAWN_TILES;
/// The VRAM one tile's scene may take; a larger capture is declined and the tile is left out.
pub const TILE_SCENE_MAX_BYTES: u64 = 96 << 20;
/// The draw phase of the land pass (the terrain view draws its land layers while the phase is zero).
const LAND_PHASE: i32 = 0;
/// The draw phase of the models, as the static view draws the open city's.
const MODEL_PHASE: i32 = 1;
/// The draw phase of the overlays drawn over the models.
const OVER_MODELS_PHASE: i32 = 2;
/// The draw phase of the water pass (any non-zero phase draws the water layers).
const WATER_PHASE: i32 = 3;
/// The overlay managers drawn under the models, then those drawn over them.
const OVERLAYS_UNDER_MODELS: [usize; 2] = [0, 1];
const OVERLAYS_OVER_MODELS: [usize; 2] = [2, 3];
/// Metres added below and above a tile's altitude range when it is culled and captured.
const TILE_HEIGHT_PAD_M: f32 = 16.0;
/// The altitude range assumed for a tile whose records have not arrived yet.
const UNKNOWN_HEIGHTS: [f32; 2] = [0.0, 2048.0];

/// One other city of the region, as the open city's world sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileDescriptor {
    /// The tile's id in the region (stable while the region is open); part of its slot key.
    pub id: u32,
    /// Where the tile's origin lies in the open city's world, metres along X and Z.
    pub offset_m: [f32; 2],
    /// The tile's size, metres along X and Z.
    pub size_m: [f32; 2],
    /// Which of the tile's edge stretches get the cross-section wall: only those on the region's outer edge.
    pub edge_walls: EdgeWallMask,
    /// Where the tile's texture mapping continues the open city's (the same point as `offset_m`).
    pub uv_shift: [f32; 2],
    /// Distance between the two cities' centres in region cells; tiles are kept nearest first.
    pub distance: f32,
}

/// A tile's saved records as the background reader sends them, or why they could not be read.
#[derive(Clone, Debug)]
pub struct TileArrival {
    pub id: u32,
    pub source: Result<Arc<TileSourceData>, String>,
}

/// What a [`tick`] changed for the frame about to be drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TickOutcome {
    /// The open city's edge walls or edge lighting changed: its retained scenes show stale edges.
    pub walls_changed: bool,
    /// The frame must be a full redraw: a tile on screen can be captured now ([`SceneCore::needs_redraw`]), or the
    /// scene closed and its tiles must leave the picture. A still camera otherwise restores its saved frame, which
    /// neither captures nor replays a tile.
    pub needs_redraw: bool,
}

/// What the region scene has done since the open city opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RegionSceneStats {
    /// Arrivals taken from the reader's channel.
    pub received: usize,
    /// Terrain views built.
    pub built: usize,
    /// Tile scenes captured into their slots.
    pub captured: usize,
    /// Tile scenes replayed (one per tile and frame).
    pub replayed: usize,
    /// Tiles left out: a save that could not be read, or records no terrain can be built from.
    pub failed: usize,
    /// Buildings read from the saves of the tiles that hold a built scene now.
    pub buildings: usize,
    /// Network pieces (roads, rails, bridges and the other prebuilt pieces) read from the same saves.
    pub roads: usize,
}

/// The view a tile's scene is kept for: one slot per tile, zoom, rotation and day or night.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameKey {
    pub zoom: i32,
    pub rotation: i32,
    pub night: bool,
}

impl FrameKey {
    /// The region-tile slot of tile `tile` for this view.
    #[must_use]
    pub fn slot(self, tile: u32) -> u64 {
        let zoom = u8::try_from(self.zoom.clamp(0, 255)).unwrap_or(0);
        let rotation = u8::try_from(self.rotation.rem_euclid(4)).unwrap_or(0);
        region_tile_slot_key(tile, zoom, rotation, self.night)
    }
}

/// What draws and keeps the tiles' scenes: the renderer's retained-scene driver in the game.
pub trait TileHost<V> {
    /// Whether slot `slot` holds a scene.
    fn resident(&self, slot: u64) -> bool;
    /// Draws `view`, placed at the tile's offset, into slot `slot`; `heights` is the tile's altitude range. True
    /// when the scene was kept.
    fn capture(&mut self, slot: u64, tile: &TileDescriptor, heights: [f32; 2], view: &mut V) -> bool;
    /// Draws the scenes of `tiles` (slot and offset), in order, as one batch; answers how many were drawn.
    fn replay(&mut self, tiles: &[(u64, [f32; 2])]) -> usize;
    /// Drops the scene in slot `slot` (it shows a tile as it was before a neighbour arrived).
    fn invalidate(&mut self, slot: u64);
}

/// Every tile whose records arrived, with its records: what a tile is stitched to its neighbours from.
pub type TileSources = [(TileDescriptor, Arc<TileSourceData>)];

/// Builds a tile's terrain view for a zoom from its records, stitched to the tiles whose records arrived. It gets the
/// view it replaces, if any, to keep what depends on neither the zoom nor the neighbours (the occupants read from the
/// tile's save). `None` for records no terrain can be built from.
pub type TileBuilder<'a, V> =
    dyn FnMut(&TileDescriptor, &TileSourceData, i32, &TileSources, Option<V>) -> Option<V> + 'a;

/// What the scene asks of a built terrain view.
pub trait TileView {
    /// Whether the view draws any water ([`av_terrain::surface_water::any_water_drawn`]). A dry tile runs no live
    /// water pass, and its view is not kept for one.
    fn has_water(&self) -> bool;
}

/// Whether two tiles' rectangles share at least a point (an edge or a corner).
fn tiles_touch(a: &TileDescriptor, b: &TileDescriptor) -> bool {
    let overlap = |axis: usize| {
        a.offset_m[axis] <= b.offset_m[axis] + b.size_m[axis] && b.offset_m[axis] <= a.offset_m[axis] + a.size_m[axis]
    };
    overlap(0) && overlap(1)
}

/// The width of the open city's terrain cell, in metres.
const CITY_CELL_M: f32 = 16.0;

/// Whether `tile` borders segment `segment` of side `side` (in the [`EdgeWallMask`] walk order) of an open city of
/// `city_cells` cells: it lies right across that side and shares a stretch of the segment, not only a corner.
fn borders_segment(tile: &TileDescriptor, side: usize, segment: u32, city_cells: [u32; 2]) -> bool {
    let [w, d] = city_cells.map(|c| c.to_f32_lossy() * CITY_CELL_M);
    let [x0, z0] = tile.offset_m;
    let [x1, z1] = [x0 + tile.size_m[0], z0 + tile.size_m[1]];
    let len = EdgeWallMask::SEGMENT_CELLS.to_f32_lossy() * CITY_CELL_M;
    let (a, b) = (segment.to_f32_lossy() * len, (segment + 1).to_f32_lossy() * len);
    let shares = |lo: f32, hi: f32, from: f32, to: f32| lo < to.min(hi) && hi > from.max(lo) && from < to;
    let near = |p: f32, q: f32| (p - q).abs() < 0.5;
    match side {
        // South: z = depth, x ascending.
        0 => near(z0, d) && shares(x0, x1, a, b.min(w)),
        // East: x = width, z descending.
        1 => near(x0, w) && shares(z0, z1, (d - b).max(0.0), d - a),
        // North: z = 0, x descending.
        2 => near(z1, 0.0) && shares(x0, x1, (w - b).max(0.0), w - a),
        // West: x = 0, z ascending.
        _ => near(x1, 0.0) && shares(z0, z1, a, b.min(d)),
    }
}

/// Runs `work` on the queue's items in order, at least one, until the queue is empty or `clock` has reached
/// `budget`; answers how many ran.
pub fn run_budgeted<T>(
    queue: &mut VecDeque<T>,
    budget: Duration,
    clock: &mut dyn FnMut() -> Duration,
    mut work: impl FnMut(T),
) -> usize {
    let mut done = 0;
    while let Some(item) = queue.pop_front() {
        work(item);
        done += 1;
        if clock() >= budget {
            break;
        }
    }
    done
}

/// Whether any part of the box `min`..`max` can lie inside the clip volume of the row-major `view_proj`: false only
/// when all eight corners lie beyond one and the same clip plane.
#[must_use]
pub fn box_maybe_visible(view_proj: &[f32; 16], min: [f32; 3], max: [f32; 3]) -> bool {
    let clip: [[f32; 4]; 8] = std::array::from_fn(|i| {
        let pick = |bit: usize, axis: usize| if (i & bit) == 0 { min[axis] } else { max[axis] };
        let p = [pick(1, 0), pick(2, 1), pick(4, 2)];
        std::array::from_fn(|r| {
            view_proj[4 * r] * p[0] + view_proj[4 * r + 1] * p[1] + view_proj[4 * r + 2] * p[2] + view_proj[4 * r + 3]
        })
    });
    let beyond = |plane: &dyn Fn(&[f32; 4]) -> bool| clip.iter().all(plane);
    !(beyond(&|c| c[0] < -c[3])
        || beyond(&|c| c[0] > c[3])
        || beyond(&|c| c[1] < -c[3])
        || beyond(&|c| c[1] > c[3])
        || beyond(&|c| c[2] < -c[3])
        || beyond(&|c| c[2] > c[3]))
}

/// One tile and what is known and built of it.
struct Tile<V> {
    desc: TileDescriptor,
    /// The saved records, kept for rebuilds at another zoom and for the tile's occupants.
    source: Option<Arc<TileSourceData>>,
    /// The built terrain view and the zoom its surface textures were chosen for.
    view: Option<(V, i32)>,
    failed: bool,
    /// Whether the last frame saw the tile without a scene for its view, so a terrain view is needed.
    wanted: bool,
    /// Every slot a scene of this tile was captured into.
    captured: Vec<u64>,
    /// The slot whose capture the driver declined (too large); not tried again.
    declined: Option<u64>,
    /// A city this tile touches arrived after its terrain view was built: the view is built again, stitched to it.
    restitch: bool,
    /// The slots in `captured` show the tile as it was before a neighbour arrived: they are replayed until the
    /// tile is captured again for the view being drawn, and only then dropped, so a restitch never blanks the tile.
    recapture: bool,
    /// Whether the last frame saw the tile.
    seen: bool,
    /// Whether the last frame saw the tile without its scene for the view, or with an outdated one, and may capture
    /// it once its terrain view is ready (a declined capture is never awaited).
    awaiting: bool,
    /// Whether the tile's view draws any water ([`TileView::has_water`]): taken from every view built, and assumed
    /// until the first one is, so a tile is never left dry before its water is known.
    has_water: bool,
    /// Whether the last frame needed the tile's view only to draw its live water (its scene for the view is
    /// resident): a view built for any zoom draws it, so a zoom change rebuilds nothing for it.
    water_only: bool,
}

impl<V> Tile<V> {
    fn new(desc: TileDescriptor) -> Self {
        Tile {
            desc,
            source: None,
            view: None,
            failed: false,
            wanted: true,
            captured: Vec::new(),
            declined: None,
            restitch: false,
            recapture: false,
            seen: false,
            awaiting: false,
            has_water: true,
            water_only: false,
        }
    }

    /// Whether the tile touches the open city.
    fn touches_open_city(&self) -> bool {
        self.desc.distance <= TOUCHING_DISTANCE
    }

    /// The resident slot of this tile for the same rotation and day or night at another zoom, if any: shown while
    /// the exact view is not ready.
    fn fallback_slot(&self, key: FrameKey, host: &dyn TileHost<V>) -> Option<u64> {
        (0..=8)
            .filter(|&z| z != key.zoom)
            .map(|z| FrameKey { zoom: z, ..key }.slot(self.desc.id))
            .find(|s| self.captured.contains(s) && host.resident(*s))
    }

    /// The tile's altitude range with a margin; a guess until its records arrive.
    fn heights(&self) -> [f32; 2] {
        let Some(s) = &self.source else { return UNKNOWN_HEIGHTS };
        let lo = s.min_height.min(s.sea_level) - TILE_HEIGHT_PAD_M;
        let hi = s.max_height.max(s.sea_level) + TILE_HEIGHT_PAD_M;
        if lo.is_finite() && hi.is_finite() && lo <= hi { [lo, hi] } else { UNKNOWN_HEIGHTS }
    }

    /// Whether a terrain view should be built for `zoom`: the last frame needed one (for this zoom, unless it only
    /// draws the tile's water), or the built one must be stitched to a city that arrived since.
    fn needs_build(&self, zoom: i32) -> bool {
        let outdated = |built: i32| !self.water_only && built != zoom;
        let wanted = self.wanted && self.view.as_ref().is_none_or(|(_, z)| outdated(*z));
        !self.failed && self.source.is_some() && (wanted || (self.restitch && self.view.is_some()))
    }

    /// Whether the last frame drew the tile's live water from its view: then the view is kept.
    fn wants_live_water(&self, live_water: bool) -> bool {
        live_water && self.has_water
    }

    /// Whether the next frame at `zoom` would capture the tile: the last frame awaited its scene, and its terrain
    /// view is built for `zoom` and stitched to every city that has arrived.
    fn capturable(&self, zoom: i32) -> bool {
        self.awaiting && !self.failed && !self.restitch && self.view.as_ref().is_some_and(|(_, z)| *z == zoom)
    }
}

/// The region scene's state while a city is open, free of any game service so it is testable: `V` is the built
/// terrain view ([`RenderOnlyTerrainView`] in the game).
pub struct SceneCore<V> {
    tiles: Vec<Tile<V>>,
    stats: RegionSceneStats,
    /// Slots showing a tile as it was stitched before a neighbour arrived, dropped at the next frame.
    stale: Vec<u64>,
    /// Drawn frames left in which the warm-up budgets apply.
    warmup_frames: u32,
    /// The tiles' water is drawn live every frame ([`Self::for_each_live_water`]): a visible tile keeps a terrain
    /// view for the zoom even while its scene is resident.
    live_water: bool,
}

impl<V> SceneCore<V> {
    /// A scene over `tiles`, nearest first, none of them read yet.
    #[must_use]
    pub fn new(mut tiles: Vec<TileDescriptor>) -> Self {
        tiles.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        SceneCore {
            tiles: tiles.into_iter().map(Tile::new).collect(),
            stats: RegionSceneStats::default(),
            stale: Vec::new(),
            warmup_frames: WARMUP_FRAMES,
            live_water: false,
        }
    }

    /// What the scene has done so far.
    #[must_use]
    pub fn stats(&self) -> RegionSceneStats {
        self.stats
    }

    /// The saved records of tile `id`, once they arrived (its occupant streams among them).
    #[must_use]
    pub fn source(&self, id: u32) -> Option<&Arc<TileSourceData>> {
        self.tiles.iter().find(|t| t.desc.id == id)?.source.as_ref()
    }

    /// The rectangle `[x0, z0, x1, z1]` (metres) holding `city` and every tile that has a terrain view or a scene.
    #[must_use]
    pub fn drawn_extent(&self, city: [f32; 4]) -> [f32; 4] {
        self.tiles.iter().filter(|t| t.view.is_some() || !t.captured.is_empty()).fold(city, |e, t| {
            let [x, z] = t.desc.offset_m;
            let [w, d] = t.desc.size_m;
            [e[0].min(x), e[1].min(z), e[2].max(x + w), e[3].max(z + d)]
        })
    }

    /// Every tile whose records arrived, with its records.
    #[must_use]
    pub fn sources(&self) -> Vec<(TileDescriptor, Arc<TileSourceData>)> {
        self.tiles.iter().filter_map(|t| Some((t.desc, t.source.clone()?))).collect()
    }

    /// Whether tile `id` holds a built terrain view.
    #[must_use]
    pub fn is_built(&self, id: u32) -> bool {
        self.tiles.iter().any(|t| t.desc.id == id && t.view.is_some())
    }

    /// Every built view the scene holds now, nearest tile first.
    pub fn built_views(&self) -> impl Iterator<Item = &V> {
        self.tiles.iter().filter_map(|t| t.view.as_ref().map(|(view, _)| view))
    }

    /// Takes one arrival from the reader. An arrival for an unknown tile is ignored. Every other tile the arrived one
    /// touches is stitched to it: a built one is built again at the next [`Self::build`] (its scenes are dropped once
    /// the new view is ready), and the scenes of one without a view are dropped at the next frame.
    pub fn receive(&mut self, arrival: TileArrival) {
        self.stats.received += 1;
        let Some(tile) = self.tiles.iter_mut().find(|t| t.desc.id == arrival.id) else { return };
        let desc = tile.desc;
        match arrival.source {
            Ok(source) => tile.source = Some(source),
            Err(_) => {
                tile.failed = true;
                self.stats.failed += 1;
                return;
            }
        }
        for other in self.tiles.iter_mut().filter(|t| t.desc.id != desc.id && tiles_touch(&t.desc, &desc)) {
            if other.view.is_some() {
                other.restitch = true;
            } else if !other.captured.is_empty() {
                other.recapture = true;
                // A tile on screen needs its view again to be captured stitched.
                other.wanted |= other.seen;
            }
            // A tile on screen shows its outdated scene until it is captured again.
            other.awaiting |= other.seen && (other.restitch || other.recapture);
        }
    }

    /// Builds, nearest first, the terrain views the last frame needed at `zoom` and those to stitch to a city that
    /// arrived since, until `clock` reaches `budget` (at least one). At most [`MAX_HOT_TILES`] views are kept: to make
    /// room, the farthest view no frame needs is let go (its scenes stay resident), and when every kept view is needed
    /// nothing more is built. `builder` gets every tile whose records arrived (to stitch the tile to its neighbours)
    /// and the view it replaces, and answers `None` for records no terrain can be built from. Answers how many views
    /// were built.
    pub fn build(
        &mut self,
        zoom: i32,
        budget: Duration,
        clock: &mut dyn FnMut() -> Duration,
        builder: &mut TileBuilder<'_, V>,
    ) -> usize
    where
        V: TileView,
    {
        self.build_where(zoom, budget, clock, builder, |_| true)
    }

    /// Builds as [`Self::build`] does, only the tiles that touch the open city: the warm-up's generous budget is
    /// spent on them alone, never on the farther tiles a first frame happens to see.
    pub fn build_touching(
        &mut self,
        zoom: i32,
        budget: Duration,
        clock: &mut dyn FnMut() -> Duration,
        builder: &mut TileBuilder<'_, V>,
    ) -> usize
    where
        V: TileView,
    {
        self.build_where(zoom, budget, clock, builder, Tile::touches_open_city)
    }

    fn build_where(
        &mut self,
        zoom: i32,
        budget: Duration,
        clock: &mut dyn FnMut() -> Duration,
        builder: &mut TileBuilder<'_, V>,
        only: impl Fn(&Tile<V>) -> bool,
    ) -> usize
    where
        V: TileView,
    {
        let mut queue: VecDeque<usize> =
            (0..self.tiles.len()).filter(|&i| only(&self.tiles[i]) && self.tiles[i].needs_build(zoom)).collect();
        if queue.is_empty() {
            return 0;
        }
        let sources = self.sources();
        let (tiles, stats) = (&mut self.tiles, &mut self.stats);
        let mut built = 0;
        run_budgeted(&mut queue, budget, clock, |i| {
            if tiles[i].view.is_none() && !make_room(tiles) {
                return;
            }
            let Some(source) = tiles[i].source.clone() else { return };
            let replaced = tiles[i].view.take().map(|(view, _)| view);
            if std::mem::take(&mut tiles[i].restitch) && !tiles[i].captured.is_empty() {
                tiles[i].recapture = true;
            }
            match builder(&tiles[i].desc, &source, zoom, &sources, replaced) {
                Some(view) => {
                    tiles[i].has_water = view.has_water();
                    tiles[i].view = Some((view, zoom));
                    stats.built += 1;
                    built += 1;
                }
                None => {
                    tiles[i].failed = true;
                    stats.failed += 1;
                }
            }
        });
        built
    }

    /// One frame of the city's full redraw for the view `key`: every tile `visible` answers true for (given its
    /// descriptor and altitude range), nearest first and at most [`MAX_DRAWN_TILES`], is replayed from its slot in
    /// one batch. A visible tile without a scene for this view is captured first when its terrain view is built for
    /// this zoom, while the capture budget lasts (at least one per frame); otherwise it is marked as needed so the
    /// next [`Self::build`] builds it. Answers how many tiles were drawn.
    pub fn frame(
        &mut self,
        key: FrameKey,
        visible: &dyn Fn(&TileDescriptor, [f32; 2]) -> bool,
        host: &mut dyn TileHost<V>,
        budget: Duration,
        clock: &mut dyn FnMut() -> Duration,
    ) -> usize {
        for slot in self.stale.drain(..) {
            host.invalidate(slot);
        }
        let live_water = self.live_water;
        let mut replays = Vec::new();
        let mut capture_spent = false;
        for t in &mut self.tiles {
            t.wanted = false;
            t.water_only = false;
            t.seen = false;
            t.awaiting = false;
            let heights = t.heights();
            if replays.len() >= MAX_DRAWN_TILES || t.failed || !visible(&t.desc, heights) {
                continue;
            }
            t.seen = true;
            let slot = key.slot(t.desc.id);
            let resident = host.resident(slot);
            if resident && !t.recapture {
                replays.push((slot, t.desc.offset_m));
                // Its water is drawn from a terrain view every frame: unless the tile is dry, a view is kept, and the
                // one it holds draws the water whatever zoom it was built for.
                t.wanted = t.wants_live_water(live_water);
                t.water_only = true;
                continue;
            }
            // What shows while the exact scene is not ready: the outdated one, else another zoom's.
            let mut shown = resident.then_some(slot);
            if t.declined != Some(slot) {
                t.wanted = true;
                t.awaiting = true;
                if !capture_spent && !t.restitch {
                    if let Some((view, _)) = t.view.as_mut().filter(|(_, zoom)| *zoom == key.zoom) {
                        if host.capture(slot, &t.desc, heights, view) {
                            if t.recapture {
                                // The tile is stitched anew: every other scene of it is outdated.
                                self.stale.extend(t.captured.drain(..).filter(|s| *s != slot));
                                t.recapture = false;
                            }
                            if !t.captured.contains(&slot) {
                                t.captured.push(slot);
                            }
                            self.stats.captured += 1;
                            t.wanted = t.wants_live_water(live_water);
                            t.water_only = true;
                            t.awaiting = false;
                            shown = Some(slot);
                        } else {
                            t.declined = Some(slot);
                            t.wanted = false;
                            t.awaiting = false;
                        }
                        capture_spent = clock() >= budget;
                    }
                }
            }
            if let Some(s) = shown.or_else(|| t.fallback_slot(key, host)) {
                replays.push((s, t.desc.offset_m));
            }
        }
        let drawn = if replays.is_empty() { 0 } else { host.replay(&replays) };
        self.stats.replayed += drawn;
        drawn
    }

    /// Whether the next full redraw at `zoom` would capture a tile the last frame saw: its terrain view is built
    /// for `zoom` and stitched, and its scene for the view is missing or outdated. Tiles are captured only inside
    /// the city's full redraw, which a still camera skips, so the caller asks for one while this holds; once every
    /// tile on screen is captured it is false and idle frames cost nothing.
    #[must_use]
    pub fn needs_redraw(&self, zoom: i32) -> bool {
        self.tiles.iter().any(|t| t.capturable(zoom))
    }

    /// Counts one drawn frame off the warm-up ([`Self::warming_up`]); called once per frame tick.
    pub fn count_warmup_frame(&mut self) {
        self.warmup_frames = self.warmup_frames.saturating_sub(1);
    }

    /// Whether the first frames after the city opened are still on and a touching neighbour has no scene yet: the
    /// caller then gives building the touching neighbours, and capturing, the generous initial budgets.
    #[must_use]
    pub fn warming_up(&self) -> bool {
        self.warmup_frames > 0
            && self
                .tiles
                .iter()
                .any(|t| t.touches_open_city() && !t.failed && (t.view.is_none() || t.captured.is_empty()))
    }

    /// The open city's wall mask while the scene is open: `region` (walls where the open city's edge is the region's
    /// outer edge) with every other segment walled too until a city across it has had a scene captured, so it is
    /// drawn in front of the open edge. A segment across a city whose save failed, whose capture was declined, that
    /// has no save, or that was never on screen keeps its wall. `city_cells` is the open city's size in cells; a
    /// side whose segments all stand gets every bit, so it draws exactly as the original's.
    #[must_use]
    pub fn standing_walls(&self, region: EdgeWallMask, city_cells: [u32; 2]) -> EdgeWallMask {
        let mut walls = EdgeWallMask::ALL;
        for (side, bits) in walls.segments.iter_mut().enumerate() {
            let cells = if side & 1 == 0 { city_cells[0] } else { city_cells[1] };
            let segments = cells.div_ceil(EdgeWallMask::SEGMENT_CELLS.cast_unsigned()).min(64);
            for segment in 0..segments {
                let open = region.segments[side] & (1u64 << segment) == 0;
                let drawn = || {
                    self.tiles
                        .iter()
                        .any(|t| !t.captured.is_empty() && borders_segment(&t.desc, side, segment, city_cells))
                };
                if open && drawn() {
                    *bits &= !(1u64 << segment);
                }
            }
        }
        walls
    }

    /// Sets whether the tiles' water is drawn live every frame ([`Self::for_each_live_water`]).
    pub fn set_live_water(&mut self, on: bool) {
        self.live_water = on;
    }

    /// Runs `draw` on each tile `visible` answers true for that holds a terrain view drawing any water, nearest
    /// first, at most [`MAX_DRAWN_TILES`]; answers how many it ran on. A dry tile and a tile off screen cost nothing.
    /// A view built for another zoom draws the water too (right after a zoom change, or for a tile whose scene for
    /// the zoom is resident). Nothing runs unless live water is on ([`Self::set_live_water`]).
    pub fn for_each_live_water(
        &mut self,
        visible: &dyn Fn(&TileDescriptor, [f32; 2]) -> bool,
        draw: &mut dyn FnMut(&TileDescriptor, [f32; 2], &mut V),
    ) -> usize {
        if !self.live_water {
            return 0;
        }
        let mut drawn = 0;
        for t in &mut self.tiles {
            if drawn >= MAX_DRAWN_TILES || t.failed || !t.has_water {
                continue;
            }
            let heights = t.heights();
            if !visible(&t.desc, heights) {
                continue;
            }
            let Some((view, _)) = t.view.as_mut() else { continue };
            draw(&t.desc, heights, view);
            drawn += 1;
        }
        drawn
    }

    /// Ends the scene: `invalidate` drops every slot a tile was captured into.
    pub fn close(self, invalidate: &mut dyn FnMut(u64)) {
        for slot in self.tiles.into_iter().flat_map(|t| t.captured).chain(self.stale) {
            invalidate(slot);
        }
    }
}

/// Lets go of the farthest built view no frame needs when [`MAX_HOT_TILES`] are built; false when all of them are
/// needed, so nothing more may be built. A view let go before it was stitched to a city that arrived has its scenes
/// moved to `stale`, so the tile is built again, stitched, when it is next drawn.
fn make_room<V>(tiles: &mut [Tile<V>]) -> bool {
    if tiles.iter().filter(|t| t.view.is_some()).count() < MAX_HOT_TILES {
        return true;
    }
    match tiles.iter_mut().rev().find(|t| t.view.is_some() && !t.wanted) {
        Some(t) => {
            t.view = None;
            if std::mem::take(&mut t.restitch) && !t.captured.is_empty() {
                t.recapture = true;
            }
            true
        }
        None => false,
    }
}

/// The state of the random generators a tile's build and draw may advance, put back afterwards, so the open city's
/// random draws stay exactly as they were.
struct RngSnapshot([(u32, u32, i32, f64); 3]);

impl RngSnapshot {
    fn take() -> Self {
        RngSnapshot([
            with_s_rand_gen(|r| r.raw_state()),
            with_s_random(|r| r.raw_state()),
            with_s_rand(|r| r.raw_state()),
        ])
    }

    fn restore(&self) {
        let set = |r: &mut Random, (a, b, cached, value): (u32, u32, i32, f64)| r.set_raw_state(a, b, cached, value);
        with_s_rand_gen(|r| set(r, self.0[0]));
        with_s_random(|r| set(r, self.0[1]));
        with_s_rand(|r| set(r, self.0[2]));
    }
}

/// While alive, the draw context and the view utilities draw one tile in its own metres: the draw context's camera
/// view gets the tile's world origin premultiplied, the view utilities cull in the tile's frame (whole tile, not
/// clipped to the open city), and the draw phase and the random generators are put back when it ends, also on a
/// panic. The tile's own terrain geometry is installed by [`RenderOnlyTerrainView::draw_in_scope`].
#[must_use = "the tile is drawn in its own frame only while the scope lives"]
pub struct TileDrawScope<'a> {
    dc: &'a dyn RenderDrawContext,
    phase: i32,
    rng: RngSnapshot,
    _frame: TileFrameGuard<'a>,
}

impl<'a> TileDrawScope<'a> {
    /// Enters the frame of `tile`: `view_proj` is the camera's row-major `proj * view * T(origin)` and `heights`
    /// the tile's altitude range.
    pub fn enter(
        dc: &'a dyn RenderDrawContext,
        cell: &'a RefCell<ViewUtilities>,
        tile: &TileDescriptor,
        view_proj: [f32; 16],
        heights: [f32; 2],
    ) -> Self {
        let rng = RngSnapshot::take();
        let frame = enter_tile_frame(cell, tile.size_m, view_proj, heights);
        let phase = dc.draw_phase();
        dc.set_world_origin(Some([tile.offset_m[0], 0.0, tile.offset_m[1]]));
        TileDrawScope { dc, phase, rng, _frame: frame }
    }
}

impl Drop for TileDrawScope<'_> {
    fn drop(&mut self) {
        self.dc.set_world_origin(None);
        self.dc.set_draw_phase(self.phase);
        self.rng.restore();
    }
}

/// The row-major translation by `offset` metres along X and Z.
fn translation(offset: [f32; 2]) -> [f32; 16] {
    [1.0, 0.0, 0.0, offset[0], 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, offset[1], 0.0, 0.0, 0.0, 1.0]
}

/// The game's tile host: the renderer's retained-scene driver, its draw context and view utilities, the camera's
/// row-major view and projection, and the view the tiles are captured for.
pub struct LiveTileHost<'a> {
    pub driver: &'a dyn PortStaticSceneDriver,
    pub dc: &'a dyn RenderDrawContext,
    pub cell: &'a RefCell<ViewUtilities>,
    pub view: [f32; 16],
    pub proj: [f32; 16],
    pub key: FrameKey,
}

impl TileHost<TileScene> for LiveTileHost<'_> {
    fn resident(&self, slot: u64) -> bool {
        self.driver.has_retained_static_scene_slot(slot)
    }

    /// Captures the whole tile offscreen, as seen from the camera moved by the tile's offset: the real terrain
    /// view's land pass, the shadows and decals under the models, the tile's models (lot textures, network pieces,
    /// buildings, props and flora) sorted and drawn as the static view draws the open city's, and the overlays over
    /// them. The water is left out: it is drawn live every frame ([`draw_live_water`]). The render state the city's
    /// draw expects is restored afterwards.
    fn capture(&mut self, slot: u64, tile: &TileDescriptor, heights: [f32; 2], scene: &mut TileScene) -> bool {
        let Some(tdc) = self.dc.terrain_render_context() else { return false };
        // Each capture is lit for the moment and view it is taken in, as the open city's view is relit by every
        // lighting change: the scene of a night slot shows the night's colours, not those of its last day capture.
        scene.view.relight(broadcast_night_factor());
        let light = tile_terrain_frame(tile, &scene.view, self.key.rotation);
        let models = place_tile_models(self.key, scene);
        let z = tile_z_projection(&self.cell.borrow(), tile.offset_m);
        let tile_view = port_mul4(&self.view, &translation(tile.offset_m));
        self.driver.set_static_scene_projection(Some(port_columns(&self.proj)));
        self.driver.begin_static_scene_capture_slot_offscreen(slot, port_columns(&tile_view), TILE_SCENE_MAX_BYTES);
        {
            let _scope = TileDrawScope::enter(self.dc, self.cell, tile, port_mul4(&self.proj, &tile_view), heights);
            // The whole tile is drawn in its terrain frame: its land is lit, and its shadows fade, over its own hills.
            LightingManager::with_tile_terrain_frame(light, || {
                self.dc.set_draw_phase(LAND_PHASE);
                scene.view.draw_in_scope(tdc);
                if let Some(odc) = self.dc.overlay_render_context() {
                    scene.view.draw_overlays_in_scope(&OVERLAYS_UNDER_MODELS, odc);
                }
                if !models.is_empty() {
                    self.dc.set_draw_phase(MODEL_PHASE);
                    draw_tile_models(self.dc, tile, &mut scene.view, &models, &z);
                }
                if let Some(odc) = self.dc.overlay_render_context() {
                    self.dc.set_draw_phase(OVER_MODELS_PHASE);
                    scene.view.draw_overlays_in_scope(&OVERLAYS_OVER_MODELS, odc);
                }
            });
        }
        let kept = self.driver.end_static_scene_capture_slot();
        self.dc.set_default_render_state_unilaterally();
        kept
    }

    fn replay(&mut self, tiles: &[(u64, [f32; 2])]) -> usize {
        let proj = port_columns(&self.proj);
        let replays: Vec<StaticSlotReplay> = tiles
            .iter()
            .map(|&(slot, offset)| StaticSlotReplay {
                slot,
                view: port_columns(&port_mul4(&self.view, &translation(offset))),
                proj,
            })
            .collect();
        // The city's view cutoff is set again for its own scene right after.
        self.driver.set_static_scene_max_distance(None);
        self.driver.replay_static_scene_slots(&replays).into_iter().filter(|drawn| *drawn).count()
    }

    fn invalidate(&mut self, slot: u64) {
        self.driver.invalidate_static_scene_slot(slot);
    }
}

/// A tile's built scene: its render-only terrain view and the occupants read from its save.
pub struct TileScene {
    pub view: RenderOnlyTerrainView,
    /// The tile's occupants; `None` while the game has installed no occupant reader.
    pub occupants: Option<TileOccupants>,
    /// The night factor (its bits) the view's water was last lit with for a live water draw.
    water_night: Option<u32>,
    /// Whether the view draws any water, worked out once when it is built.
    has_water: bool,
}

impl TileScene {
    /// How many occupants of each kind the tile holds.
    #[must_use]
    pub fn counts(&self) -> OccupantCounts {
        self.occupants.as_ref().map_or_else(OccupantCounts::default, TileOccupants::counts)
    }

    /// Readies the view's water pass for the draw context's zoom and rotation, as the land pass does before it
    /// draws: the rows and columns of water to draw, the zoom's water texture, and the texture coordinates and the
    /// glare of the rotation. The view's capture runs the land pass, so for a view captured at this zoom and rotation
    /// nothing is done and a steady frame pays nothing. A view whose land was never drawn for them (its scene was
    /// already resident, or it stands in right after a zoom change or a turn) otherwise drew its water with no rows,
    /// or as one flat colour with no texture coordinates and another zoom's texture.
    fn ready_water(&mut self, dc: &dyn TerrainRenderContext) {
        let (zoom, rotation) = (dc.zoom(), dc.rotation());
        self.view.with_scope(|view| {
            let installed = with_view_statics(|s| (s.geom.cur_zoom, s.geom.cur_rotation));
            if installed == (zoom, rotation) {
                return;
            }
            view.compute_draw_frustum_optimization_info(dc);
            view.compute_view_frustum_optimization_info(dc);
            view.change_zoom_level(dc);
            if installed.1 != rotation {
                view.change_rotation(dc);
            }
        });
    }
}

impl TileView for TileScene {
    fn has_water(&self) -> bool {
        self.has_water
    }
}

/// The open city's model maker, which the live background loader holds; `None` before a city's view is set up.
fn live_model_maker() -> Option<Rc<ModelMaker>> {
    let loader = crate::model_background_loader::port_live_loader()?;
    let maker = loader.try_borrow().ok()?.model_maker.clone();
    maker
}

/// The models of the tile's occupants for the view `key`, made the first time the tile is captured for it: each
/// occupant is placed by the open city's model maker on the tile's own terrain, with its shadows and decals in the
/// tile's own overlay managers, and at night every building and night-lit prop shows its night texture. The open
/// city's random generators are left as they were.
fn place_tile_models(key: FrameKey, scene: &mut TileScene) -> Vec<Rc<dyn ModelInstanceInterface>> {
    let Some(occupants) = scene.occupants.as_mut() else { return Vec::new() };
    let Some(maker) = live_model_maker() else { return Vec::new() };
    let terrain = Rc::clone(scene.view.terrain()) as Rc<dyn TerrainInterface>;
    let overlays = std::array::from_fn(|slot| {
        scene.view.overlay_manager(slot).map(|manager| manager as Rc<dyn OverlayManagerInterface>)
    });
    let textures = if key.night { ctx().try_texture_binding_factory_service() } else { None };
    let shadows = scene.view.overlay_manager(0);
    let placement = Rc::new(PlacementScene { terrain: Rc::clone(&terrain), overlays, night: key.night });
    let rng = RngSnapshot::take();
    let models = scene.view.with_geometry(|| {
        let world = maker.tile_world(terrain, key.night, textures, shadows);
        occupants
            .models_for(key, |occupants, prebuilt| {
                placement_scene::with_scene(placement, || {
                    let mut models = Vec::new();
                    for (occ, &prebuilt) in occupants.iter().zip(prebuilt) {
                        let made = maker.load_tile_occupant_models(occ, key.zoom, key.rotation, &world, &mut |model| {
                            models.push(Rc::clone(model));
                        });
                        if made && occ.get_type() == KIND_NETWORK {
                            ModelMaker::light_tile_network_piece(occ, prebuilt, &world);
                        }
                    }
                    models
                })
            })
            .to_vec()
    });
    rng.restore();
    models
}

/// Puts the draw context's terrain and terrain view back when dropped, also on a panic.
struct RestoreTerrain<'a> {
    dc: &'a dyn RenderDrawContext,
    saved: (Option<Rc<dyn TerrainInterface>>, Option<Rc<dyn TerrainViewInterface>>),
}

impl Drop for RestoreTerrain<'_> {
    fn drop(&mut self) {
        let (terrain, view) = std::mem::take(&mut self.saved);
        self.dc.set_terrain(terrain, view);
    }
}

/// Draws a tile's models with the static view's sorting and passes: the draw context's terrain is the tile's while
/// they draw, so its lot textures drape over the tile's own mesh, and each model is lit by the tile's own normals.
fn draw_tile_models(
    dc: &dyn RenderDrawContext,
    tile: &TileDescriptor,
    view: &mut RenderOnlyTerrainView,
    models: &[Rc<dyn ModelInstanceInterface>],
    z: &[f32; 4],
) {
    let _class = graphic::wgpu_driver::tag_draws(graphic::wgpu_driver::DrawClass::Building);
    let terrain = Rc::clone(view.terrain());
    let light = TerrainLightSource { normals: Rc::clone(&terrain) as Rc<dyn TerrainMapInterface>, size: tile.size_m };
    let _restore = RestoreTerrain { dc, saved: dc.terrain_pair() };
    dc.set_terrain(Some(terrain as Rc<dyn TerrainInterface>), Some(view.face()));
    view.with_geometry(|| LightingManager::with_model_light_source(light, || draw_model_list(dc, models, z)));
}

/// The lighting frame of a tile's terrain: its own altitudes for the hill shadows and its place in the open city's
/// world for the haze, for view rotation `rotation`.
fn tile_terrain_frame(tile: &TileDescriptor, view: &RenderOnlyTerrainView, rotation: i32) -> TileTerrainFrame {
    let terrain = view.terrain();
    TileTerrainFrame {
        terrain: Rc::clone(terrain) as Rc<dyn TerrainMapInterface>,
        verts: [terrain.vert_count_x.get(), terrain.vert_count_z.get()],
        offset: tile.offset_m,
        rotation: rotation.rem_euclid(4),
    }
}

/// The viewport z plane the tile's models are sorted with, in the tile's own metres: the open city's plane (as the
/// static view computes it) moved by the tile's offset.
fn tile_z_projection(vu: &ViewUtilities, offset: [f32; 2]) -> [f32; 4] {
    let z0 = vu.project_point_to_viewport_z(&[0.0, 0.0, 0.0]);
    let zx = vu.project_point_to_viewport_z(&[1.0, 0.0, 0.0]);
    let zy = vu.project_point_to_viewport_z(&[0.0, 1.0, 0.0]);
    let zz = vu.project_point_to_viewport_z(&[0.0, 0.0, 1.0]);
    let (ax, ay, az) = (zx - z0, zy - z0, zz - z0);
    [ax, ay, az, z0 + 1.0 + ax * offset[0] + az * offset[1]]
}

/// A saved water record (depth, spring, two levels, velocity, sediment) as the surface water holds it.
fn water_info(w: [f32; 8]) -> TWaterInfo {
    TWaterInfo {
        depth: w[0],
        spring: w[1],
        level_a: w[2],
        level_b: w[3],
        velocity: av_iface::Vector3 { x: w[4], y: w[5], z: w[6] },
        sediment: w[7],
    }
}

/// The open city's terrain, while a city is open.
fn open_city_terrain() -> Option<Rc<Terrain>> {
    Terrain::concrete(&ctx().try_terrain()?)
}

/// The open city's vertex counts and altitudes, row by row.
fn open_city_altitudes(terrain: &Terrain) -> (u32, u32, Vec<f32>) {
    let altitudes = terrain.vertices.borrow().iter().map(|v| v.altitude).collect();
    (terrain.vert_count_x.get(), terrain.vert_count_z.get(), altitudes)
}

/// A tile's saved altitudes in the open city's world; `None` when they do not fill its grid.
fn tile_heights<'a>(tile: &TileDescriptor, source: &'a TileSourceData) -> Option<CityHeights<'a>> {
    let vertices = usize::try_from(source.vx.checked_mul(source.vz)?).ok()?;
    (source.altitudes.len() == vertices).then_some(CityHeights {
        origin_m: tile.offset_m,
        vx: source.vx,
        vz: source.vz,
        altitudes: &source.altitudes,
        active: false,
    })
}

/// The cities `tile` is stitched to: every other tile whose records arrived and, given its altitudes, the open city.
fn stitch_partners<'a>(
    tile: &TileDescriptor,
    sources: &'a TileSources,
    open_city: Option<&'a (u32, u32, Vec<f32>)>,
) -> Vec<CityHeights<'a>> {
    let mut cities: Vec<CityHeights<'a>> =
        sources.iter().filter(|(d, _)| d.id != tile.id).filter_map(|(d, s)| tile_heights(d, s)).collect();
    if let Some((vx, vz, altitudes)) = open_city {
        cities.push(CityHeights { origin_m: [0.0, 0.0], vx: *vx, vz: *vz, altitudes, active: true });
    }
    cities
}

/// How the open city meets every tile in `sources`: its terrain, its seam apron ([`seams::apron`]) and the cells
/// where it steps down to a neighbour ([`seams::step_walls`]).
type OpenCitySeams = (Rc<Terrain>, Option<TerrainApron>, [Vec<u64>; 4]);

/// The open city's seams with every tile in `sources`; `None` with no open city.
fn open_city_seams(sources: &TileSources) -> Option<OpenCitySeams> {
    let terrain = open_city_terrain()?;
    let (vx, vz, altitudes) = open_city_altitudes(&terrain);
    let city = CityHeights { origin_m: [0.0, 0.0], vx, vz, altitudes: &altitudes, active: true };
    let others: Vec<CityHeights<'_>> = sources.iter().filter_map(|(d, s)| tile_heights(d, s)).collect();
    let apron = seams::apron(&city, &others);
    let steps = seams::step_walls(&city, &others);
    Some((terrain, apron, steps))
}

/// A tile's four overlay managers, by slot (0 and 1 under the models, 2 and 3 over them).
type TileOverlays = [Rc<OverlayManager>; 4];

/// The overlay managers `view` draws, when it holds all four.
fn view_overlays(view: &RenderOnlyTerrainView) -> Option<TileOverlays> {
    let [Some(a), Some(b), Some(c), Some(d)] = std::array::from_fn(|slot| view.overlay_manager(slot)) else {
        return None;
    };
    Some([a, b, c, d])
}

/// The cell counts of a tile's terrain from its saved records; `None` for records no terrain can be built from.
fn tile_cells(source: &TileSourceData) -> Option<(i32, i32)> {
    if source.vx < 2 || source.vz < 2 {
        return None;
    }
    Some((i32::try_from(source.vx - 1).ok()?, i32::try_from(source.vz - 1).ok()?))
}

/// Whether `overlays` cover a terrain of `cells` cells, so overlays placed into them still fall inside its grid.
fn overlays_fit(overlays: &TileOverlays, cells: (i32, i32)) -> bool {
    overlays.iter().all(|m| {
        let s = m.st.borrow();
        (s.cell_count_x, s.cell_count_z) == cells
    })
}

/// Builds the render-only terrain, its water, its overlay managers and its view from a tile's saved records, with
/// the surface textures chosen for `zoom`, stitched to the cities in `sources` and to the open city: an edge vertex
/// whose copies agree takes the seam owner's altitude and the edges light as one terrain with the cities across;
/// where the copies disagree the save's own altitudes stay, never bent to meet a neighbour. The view draws `overlays`
/// when given (the managers of the view it replaces, which the tile's kept occupants were placed into, with the
/// game's shadow settings read again as a new manager reads them), else four new managers. `None` for records no
/// terrain can be built from.
fn build_tile_view(
    tile: &TileDescriptor,
    source: &TileSourceData,
    zoom: i32,
    sources: &TileSources,
    overlays: Option<TileOverlays>,
) -> Option<RenderOnlyTerrainView> {
    let own = tile_heights(tile, source)?;
    let (cells_x, cells_z) = tile_cells(source)?;
    let (vx, vz) = (source.vx, source.vz);
    let open_city = open_city_terrain().map(|t| open_city_altitudes(&t));
    let stitched = seams::stitch_tile(&own, &stitch_partners(tile, sources, open_city.as_ref()));
    let records = RenderTerrainRecords {
        vertex_count_x: vx,
        vertex_count_z: vz,
        min_height: source.min_height,
        max_height: source.max_height,
        misc_value: source.sea_level,
        size_type: source.size_type,
        altitudes: stitched.altitudes,
        flags: source.vertex_flags.clone(),
        sea_level: read_statics_19d().k_sea_level,
        water: (!source.water.is_empty()).then(|| source.water.iter().copied().map(water_info).collect()),
        zoom,
        moisture: source.moisture.clone().map(|grid| Rc::new(move |x, z| grid.moisture_type(x, z)) as MoistureLookup),
        apron: stitched.apron,
    };
    let rng = RngSnapshot::take();
    let terrain = Terrain::new_render_only(records);
    let water = terrain.surface_water.borrow().clone();
    let view = water.map(|water| {
        let overlays = match overlays {
            Some(kept) => {
                for m in &kept {
                    m.read_shadow_settings();
                }
                kept
            }
            None => std::array::from_fn(|_| OverlayManager::new_render_only(cells_x, cells_z)),
        };
        let mut view = TerrainView3D::new_render_only(terrain, water, overlays, tile.edge_walls, tile.uv_shift);
        view.set_step_walls(stitched.step_walls);
        view
    });
    rng.restore();
    view
}

/// Builds a tile's scene: its terrain view ([`build_tile_view`]) and, with an occupant reader installed, the
/// occupants of its save. The occupants come from the tile's own save alone, so a scene built again (for another
/// zoom, or stitched to a city that arrived) keeps those of the scene it replaces, with their models let go to be
/// placed again on the new terrain; only a tile's first scene reads them. `None` for records no terrain can be built
/// from.
///
/// Kept occupants always move together with the overlay managers of the view they were placed in: an occupant's
/// placeable object keeps the overlay manager it first added an overlay to, and its network pieces keep the ids of
/// their shadow decals, so every overlay they add, enable or remove later must be in those same managers. The new
/// view draws them, emptied of the old view's overlays. When they cannot move (the grid changed size), the
/// occupants are read again instead.
fn build_tile_scene(
    tile: &TileDescriptor,
    source: &TileSourceData,
    zoom: i32,
    sources: &TileSources,
    replaced: Option<TileScene>,
) -> Option<TileScene> {
    let cells = tile_cells(source)?;
    let (kept, overlays) = replaced
        .and_then(|mut old| {
            let mut occupants = old.occupants.take()?;
            occupants.release_models();
            let overlays = view_overlays(&old.view).filter(|o| overlays_fit(o, cells))?;
            Some((occupants, overlays))
        })
        .unzip();
    let view = build_tile_view(tile, source, zoom, sources, overlays)?;
    let has_water = view.water().draws_water_over(view.terrain());
    let occupants = kept.or_else(|| {
        occupant_reader().map(|reader| {
            let rng = RngSnapshot::take();
            let read = TileOccupants::read(source, &*reader);
            rng.restore();
            read
        })
    });
    Some(TileScene { view, occupants, water_night: None, has_water })
}

/// Whether the region scene runs: the city backdrop is drawn ([`crate::horizon_rules::city_backdrop`]: the
/// `city_backdrop` rule is on, the run is live and no thumbnail or readback is being drawn).
#[must_use]
pub fn enabled() -> bool {
    crate::horizon_rules::city_backdrop()
}

/// Whether the neighbours' water is drawn live, every frame, with the open city's own water pass (its texture,
/// colours, blending and draw phase): on at every quality while the region scene runs. The tiles' scenes then hold
/// no water, and [`draw_live_water`] draws it in the city's water phase, so it matches the open city's across the
/// seam.
#[must_use]
pub fn live_water() -> bool {
    enabled()
}

/// The open city's region scene.
struct Live {
    core: SceneCore<TileScene>,
    arrivals: Receiver<TileArrival>,
    /// Where the open city's edge is the region's outer edge; a segment off it opens only once the city across is
    /// drawn ([`SceneCore::standing_walls`]).
    active_walls: EdgeWallMask,
    /// The open city's walk cells walled where it stands above a neighbour by a real step.
    active_steps: [Vec<u64>; 4],
    /// Drawn frames the camera has moved since a tile was last built ([`build_budget`]).
    moving_frames: u32,
}

/// How long the frame's tick may spend building tiles after the warm-up: [`BUILD_BUDGET_STILL`] while the camera
/// stands still; while it moves, nothing, except on the one frame in [`MOVING_FRAMES_PER_BUILD`] that may build
/// ([`BUILD_BUDGET_MOVING`]). `moving_frames` counts the frames the camera has moved since a tile was last built.
#[must_use]
pub fn build_budget(camera_still: bool, moving_frames: u32) -> Option<Duration> {
    if camera_still {
        Some(BUILD_BUDGET_STILL)
    } else {
        (moving_frames + 1 >= MOVING_FRAMES_PER_BUILD).then_some(BUILD_BUDGET_MOVING)
    }
}

thread_local! {
    /// The region scene of the open city; only the game thread draws.
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
    /// What the current (or last) region scene has done, kept after it closes.
    static LAST_STATS: Cell<RegionSceneStats> = const {
        Cell::new(RegionSceneStats { received: 0, built: 0, captured: 0, replayed: 0, failed: 0, buildings: 0, roads: 0 })
    };
}

/// What the scene has done, with the occupants of the tiles it holds now.
fn live_stats(live: &Live) -> RegionSceneStats {
    let counts = live.core.built_views().fold(OccupantCounts::default(), |sum, scene| sum.plus(scene.counts()));
    RegionSceneStats { buildings: counts.buildings, roads: counts.roads, ..live.core.stats() }
}

/// Sets the open city's edge wall mask and its step walls; true when either changed (the city's retained scenes
/// then show stale walls).
fn set_active_walls(mask: EdgeWallMask, steps: &[Vec<u64>; 4]) -> bool {
    with_view_statics(|s| {
        let changed = s.geom.edge_walls != mask || s.geom.step_walls != *steps;
        s.geom.edge_walls = mask;
        if s.geom.step_walls != *steps {
            s.geom.step_walls.clone_from(steps);
        }
        changed
    })
}

/// Opens the region scene of the city just opened: `active_walls` is where the open city's own edge is the region's
/// outer edge, `tiles` every other city of the region and `arrivals` the channel their saved records come on. Every
/// wall stands until the city across it is drawn ([`SceneCore::standing_walls`]). Does nothing and answers false
/// while [`enabled`] is false; `arrivals` is then dropped, so its reader stops at its next send. A scene still open
/// is closed first.
pub fn open_city(active_walls: EdgeWallMask, tiles: Vec<TileDescriptor>, arrivals: Receiver<TileArrival>) -> bool {
    if !enabled() {
        return false;
    }
    close_city();
    set_active_walls(EdgeWallMask::ALL, &Default::default());
    LAST_STATS.set(RegionSceneStats::default());
    LIVE.with(|l| {
        *l.borrow_mut() = Some(Live {
            core: SceneCore::new(tiles),
            arrivals,
            active_walls,
            active_steps: Default::default(),
            moving_frames: 0,
        });
    });
    true
}

/// The world the open region scene draws, `[x0, z0, x1, z1]` metres: the open city (`city_size_m` along X and Z
/// from the origin) and every neighbouring city it has built or captured; `None` while no scene is open.
#[must_use]
pub fn drawn_extent(city_size_m: [f32; 2]) -> Option<[f32; 4]> {
    LIVE.with(|l| Some(l.borrow().as_ref()?.core.drawn_extent([0.0, 0.0, city_size_m[0], city_size_m[1]])))
}

/// Whether a region scene is open.
#[must_use]
pub fn is_open() -> bool {
    LIVE.with(|l| l.borrow().is_some())
}

/// Closes the region scene: its tiles' slots are dropped from the pool and the open city's edge walls are all back.
/// Answers whether a scene was open (the city's retained scenes then show stale walls).
pub fn close_city() -> bool {
    let Some(live) = LIVE.with(|l| l.borrow_mut().take()) else { return false };
    LAST_STATS.set(live_stats(&live));
    let driver = crate::render_3d::port_static_scene_driver_any();
    live.core.close(&mut |slot| {
        if let Some(d) = &driver {
            d.invalidate_static_scene_slot(slot);
        }
    });
    if let Some(terrain) = open_city_terrain() {
        terrain.set_seam_apron(None);
    }
    set_active_walls(EdgeWallMask::ALL, &Default::default());
    true
}

/// Once per drawn frame, before the city's draw: closes the scene when [`enabled`] turned false; otherwise takes what
/// the reader sent, lights the open city's edges with the cities that arrived next to it, opens the open city's edge
/// walls where the city across has been drawn ([`SceneCore::standing_walls`]), and builds the terrain views the last
/// frame needed at `zoom`. During the warm-up the touching neighbours are built within [`INITIAL_BUILD_BUDGET`];
/// otherwise the frame's [`build_budget`] holds, so a moving camera is not held up by builds. Answers whether the
/// open city's edge walls or edge lighting changed and whether the frame must be a full redraw ([`TickOutcome`]).
pub fn tick(camera_still: bool, zoom: i32) -> TickOutcome {
    if !enabled() {
        let closed = close_city();
        return TickOutcome { walls_changed: closed, needs_redraw: closed };
    }
    LIVE.with(|l| {
        let mut l = l.borrow_mut();
        let Some(live) = l.as_mut() else { return TickOutcome::default() };
        let mut arrived = false;
        while let Ok(arrival) = live.arrivals.try_recv() {
            live.core.receive(arrival);
            arrived = true;
        }
        let mut apron_changed = false;
        if arrived && let Some((terrain, apron, steps)) = open_city_seams(&live.core.sources()) {
            apron_changed = terrain.set_seam_apron(apron).is_some();
            live.active_steps = steps;
        }
        // Outside any tile's scope the installed geometry is the open city's.
        let city_cells = with_view_statics(|s| [s.geom.size.cell_count_x, s.geom.size.cell_count_z]);
        let walls = live.core.standing_walls(live.active_walls, city_cells);
        let walls_changed = set_active_walls(walls, &live.active_steps) | apron_changed;
        let started = Instant::now();
        let mut clock = || started.elapsed();
        let mut built = 0;
        if live.core.warming_up() {
            built = live.core.build_touching(zoom, INITIAL_BUILD_BUDGET, &mut clock, &mut build_tile_scene);
        }
        if built == 0
            && let Some(budget) = build_budget(camera_still, live.moving_frames)
        {
            built = live.core.build(zoom, budget, &mut clock, &mut build_tile_scene);
        }
        live.moving_frames = if camera_still || built > 0 { 0 } else { live.moving_frames.saturating_add(1) };
        live.core.count_warmup_frame();
        LAST_STATS.set(live_stats(live));
        TickOutcome { walls_changed, needs_redraw: live.core.needs_redraw(zoom) }
    })
}

/// Inside the city's full redraw, before its own scene: captures the visible tiles still missing a scene for `key`
/// and replays every visible tile in one batch. `view_proj` is the camera's row-major `proj * view`, the frustum the
/// tiles are culled against. Answers how many tiles were drawn; nothing happens while [`enabled`] is false.
pub fn draw_frame(key: FrameKey, view_proj: &[f32; 16], host: &mut dyn TileHost<TileScene>) -> usize {
    if !enabled() {
        return 0;
    }
    LIVE.with(|l| {
        let mut l = l.borrow_mut();
        let Some(live) = l.as_mut() else { return 0 };
        let visible = |t: &TileDescriptor, h: [f32; 2]| tile_maybe_visible(view_proj, t, h);
        let started = Instant::now();
        live.core.set_live_water(live_water());
        let budget = if live.core.warming_up() { INITIAL_CAPTURE_BUDGET } else { CAPTURE_BUDGET };
        let drawn = live.core.frame(key, &visible, host, budget, &mut || started.elapsed());
        LAST_STATS.set(live_stats(live));
        drawn
    })
}

/// Whether a tile's box (its rectangle over the altitude range `h`) may be seen through `view_proj`.
fn tile_maybe_visible(view_proj: &[f32; 16], t: &TileDescriptor, h: [f32; 2]) -> bool {
    let min = [t.offset_m[0], h[0], t.offset_m[1]];
    let max = [t.offset_m[0] + t.size_m[0], h[1], t.offset_m[1] + t.size_m[1]];
    box_maybe_visible(view_proj, min, max)
}

/// In the open city's water phase, while [`live_water`] is on: draws the water of every visible tile whose terrain
/// view draws any (a dry tile and a tile outside the camera's frustum are skipped before anything is set up), each in
/// its own frame ([`TileDrawScope`]), with the water pass the tile's capture leaves out, so it moves as the open
/// city's water does. Each tile's water is lit with the night factor the open city's water took and readied for the
/// view's zoom and rotation ([`TileScene::ready_water`]), so it is coloured, textured and glared exactly as the open
/// city's; both only do work when the night factor or the view changed. `view` and `proj` are the camera's row-major
/// matrices. Answers how many tiles' water was drawn.
pub fn draw_live_water(
    dc: &dyn RenderDrawContext,
    cell: &RefCell<ViewUtilities>,
    view: &[f32; 16],
    proj: &[f32; 16],
) -> usize {
    if !live_water() {
        return 0;
    }
    let Some(tdc) = dc.terrain_render_context() else { return 0 };
    LIVE.with(|l| {
        let mut l = l.borrow_mut();
        let Some(live) = l.as_mut() else { return 0 };
        let view_proj = port_mul4(proj, view);
        let visible = |t: &TileDescriptor, h: [f32; 2]| tile_maybe_visible(&view_proj, t, h);
        let night = broadcast_night_factor();
        live.core.for_each_live_water(&visible, &mut |tile, heights, scene| {
            if scene.water_night != Some(night.to_bits()) {
                scene.view.relight(night);
                scene.water_night = Some(night.to_bits());
            }
            let tile_view = port_mul4(view, &translation(tile.offset_m));
            let _scope = TileDrawScope::enter(dc, cell, tile, port_mul4(proj, &tile_view), heights);
            dc.set_draw_phase(WATER_PHASE);
            scene.ready_water(tdc);
            scene.view.draw_in_scope(tdc);
        })
    })
}

/// What the current region scene has done, or the last one after it closed.
#[must_use]
pub fn stats() -> RegionSceneStats {
    LAST_STATS.get()
}

/// The open city's wall mask while a region scene is open: walls only where its edge is the region's outer edge.
#[must_use]
pub fn active_walls() -> Option<EdgeWallMask> {
    LIVE.with(|l| l.borrow().as_ref().map(|live| live.active_walls))
}

/// The saved records of tile `id` of the open region scene, once they arrived.
#[must_use]
pub fn tile_source(id: u32) -> Option<Arc<TileSourceData>> {
    LIVE.with(|l| l.borrow().as_ref().and_then(|live| live.core.source(id).cloned()))
}

#[cfg(test)]
mod tests;
