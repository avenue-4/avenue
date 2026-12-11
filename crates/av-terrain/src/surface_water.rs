//! Surface water for the terrain.
//! The terrain is the concrete terrain type, which this code reads only through the terrain interface's getters: cell counts, vertex index lookup, altitude lookup, and sea level.
//! The vertex index is z * stride + x. The altitude is the first field of each 36-byte vertex, and it is read only when the index is below the vertex count.
//! Fields with no getter are derived the way terrain initialisation derives them: vertex rows = cell rows + 1, vertex count = stride * rows, and the vertex rect = (0, 0, cell count X, cell count Z).
//! This is an intentional divergence until the concrete terrain type is available.

use ::av_lib::load_save::write_serializable_rc;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::load_save::{AutoLoadStream, AutoSaveStream};
use ::av_lib::sim_grid::SimGrid;
use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::string::EngineString;

use crate::terrain::{BrushFn, TBrushContext, Terrain, tunables};
use crate::thread_state::THREAD_STATE;
use av_api::msg;
use av_api::services::ctx;
use framework::cast::*;
use framework::message2::Subscriptions;
use framework::{match_msg, subscriptions};

/// Class ID reported for this type: 0x0b8da7db.
pub const CLSID_SURFACE_WATER: u32 = 0x0b8d_a7db;
/// IID under which the message-target subobject is exposed by the interface lookup.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// The six messages subscribed to in Init and released in Shutdown.
pub const NOTIFICATIONS: Subscriptions = subscriptions![
    msg::CityPostInit,
    msg::AdvisorSystemB,
    msg::SeedingOn,
    msg::NetworkOccupantChanged,
    msg::OccupantInserted,
    msg::OccupantRemoved,
];
/// Key of the water-info record: type 0x8a91e7ef, group 0xe98f9525, instance 4.
pub const WATER_INFO_TYPE: u32 = 0x8a91_e7ef;
pub const WATER_INFO_GROUP: u32 = 0xe98f_9525;
pub const WATER_INFO_INSTANCE: u32 = 4;
/// Instance ID given to the body-of-water grid (`SetInstanceID`, slot 6, in Init).
pub const BODY_OF_WATER_MAP_ID: u32 = 0x4be3_e78b;
/// Read's `ReadSerializable` IID for the terrain (-955526274 = 0xc70bd37e).
pub const IID_TERRAIN_SERIAL: u32 = 0xc70b_d37e;
/// Priority of the tick object (AddTickableObject/RemoveTickableObject, 192).
pub const TICK_PRIORITY: u32 = 192;

/// `WaterInfo` record (36 bytes): depth at offset 0, floats at 4, 8 and 0xc, velocity at 0x10, float at 0x1c.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TWaterInfo {
    pub depth: f32,
    pub spring: f32,
    pub level_a: f32,
    pub level_b: f32,
    pub velocity: Vector3,
    pub sediment: f32,
}

/// A flood cell map: a rect from (0, 0) to the last cell in x and z, and a grid of flags
/// of the same size, all false when initialised. Shutdown frees its rows and then the map itself.
#[derive(Clone, Debug, Default)]
pub struct FloodCellMap {
    pub rect: GridRect<i32>,
    pub cells: Vec<Vec<bool>>,
}

/// SurfaceWater.
pub struct SurfaceWater {
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): `&self` methods hand the object
    /// out (message target, view object); no `Rc` reaches them. Legacy the interface lookup form too:
    /// the game queries terrain objects through `&dyn` (COM pass 3).
    me: Weak<Self>,
    /// Whether the water has been initialised.
    pub initialized: Cell<bool>,
    /// Reference count.
    pub ref_count: Cell<i32>,
    /// The terrain.
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// A list of `TWaterInfo`, one per terrain vertex.
    pub water: RefCell<Vec<TWaterInfo>>,
    /// A list of floats.
    pub flood_cell_values: RefCell<Vec<f32>>,
    /// A linked list of integers.
    pub list_58: RefCell<std::collections::LinkedList<i32>>,
    pub animate_flag: Cell<u8>,
    pub current_level: Cell<i32>,
    pub flood_cell_map: RefCell<Option<FloodCellMap>>,
    /// A list of floats, one per terrain vertex.
    pub vertex_values: RefCell<Vec<f32>>,
    /// The body-of-water map: a sim grid of u16 values.
    pub body_of_water_map: RefCell<Option<Rc<dyn SimGridInterface<u16>>>>,
    pub update_bodies_pending: Cell<u8>,
    /// The same object as `terrain`, viewed as the concrete terrain (see
    /// `SurfaceWaterTerrain`).
    pub linked_terrain: RefCell<Option<Rc<dyn SurfaceWaterTerrain>>>,
}

/// Vertex stride of the terrain: `get_vert_index(0, 1)`, which is one row of vertices.
fn vertex_stride(t: &dyn TerrainInterface) -> i32 {
    t.get_vert_index(0, 1)
}

/// Number of vertex rows: `CellCountZ` plus one.
fn vertex_rows(t: &dyn TerrainInterface) -> i32 {
    t.cell_count_z().wrapping_add(1)
}

/// Vertex count: vertex stride times vertex rows, unsigned.
fn vertex_count(t: &dyn TerrainInterface) -> u32 {
    (vertex_stride(t).cast_unsigned()).wrapping_mul(vertex_rows(t).cast_unsigned())
}

/// Vertex rect: {0, 0, `CellCountX`, `CellCountZ`}.
fn vertex_rect(t: &dyn TerrainInterface) -> GridRect<i32> {
    GridRect { x1: 0, y1: 0, x2: t.cell_count_x(), y2: t.cell_count_z() }
}

/// What the water code reads and calls straight on the concrete terrain, with no interface slot
/// behind it. Unlike the original game, this is a second handle to the same object
/// (`SurfaceWater::ste`), set by [`SurfaceWater::link_terrain`] wherever the original writes
/// `terrain` (Init, Read, Shutdown, the destructor), so both views always agree.
pub trait SurfaceWaterTerrain {
    /// Altitude of vertex `i`, read without a bounds check in the original game.
    fn vertex_altitude(&self, i: i64) -> f32;
    /// Writes the altitude of vertex `i` (the sediment deposit of `update_flood_waters`).
    fn set_vertex_altitude(&self, i: i64, h: f32);
    /// The index offset of neighbour `k`, in the order of the x and z increments.
    fn neighbor_offset(&self, k: usize) -> i32;
    /// Bit k of the result is set when neighbour k lies inside the grid.
    fn neighbors(&self, x: i32, z: i32) -> u8;
    /// Samples the brush texture at (x, z): stores the texel in ctx at offset 0x14 and returns whether the brush covers (x, z).
    fn texture_value(&self, x: i32, z: i32, ctx: &mut TBrushContext) -> bool;
    /// Flips the internal triangulation of the terrain at x and z, with the flag b.
    fn flip_internal(&self, x: u32, z: u32, b: bool);
}

impl SurfaceWaterTerrain for Terrain {
    fn vertex_altitude(&self, i: i64) -> f32 {
        self.vertices.borrow()[i.wrap::<usize>()].altitude
    }
    fn set_vertex_altitude(&self, i: i64, h: f32) {
        self.vertices.borrow_mut()[i.wrap::<usize>()].altitude = h;
    }
    fn neighbor_offset(&self, k: usize) -> i32 {
        self.neighbor_offsets.get()[k]
    }
    fn neighbors(&self, x: i32, z: i32) -> u8 {
        self.get_neighbors(x, z).trunc::<u8>()
    }
    fn texture_value(&self, x: i32, z: i32, ctx: &mut TBrushContext) -> bool {
        get_texture_value(x, z, ctx)
    }
    fn flip_internal(&self, x: u32, z: u32, b: bool) {
        self.flip_internal_triangulation(x, z, b);
    }
}

/// `this` is unused. The texture comes from the brush resource's buffer info (its width, height
/// and pixels). Scale is the level value times the brush parameter. Angle is the description's
/// angle field when a flag byte is set, otherwise its other angle field.
/// The offset from the brush centre's cell (c * 0.0625, truncated) times 16 / (scale / width) is
/// rotated and offset by half the texture. It is truncated to 64 bits and compared as u32 with
/// width and height. Outside returns false. Inside sets the context's texel value and returns true.
/// Kept here because the terrain omits it, and only the static rain effect calls it.
pub fn get_texture_value(x: i32, z: i32, ctx: &mut TBrushContext) -> bool {
    let desc = ctx.desc.clone().expect("tBrushContext+0x20 null (the original crashes)");
    let tex = desc.texture.borrow().clone().expect("tBrushInfo+0x8 null (the original crashes)");
    let (w, h) = (tex.width, tex.height);
    let level_scale = desc.texture_values[i64::from(ctx.brush_level).wrap::<usize>()] * ctx.params.scale_b;
    let angle = if desc.angle_index.trunc::<u8>() != 0 { ctx.desc_angles[1] } else { ctx.desc_angles[0] };
    let width_f = w.to_f32_lossy();
    let pixels_per_unit = level_scale / width_f;
    let half_width = width_f * 0.5;
    let unit_scale = 16.0 / pixels_per_unit;
    let center_cx = f2i(ctx.center_x * 0.0625);
    let center_cz = f2i(0.0625 * ctx.center_y);
    let rel_x = x.wrapping_sub(center_cx).to_f32_lossy() * unit_scale;
    let rel_z = z.wrapping_sub(center_cz).to_f32_lossy() * unit_scale;
    let (sin, cos) = framework::x86_libm::sincosf(angle);
    let tx = f2l(cos * rel_x + sin * rel_z + half_width);
    if w <= tx.trunc::<u32>() {
        return false;
    }
    let tz = f2l(cos * rel_z - sin * rel_x + h.to_f32_lossy() * 0.5);
    if h <= tz.trunc::<u32>() {
        return false;
    }
    let idx = i64::from((tz.trunc::<u32>()).wrapping_mul(w).wrapping_add(tx.trunc::<u32>()).cast_signed());
    ctx.vertex_value = tex.pixels[idx.wrap::<usize>()];
    true
}

/// The terrain behind a terrain interface handle, as the view of it the surface water uses.
fn concrete_terrain(t: &Rc<dyn TerrainInterface>) -> Option<Rc<dyn SurfaceWaterTerrain>> {
    Terrain::concrete(t).map(|c| c as Rc<dyn SurfaceWaterTerrain>)
}

/// `cvttss2si` to 32 bits: out of range and NaN give 0x80000000.
fn f2i(x: f32) -> i32 {
    if x.is_nan() || x >= 2_147_483_648.0 || x < -2_147_483_648.0 { i32::MIN } else { x.trunc_sat::<i32>() }
}

/// `cvttss2si` to 64 bits: out of range and NaN give 0x8000000000000000.
fn f2l(x: f32) -> i64 {
    if x.is_nan() || x >= 9.223_372e18 || x < -9.223_372e18 { i64::MIN } else { x.trunc_sat::<i64>() }
}

/// Neighbour bits in the original's loops: `bit = (bit << 1) & 0x1fe`, from 1, eight times.
fn neighbor_bits() -> impl Iterator<Item = (usize, u8)> {
    (0..8usize).map(|k| (k, 1u8 << k))
}

/// The two water levels of a `TWaterInfo`: `f8`, and the level after it. The surface water
/// alternates between them using `f74`.
fn level(w: &TWaterInfo, k: i64) -> f32 {
    match k {
        0 => w.level_a,
        1 => w.level_b,
        2 => w.velocity.x,
        3 => w.velocity.y,
        4 => w.velocity.z,
        5 => w.sediment,
        _ => panic!("tWaterInfo+8+4*{k}: outside the record"),
    }
}

fn level_mut(w: &mut TWaterInfo, k: i64) -> &mut f32 {
    match k {
        0 => &mut w.level_a,
        1 => &mut w.level_b,
        2 => &mut w.velocity.x,
        3 => &mut w.velocity.y,
        4 => &mut w.velocity.z,
        5 => &mut w.sediment,
        _ => panic!("tWaterInfo+8+4*{k}: outside the record"),
    }
}

/// Eight neighbour direction vectors (x, y, z): (-16,0,0), (-16,0,-16), (0,0,-16), (16,0,-16), (16,0,0), (16,0,16), (0,0,16), (-16,0,16). The flow direction reads entry k's x and z.
const K_NEIGHBOR_VECTOR: [(f32, f32, f32); 8] = [
    (-16.0, 0.0, 0.0),
    (-16.0, 0.0, -16.0),
    (0.0, 0.0, -16.0),
    (16.0, 0.0, -16.0),
    (16.0, 0.0, 0.0),
    (16.0, 0.0, 16.0),
    (0.0, 0.0, 16.0),
    (-16.0, 0.0, 16.0),
];

fn neighbor_vector(k: usize) -> (f32, f32) {
    let v = K_NEIGHBOR_VECTOR[k];
    (v.0, v.2)
}

/// Maximum sediment deposited per step: 0.1.
fn max_sediment_to_deposit() -> f32 {
    f32::from_bits(0x3dcc_cccd)
}

fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

fn atm() -> Option<Rc<dyn AnimationTickManagerInterface>> {
    ::av_api::services::ctx().try_animation_tick_manager()
}

/// This exists only in Avenue: whether a terrain view draws any water, given each vertex's water record, its ground
/// altitude and the sea level. The view holds a wet vertex's water surface above its ground and a dry vertex's at the
/// sea level, and draws a row of water wherever that surface stands above the row's lowest ground. So it draws water
/// exactly when some vertex is under water (depth above zero) or its ground lies below the sea level; otherwise every
/// water row is skipped and the whole pass draws nothing.
#[must_use]
pub fn any_water_drawn(water: &[TWaterInfo], altitudes: impl IntoIterator<Item = f32>, sea_level: f32) -> bool {
    water.iter().zip(altitudes).any(|(w, altitude)| w.depth > 0.0 || altitude < sea_level)
}

impl SurfaceWater {
    /// Default construction: containers empty, numbers zero.
    pub fn new() -> Rc<Self> {
        let water = Self::unpublished();
        THREAD_STATE.with(|tls| tls.surface_waters.publish(&water));
        water
    }

    /// This exists only in Avenue: the surface water of a render-only terrain (a neighbouring city of the region),
    /// holding the city's saved water records, one 32-byte record per vertex of `terrain`. Missing records read as
    /// dry, extra ones are dropped. A city saved without a water record (one never founded) gets the water `init`
    /// gives every city before a record is read: each vertex reset to the sea level, as
    /// [`Self::reset_water_to_sea_level`] does over the whole terrain.
    ///
    /// It reads no game service: it is not published where the game looks surface waters up, never runs `init`
    /// (which binds the city and the message server), and holds no handle to `terrain`, so the two do not keep each
    /// other alive. Drawing reads only the depths.
    pub fn new_render_only(terrain: &Rc<Terrain>, water: Option<Vec<TWaterInfo>>) -> Rc<Self> {
        let surface = Self::unpublished();
        let n = terrain.vertex_count.get() as usize;
        let water = match water {
            Some(mut water) => {
                water.resize(n, TWaterInfo::default());
                water
            }
            None => {
                let sea = terrain.sea_level.get();
                let vertices = terrain.vertices.borrow();
                (0..n)
                    .map(|i| TWaterInfo {
                        depth: sea - vertices.get(i).map_or(0.0, |v| v.altitude),
                        ..TWaterInfo::default()
                    })
                    .collect()
            }
        };
        *surface.water.borrow_mut() = water;
        surface
    }

    /// This exists only in Avenue: whether a terrain view over `terrain` (the terrain this water belongs to) draws
    /// any water at all ([`any_water_drawn`]). A neighbouring city of the region that draws none needs no live water
    /// pass.
    #[must_use]
    pub fn draws_water_over(&self, terrain: &Terrain) -> bool {
        let vertices = terrain.vertices.borrow();
        any_water_drawn(&self.water.borrow(), vertices.iter().map(|v| v.altitude), terrain.get_sea_level())
    }

    /// A surface water in its initial state, not yet in the typed slot the game looks surface waters up in.
    fn unpublished() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            initialized: Cell::new(false),
            ref_count: Cell::new(0),
            terrain: RefCell::new(None),
            water: RefCell::new(Vec::new()),
            flood_cell_values: RefCell::new(Vec::new()),
            list_58: RefCell::new(std::collections::LinkedList::default()),
            animate_flag: Cell::new(0),
            current_level: Cell::new(0),
            flood_cell_map: RefCell::new(None),
            vertex_values: RefCell::new(Vec::new()),
            body_of_water_map: RefCell::new(None),
            update_bodies_pending: Cell::new(0),
            linked_terrain: RefCell::new(None),
        })
    }

    /// The surface water behind a surface-water interface handle, read from this crate's typed
    /// slot: the terrain uses methods the interface does not carry. None for a surface water this
    /// crate did not create (a test double).
    pub fn concrete(w: &Rc<dyn SurfaceWaterInterface>) -> Option<Rc<SurfaceWater>> {
        THREAD_STATE.with(|tls| tls.surface_waters.get(w))
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    fn terrain(&self) -> Rc<dyn TerrainInterface> {
        self.terrain.borrow().clone().expect("cSTESurfaceWater: +0x20 null (the original crashes)")
    }

    /// The `terrain` field, viewed as the concrete terrain.
    fn linked_terrain(&self) -> Rc<dyn SurfaceWaterTerrain> {
        self.linked_terrain
            .borrow()
            .clone()
            .expect("cSTESurfaceWater: +0x20 is not the port's cSTETerrain (link_terrain)")
    }

    /// Writes the terrain pointer, the one pointer the original keeps, and its concrete view
    /// (`ste`). The original's non-virtual terrain calls go through the same pointer (a static
    /// cast), so here the `dyn TerrainInterface` is downcast to [`Terrain`] (no interface lookup: the
    /// cast touches no reference count). Not a concrete terrain (a test double): no concrete
    /// view.
    fn link_terrain(&self, t: Option<Rc<dyn TerrainInterface>>) {
        let linked_terrain = t.as_ref().and_then(concrete_terrain);
        // The old values drop after the borrows end (a terrain's Drop may call back in).
        let old_ste = std::mem::replace(&mut *self.linked_terrain.borrow_mut(), linked_terrain);
        let old = std::mem::replace(&mut *self.terrain.borrow_mut(), t);
        drop(old_ste);
        drop(old);
    }

    fn grid(&self) -> Rc<dyn SimGridInterface<u16>> {
        self.body_of_water_map.borrow().clone().expect("cSTESurfaceWater: bodyOfWaterMap null (the original crashes)")
    }

    /// Clears the containers `f80`, `f58`, `f40` and `water` in that order, then releases `terrain`.
    /// The field Drop does the same.
    pub fn destroy(&self) {
        self.vertex_values.borrow_mut().clear();
        self.list_58.borrow_mut().clear();
        self.flood_cell_values.borrow_mut().clear();
        self.water.borrow_mut().clear();
        self.link_terrain(None);
    }

    /// Resets water to sea level over the rect, inclusive. For z in y1..=y2 and x in x1..=x2
    /// (empty when y1 > y2 or x1 > x2), vertex i = z * stride + x: depth = sea level minus altitude[i].
    /// The other float fields (all but depth) are set to zero; the velocity is kept.
    pub fn reset_water_to_sea_level(&self, r: &GridRect<i32>) {
        let mut z = r.y1;
        if z > r.y2 {
            return;
        }
        loop {
            let mut x = r.x1;
            if x <= r.x2 {
                let t = self.terrain();
                let stride = vertex_stride(&*t);
                // (f50 * z + x) as u32, zero-extended (`movl`), times 36
                let mut i = (stride.wrapping_mul(z).wrapping_add(x)).cast_unsigned() as usize;
                loop {
                    let sea = t.get_sea_level();
                    let alt = t.get_altitude_by_index(i.trunc::<i32>());
                    let mut w = self.water.borrow_mut();
                    let e = &mut w[i];
                    e.depth = sea - alt;
                    e.spring = 0.0;
                    e.level_a = 0.0;
                    e.level_b = 0.0;
                    e.sediment = 0.0;
                    if x >= r.x2 {
                        break;
                    }
                    x += 1;
                    i += 1;
                }
            }
            let more = z < r.y2;
            z += 1;
            if !more {
                break;
            }
        }
    }

    /// Saves the water info to the segment. Opens an auto-save stream (type 0x8a91e7ef, group 0xe98f9525,
    /// instance 4, version 1). If the stream is not open, returns false.
    /// Otherwise writes the vertex count (the terrain's vertex count) as u32, then for each vertex writes
    /// depth, the other float fields, the velocity (x, y, z) and the last float, each as f32. Returns true.
    pub fn save_water_info(&self, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        let st = AutoSaveStream::new(seg, WATER_INFO_TYPE, WATER_INFO_GROUP, WATER_INFO_INSTANCE, 1);
        if !st.is_open() {
            return false;
        }
        let s = st.output_stream.clone().expect("aberto");
        let n = vertex_count(&*self.terrain());
        s.set_uint32(n);
        let w = self.water.borrow();
        for i in 0..n as usize {
            let e = &w[i];
            s.set_float32(e.depth);
            s.set_float32(e.spring);
            s.set_float32(e.level_a);
            s.set_float32(e.level_b);
            s.set_float32(e.velocity.x);
            s.set_float32(e.velocity.y);
            s.set_float32(e.velocity.z);
            s.set_float32(e.sediment);
        }
        true
    }

    /// Writes the water state to the stream: writes version 1 as u16, then the terrain's serializable data, then saves the water info into the stream's DB segment. Returns false if any step is missing.
    /// The extra reference taken on the segment stream is held through Rc rather than leaked.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        let t = self.terrain.borrow().clone();
        write_serializable_rc(s, t.as_ref());
        let seg =
            s.as_db_segment_o_stream().and_then(|os| os.get_segment()).and_then(|sg| sg.as_igz_persist_db_segment());
        self.save_water_info(seg.as_ref())
    }

    /// Loads the water info from the segment. Opens an auto-load stream (same key, instance 4). If it is
    /// open and the version is 1 or less, reads the count as u32, resizes the water list to it, then reads
    /// depth, the other float fields, the velocity and the last float for each entry. Returns true;
    /// otherwise false.
    pub fn load_water_info(&self, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        let st = AutoLoadStream::new(seg, WATER_INFO_TYPE, WATER_INFO_GROUP, WATER_INFO_INSTANCE);
        if !(st.is_open() && st.version <= 1) {
            return false;
        }
        let s = st.stream.clone().expect("aberto");
        let mut n = 0u32;
        s.get_uint32(&mut n);
        if n > ::av_lib::load_save_help::MAX_VECTOR_COUNT || s.get_error() {
            return false;
        }
        let mut w = self.water.borrow_mut();
        w.resize(n as usize, TWaterInfo::default());
        for e in w.iter_mut() {
            if s.get_error() {
                return false;
            }
            s.get_float32(&mut e.depth);
            s.get_float32(&mut e.spring);
            s.get_float32(&mut e.level_a);
            s.get_float32(&mut e.level_b);
            s.get_float32(&mut e.velocity.x);
            s.get_float32(&mut e.velocity.y);
            s.get_float32(&mut e.velocity.z);
            s.get_float32(&mut e.sediment);
        }
        true
    }

    /// Reads the water state: reads a u16 version and returns false if it is above 1. Reads the terrain (class 0xc70bd37e), then gets the segment stream's DB segment and loads the water info. Returns false if any step is missing.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut v = 0u16;
        s.get_uint16(&mut v);
        if v > 1 {
            return false;
        }
        let t = ::av_lib::load_save::read_serializable::<dyn TerrainInterface>(s, false).ok().flatten();
        self.link_terrain(t);
        let seg =
            s.as_db_segment_i_stream().and_then(|is| is.get_segment()).and_then(|sg| sg.as_igz_persist_db_segment());
        self.load_water_info(seg.as_ref())
    }

    /// True when depth > 0 and the velocity has a zero component in x, y or z. NaN compares unequal, so a NaN component does not count as zero.
    pub fn is_flat_water(&self, i: i32) -> bool {
        let w = self.water.borrow();
        let e = &w[(i as isize).cast_unsigned()];
        e.depth > 0.0 && (e.velocity.x == 0.0 || e.velocity.y == 0.0 || e.velocity.z == 0.0)
    }

    /// Recomputes which water cells are connected along the map edges. Reads the neighbour-simulation setting once.
    /// Walks four edges (top row from (0,0), right column from (CellCountX-1, 0), bottom row from (0, CellCountZ-1), left column from (0,0)) in steps of deltaX/deltaZ for counts 1 to n-1, where n is the edge's vertex count: `CellCountX` + 1 for the rows, `CellCountZ` + 1 for the columns. The start vertex only seeds flatness.
    /// A run of vertices with `IsFlatWater` is a segment. A segment also ends every 64 steps. On a flat vertex inside the cells (x < `CellCountX`, z < `CellCountZ`) the deepest one is kept. For the cell outside the map, its water connection is deleted when the vertex is not navigable, or when `HasConnection` is asked until one answers true.
    /// A flat segment of 3 or more steps with no connection gets a connection of type 9 (flag false) at its deepest vertex. It is shifted forward (if the previous segment was flat) or backward (if the closing vertex is flat) while depth >= 30.0. It moves at most to the middle and stays within 3 steps of either end.
    pub fn update_neighbor_connections(&self) {
        let ns = ctx().try_neighbors_sim();
        let ns = || ns.clone().expect("spNeighborsSim null (the original crashes)");
        let water = NeighborsSimulator_ConnectionType(9);
        let t = self.terrain();
        let cx1 = t.cell_count_x().wrapping_sub(1);
        let cz1 = t.cell_count_z().wrapping_sub(1);
        // the two int[4] on the stack (-0x40 and -0x50)
        let start_x = [0, cx1, 0, 0];
        let start_z = [0, 0, cz1, 0];
        let depth = |v: i32| self.water.borrow()[(v as isize).cast_unsigned()].depth;
        for k in 0..4 {
            let t = self.terrain();
            let (x0, z0) = (start_x[k], start_z[k]);
            let flat0 = self.is_flat_water(t.get_vert_index(x0, z0));
            let (ccx, ccz) = (t.cell_count_x().cast_unsigned(), t.cell_count_z().cast_unsigned());
            let (dx, dz) = (UNC_DELTA_X[k], UNC_DELTA_Z[k]);
            // Vertices along this edge: one vertex row (the vertex stride) for the top and bottom
            // edges, one vertex column (the vertex row count) for the left and right edges. On a
            // square map both equal the stride; on a rectangular one the column must use the row
            // count, or the walk leaves the vertex grid (wider than tall) or stops short of the
            // far corner (taller than wide).
            let stride = if dx != 0 { vertex_stride(&*t).cast_unsigned() } else { vertex_rows(&*t).cast_unsigned() };
            if stride < 2 {
                continue;
            }
            let at = |i: i32| (dx.wrapping_mul(i).wrapping_add(x0), dz.wrapping_mul(i).wrapping_add(z0));
            let (mut x, mut z) = (x0, z0);
            let mut prev_flat = flat0; // -0x58
            let mut before_flat = flat0; // -0x98: flatness of the last closed segment
            let mut seg_start = 0i32; // r9
            let mut max_idx = 0i32; // r13
            let mut max_depth = 0.0f32; // -0x70
            let mut has_conn = false; // r14b
            let mut c: u32 = 1;
            loop {
                x = x.wrapping_add(dx);
                z = z.wrapping_add(dz);
                let v = t.get_vert_index(x, z);
                let f = self.is_flat_water(v);

                let seg_end: i32 = if f == prev_flat {
                    if f && (x.cast_unsigned()) < ccx && (z.cast_unsigned()) < ccz {
                        let d = depth(v);
                        if d > max_depth {
                            max_idx = c.cast_signed();
                        }
                        max_depth = if d > max_depth { d } else { max_depth };
                        let ox = UNC_OUT_X[k].wrapping_add(x);
                        let oz = UNC_OUT_Z[k].wrapping_add(z);
                        if !SurfaceWaterInterface::is_navigable(self, x, z, 0, None) {
                            ns().delete_connection(water, ox, oz);
                        } else if !has_conn {
                            has_conn = ns().has_connection(water, ox, oz);
                        }
                    }
                    if c & 0x3f != 0 {
                        c = c.wrapping_add(1);
                        if c < stride {
                            continue;
                        }
                        break;
                    }
                    c.cast_signed()
                } else {
                    // r12 still holds the previous counter
                    c.wrapping_sub(1).cast_signed()
                };
                // Closes the segment [seg_start, seg_end].
                if seg_end.wrapping_sub(seg_start) >= 3 && prev_flat && !has_conn {
                    let mid = seg_end.wrapping_add(seg_start) / 2;
                    let (mut xm, mut zm) = at(max_idx);
                    if before_flat && max_idx < mid && max_idx.wrapping_sub(seg_start) <= 2 {
                        let mut idx = max_idx.wrapping_add(1);
                        loop {
                            let (px, pz) = at(idx);
                            let d = depth(t.get_vert_index(px, pz));
                            // `ucomiss 30.0; jb`: less or unordered stops
                            if !(d >= 30.0) {
                                max_idx = idx.wrapping_sub(1);
                                break;
                            }
                            if idx >= mid || idx.wrapping_sub(seg_start) >= 3 {
                                max_idx = idx;
                                break;
                            }
                            idx = idx.wrapping_add(1);
                        }
                        (xm, zm) = at(max_idx);
                    }
                    if f && max_idx > mid && seg_end.wrapping_sub(max_idx) <= 2 {
                        let mut n = seg_end.wrapping_add(1).wrapping_sub(max_idx); // r12
                        let mut i = max_idx.wrapping_sub(1); // r13
                        loop {
                            let d = depth(t.get_vert_index(xm.wrapping_sub(dx), zm.wrapping_sub(dz)));
                            if !(d >= 30.0) {
                                break;
                            }
                            xm = xm.wrapping_sub(dx);
                            zm = zm.wrapping_sub(dz);
                            if i <= mid {
                                break;
                            }
                            i = i.wrapping_sub(1);
                            let more = n <= 2;
                            n = n.wrapping_add(1);
                            if !more {
                                break;
                            }
                        }
                    }
                    let ox = xm.wrapping_add(UNC_OUT_X[k]);
                    let oz = zm.wrapping_add(UNC_OUT_Z[k]);
                    ns().create_connection(water, ox, oz, false);
                }
                // a new segment starts at c
                has_conn = false;
                max_idx = c.cast_signed();
                seg_start = c.cast_signed();
                max_depth = 0.0;
                before_flat = prev_flat;
                prev_flat = f;
                c = c.wrapping_add(1);
                if c >= stride {
                    break;
                }
            }
        }
    }

    /// Flood fills the connected navigable cells from (x, z) with id. A queue is seeded with (x, z) and entries are taken from the front while new cells are pushed to the back.
    /// A cell whose tract value is 0 and that is navigable gets id, then pushes its neighbours in this order: x-1 (if x > 0), x+1 (if x < countX-1), z-1 (if z > 0), z+1 (if z < countZ-1).
    /// Tract counts are read once before the fill. Visited entries stay in the queue until it is cleared at the end, so a Vec with a cursor gives the same order.
    pub fn flood_fill_body_of_water(&self, x: i32, z: i32, id: u16) {
        let g = self.grid();
        let mut cells: Vec<(i32, i32)> = vec![(x, z)];
        let cx = g.get_tract_count_x();
        let cz = g.get_tract_count_z();
        let mut k = 0;
        while k < cells.len() {
            let (x, z) = cells[k];
            if g.get_tract_value(x, z) == 0 && self.is_navigable(x, z, 0, None) {
                g.set_tract_value(x, z, id);
                if x > 0 {
                    cells.push((x - 1, z));
                }
                if x < cx.wrapping_sub(1) {
                    cells.push((x + 1, z));
                }
                if z > 0 {
                    cells.push((x, z - 1));
                }
                if z < cz.wrapping_sub(1) {
                    cells.push((x, z + 1));
                }
            }
            k += 1;
        }
    }

    /// Rebuilds the body-of-water ids. When the tract count X is above 0, sets every tract value to 0 (x outer, z inner). Then, in the same order, each still-zero navigable cell starts a flood fill with the next id (1, 2, ..., truncated to u16).
    /// No return value.
    pub fn update_bodies_of_water(&self) {
        let g = self.grid();
        let cx = g.get_tract_count_x();
        let cz = g.get_tract_count_z();
        if cx <= 0 {
            return;
        }
        for x in 0..cx {
            for z in 0..cz {
                g.set_tract_value(x, z, 0);
            }
        }
        let mut id: i32 = 0;
        for x in 0..cx {
            for z in 0..cz {
                if g.get_tract_value(x, z) == 0 && self.is_navigable(x, z, 0, None) {
                    id = id.wrapping_add(1);
                    self.flood_fill_body_of_water(x, z, id.trunc::<u16>());
                }
            }
        }
    }

    /// Ends a brush scrub: empties `f40`, and the original's second handle to it is pointed at the same
    /// container. If the city is established, rebuilds neighbour connections and bodies of water.
    /// The two arguments are unused.
    pub fn end_brush_scrub(&self, _a: u32, _b: u32) {
        self.flood_cell_values.borrow_mut().clear();
        let city = ctx().city();
        if !city.get_established() {
            return;
        }
        self.update_neighbor_connections();
        self.update_bodies_of_water();
    }

    /// Adds 1.0 to the spring field (+4) of entry i.
    pub fn create_spring(&self, i: i32) {
        let mut w = self.water.borrow_mut();
        let e = &mut w[(i as isize).cast_unsigned()];
        e.spring += 1.0;
    }

    /// Advances the flood-water simulation one step. k is `f74` (which of the two levels is current)
    /// and o = 1 - k. The `f40` list is sized to `CellCountX` * `CellCountZ`, filled with 0.0, when empty.
    /// Four passes over the rect (x outer, z inner, inclusive):
    /// 1. o-level = the first float field when it is > 0, else (k-level > 0 ? -0.0 : 0.0).
    /// 2. Each vertex with k-level d > 0 spreads its water to lower neighbours: the drop to each neighbour
    ///    (the vertex's d when outside the grid and the first float field <= 0), the sum, the steepest one,
    ///    the velocity from the drops along the neighbour vectors, the cell map and the terrain's flip
    ///    (see `flip_internal`), the o-levels and sediment. Sediment is deposited on the altitude when the
    ///    speed is <= 0.1.
    /// 3. If the city is established (result unused): springs (first float field > 0) raise the o-level,
    ///    else o-level < 0.001 becomes 0. Under sea level the o-level is sea level minus altitude.
    /// 4. `f74` = o. When o == 0, depth = (the two levels summed) * 0.5: 0 under 0.01, at least 1.0.
    ///    The timer started at the top is never read, so it is left out.
    pub fn update_flood_waters(&self) {
        let t = self.terrain();
        let linked_terrain = self.linked_terrain();
        let k = i64::from(self.current_level.get());
        if self.flood_cell_values.borrow().is_empty() {
            let n = i64::from(t.cell_count_z().wrapping_mul(t.cell_count_x()));
            self.flood_cell_values.borrow_mut().resize(n.wrap::<usize>(), 0.0);
        }
        let o = 1i64.wrapping_sub(k);
        let r = self.flood_cell_map.borrow().as_ref().expect("cSTESurfaceWater+0x78 null (the original crashes)").rect;

        // First pass.
        for x in r.x1..=r.x2 {
            for z in r.y1..=r.y2 {
                let i = i64::from(t.get_vert_index(x, z));
                let mut w = self.water.borrow_mut();
                let e = &mut w[i.wrap::<usize>()];
                let s = e.spring;
                let v = if s > 0.0 {
                    s
                } else if 0.0 < level(e, k) {
                    -0.0
                } else {
                    0.0
                };
                *level_mut(e, o) = v;
            }
        }

        // Second pass.
        for x in r.x1..=r.x2 {
            for z in r.y1..=r.y2 {
                let i = i64::from(t.get_vert_index(x, z));
                self.flood_vertex(&*t, &*linked_terrain, x, z, i, k, o);
            }
        }

        ctx().city().get_established();

        // Third pass.
        for x in r.x1..=r.x2 {
            for z in r.y1..=r.y2 {
                let i = i64::from(t.get_vert_index(x, z));
                let alt = linked_terrain.vertex_altitude(i);
                let sea = t.get_sea_level();
                let mut w = self.water.borrow_mut();
                let e = &mut w[i.wrap::<usize>()];
                let s = e.spring;
                let p = level_mut(e, o);
                let cur = *p;
                if s > 0.0 {
                    if s > cur {
                        *p = s;
                    }
                } else if 0.001 > cur {
                    *p = 0.0;
                }
                if sea > alt {
                    *p = sea - alt;
                }
            }
        }

        self.current_level.set(o.trunc::<i32>());
        if o.trunc::<i32>() != 0 {
            return;
        }
        // Fourth pass.
        for x in r.x1..=r.x2 {
            for z in r.y1..=r.y2 {
                let i = i64::from(t.get_vert_index(x, z));
                let mut w = self.water.borrow_mut();
                let e = &mut w[i.wrap::<usize>()];
                let v = f32::midpoint(e.level_a, e.level_b);
                e.depth = if 0.01 > v {
                    0.0
                } else if 1.0 > v {
                    1.0
                } else {
                    v
                };
            }
        }
    }

    /// Body of the second pass for vertex i at (x, z).
    #[allow(clippy::too_many_arguments)]
    fn flood_vertex(
        &self,
        t: &dyn TerrainInterface,
        linked_terrain: &dyn SurfaceWaterTerrain,
        x: i32,
        z: i32,
        i: i64,
        k: i64,
        o: i64,
    ) {
        let (d, s) = {
            let w = self.water.borrow();
            (level(&w[i.wrap::<usize>()], k), w[i.wrap::<usize>()].spring)
        };
        if !(d > 0.0) {
            return;
        }
        let h = linked_terrain.vertex_altitude(i) + d;
        let nb = linked_terrain.neighbors(x, z);
        let mut flow = [0f32; 8];
        let mut sum = d;
        let mut maxv = 0f32;
        let mut maxk: i32 = -1;
        // xmm2 = (ax, az), xmm3 = ay; r8d/r9d/r10d and xmm1/xmm0 copy them after each drop > 0.
        let (mut ax, mut ay, mut az) = (0f32, 0f32, 0f32);
        for (n_k, bit) in neighbor_bits() {
            let diff;
            if nb & bit != 0 {
                let n = i.wrapping_add(i64::from(linked_terrain.neighbor_offset(n_k)));
                let lv = level(&self.water.borrow()[n.wrap::<usize>()], k);
                let nh = lv + linked_terrain.vertex_altitude(n);
                diff = h - nh;
                if 0.0 > diff {
                    flow[n_k] = 0.0;
                    continue;
                }
            } else {
                // `ucomiss s, 0; jb`: 0 < s or unordered gives no flow.
                if !(s <= 0.0) {
                    flow[n_k] = 0.0;
                    continue;
                }
                diff = d;
            }
            flow[n_k] = diff;
            if diff > 0.0 {
                sum += diff;
                if diff > maxv {
                    maxk = n_k.trunc::<i32>();
                }
                maxv = if diff > maxv { diff } else { maxv };
                let sq = diff * diff;
                let (vx, vz) = neighbor_vector(n_k);
                ax += vx * diff;
                az += vz * diff;
                ay -= sq;
            }
        }

        // Velocity from the drops.
        let (mut rx, mut rz) = (ax, az);
        let vel = if ax == 0.0 && (!(ay < 0.0) || az == 0.0) {
            Vector3 { x: 0.0, y: 0.0, z: 0.0 }
        } else {
            let (ax2, az2) = (ax * ax, az * az);
            let len2 = ay * ay + ax2 + az2;
            if len2 > 0.0 {
                let q = -ay / (az2 + ax2).sqrt();
                let sc = q.sqrt() / len2.sqrt();
                rx = ax * sc;
                rz = az * sc;
                Vector3 { x: rx, y: ay * sc, z: rz }
            } else {
                Vector3 { x: ax, y: ay, z: az }
            }
        };
        self.water.borrow_mut()[i.wrap::<usize>()].velocity = vel;

        // The cell the water runs into.
        if !(rx == 0.0 && rz == 0.0) {
            let cx = x.wrapping_sub(i32::from(0.0 > rx));
            let fz = i32::from(0.0 > rz);
            let ccx = t.cell_count_x();
            if (ccx.cast_unsigned()) > (cx.cast_unsigned()) {
                let cz = z.wrapping_sub(fz);
                if (t.cell_count_z().cast_unsigned()) > (cz.cast_unsigned()) {
                    let wv = (1.0 - d / sum) * d;
                    let idx = i64::from(ccx.wrapping_mul(cz).wrapping_add(cx)).wrap::<usize>();
                    let old = self.flood_cell_values.borrow()[idx];
                    if wv > old {
                        self.flood_cell_values.borrow_mut()[idx] = wv;
                        linked_terrain.flip_internal(cx.cast_unsigned(), cz.cast_unsigned(), 0.0 > rx * rz);
                    } else {
                        self.flood_cell_values.borrow_mut()[idx] = old * 0.9;
                    }
                }
            }
        }

        // `0.0 > d` never holds here (d > 0 above); kept as written.
        if 0.0 > d && maxk > 0 {
            let m = flow[maxk.wrap::<usize>()];
            for (c, f) in flow.iter_mut().enumerate() {
                if c != maxk.wrap::<usize>() {
                    *f = 0.0;
                }
            }
            sum = m + d;
        }

        // The water and the sediment go to the neighbours.
        let rr = d / sum;
        let sr = self.water.borrow()[i.wrap::<usize>()].sediment / sum;
        for (n_k, bit) in neighbor_bits() {
            if nb & bit == 0 {
                continue;
            }
            let f = flow[n_k];
            if !(f > 0.0) {
                continue;
            }
            let n = i.wrapping_add(i64::from(linked_terrain.neighbor_offset(n_k)));
            let mut w = self.water.borrow_mut();
            {
                let p = level_mut(&mut w[n.wrap::<usize>()], o);
                *p += rr * f;
            }
            let m = f * sr;
            w[i.wrap::<usize>()].sediment -= m;
            w[n.wrap::<usize>()].sediment += m;
        }
        let sed = {
            let mut w = self.water.borrow_mut();
            let e = &mut w[i.wrap::<usize>()];
            *level_mut(e, o) += d * rr;
            e.sediment
        };
        if !(sed > 0.0) {
            return;
        }
        let v = vel;
        let spd = (v.z * v.z + (v.x * v.x + v.y * v.y)).sqrt();
        if !(0.1 >= spd) {
            return;
        }
        let dep = if sed > 0.1 { max_sediment_to_deposit() } else { sed };
        linked_terrain.set_vertex_altitude(i, linked_terrain.vertex_altitude(i) + dep);
        let mut w = self.water.borrow_mut();
        w[i.wrap::<usize>()].sediment -= dep;
    }

    /// Animates the water: runs the flood-water update, then redisplays the terrain over {0, 0, stride-1, rows-1} with flags (false, true, 3). No return value.
    pub fn animate_water(&self) {
        self.update_flood_waters();
        let t = self.terrain();
        let r = GridRect { x1: 0, y1: 0, x2: vertex_stride(&*t).wrapping_sub(1), y2: vertex_rows(&*t).wrapping_sub(1) };
        t.redisplay_terrain_rect(false, true, &r, 3);
    }

    /// From vertex i, while its depth is <= 0 (NaN stops), moves to the lowest neighbour (strictly lower than the best so far, in neighbour order). Stops at a local minimum and returns that vertex.
    pub fn find_local_minimum_or_water(&self, i: i32) -> i32 {
        let t = self.terrain();
        let linked_terrain = self.linked_terrain();
        let depth = |v: i32| self.water.borrow()[i64::from(v).wrap::<usize>()].depth;
        if !(0.0 >= depth(i)) {
            return i;
        }
        let mut best = i;
        loop {
            let cur = best;
            let (mut x, mut z) = (0, 0);
            t.get_vertex(cur, &mut x, &mut z);
            let nb = linked_terrain.neighbors(x, z);
            for (k, bit) in neighbor_bits() {
                if nb & bit != 0 {
                    let n = i64::from(cur).wrapping_add(i64::from(linked_terrain.neighbor_offset(k)));
                    if linked_terrain.vertex_altitude(i64::from(best)) > linked_terrain.vertex_altitude(n) {
                        best = n.trunc::<i32>();
                    }
                }
            }
            if best == cur {
                return cur;
            }
            if !(0.0 >= depth(best)) {
                return best;
            }
        }
    }

    /// The first float is never read. Clears `basin` and `spill`, then adds `i` to `basin` when the level is at or above its altitude. Walks `basin` as it grows: a vertex above the level goes to `above` (not cleared here). Otherwise each neighbour at or below the level that has not been seen yet joins `basin`, with the start vertex excluded from the seen set. Each higher neighbour whose next neighbour further along is lower than it becomes a spill point, added to `spill` once. Uses a `Vec` in place of a list, in the same order.
    pub fn get_basin_vertices(
        &self,
        i: i32,
        _unused: f32,
        lvl: f32,
        basin: &mut Vec<i32>,
        above: &mut Vec<i32>,
        spill: &mut Vec<i32>,
    ) {
        let t = self.terrain();
        let linked_terrain = self.linked_terrain();
        basin.clear();
        spill.clear();
        let mut seen = std::collections::BTreeSet::new();
        if lvl >= linked_terrain.vertex_altitude(i64::from(i)) {
            basin.push(i);
        }
        let mut c = 0;
        while c < basin.len() {
            let v = basin[c];
            c += 1;
            let h = linked_terrain.vertex_altitude(i64::from(v));
            if !(lvl >= h) {
                above.push(v);
                continue;
            }
            let (mut x, mut z) = (0, 0);
            t.get_vertex(v, &mut x, &mut z);
            let nb = linked_terrain.neighbors(x, z);
            for (k, bit) in neighbor_bits() {
                if nb & bit == 0 {
                    continue;
                }
                let n = i64::from(v).wrapping_add(i64::from(linked_terrain.neighbor_offset(k)));
                let hn = linked_terrain.vertex_altitude(n);
                if hn > h {
                    let (mut x2, mut z2) = (0, 0);
                    t.get_vertex(n.trunc::<i32>(), &mut x2, &mut z2);
                    let nb2 = linked_terrain.neighbors(x2, z2);
                    if nb2 & bit != 0 {
                        let nn = i64::from(n.trunc::<i32>()).wrapping_add(i64::from(linked_terrain.neighbor_offset(k)));
                        if hn > linked_terrain.vertex_altitude(nn) {
                            if !spill.contains(&(n.trunc::<i32>())) {
                                spill.push(n.trunc::<i32>());
                            }
                            continue;
                        }
                    }
                }
                let n = n.trunc::<i32>();
                if seen.insert(n) {
                    basin.push(n);
                }
            }
        }
    }

    /// Starts the rect empty, with inverted extremes. Finds the local minimum or water vertex for `i`, and does nothing unless the brush covers that vertex and the context's field differs from the descriptor's. Surface = max(0, depth) + altitude, and level = amount + surface. Uses the basin at that level, but when a spill point lies outside the brush, uses the basin at the surface instead, with level = surface. Each basin vertex below the level gets depth = level - altitude (at most `kMaxTerrainHeight`) and grows the rect.
    pub fn rain_static(&self, i: i32, ctx: &mut TBrushContext, rect: &mut GridRect<i32>, amount: f32) {
        *rect = GridRect { x1: i32::MAX, y1: i32::MAX, x2: i32::MIN, y2: i32::MIN };
        let v = self.find_local_minimum_or_water(i);
        let t = self.terrain();
        let linked_terrain = self.linked_terrain();
        let covered = |ctx: &mut TBrushContext, n: i32| {
            let (mut x, mut z) = (0, 0);
            t.get_vertex(n, &mut x, &mut z);
            linked_terrain.texture_value(x, z, ctx)
                && ctx.vertex_value != ctx.desc.as_ref().expect("tBrushContext+0x20").neutral_value
        };
        if !covered(ctx, v) {
            return;
        }
        let d = self.water.borrow()[i64::from(v).wrap::<usize>()].depth;
        let s0 = (if 0.0 > d { 0.0 } else { d }) + linked_terrain.vertex_altitude(i64::from(v));
        let mut lvl = amount + s0;
        let (mut basin, mut above, mut spill) = (Vec::new(), Vec::new(), Vec::new());
        self.get_basin_vertices(v, s0, lvl, &mut basin, &mut above, &mut spill);
        if !spill.clone().into_iter().all(|n| covered(ctx, n)) {
            self.get_basin_vertices(v, s0, s0, &mut basin, &mut above, &mut spill);
            lvl = s0;
        }
        let max = tunables().max_terrain_height;
        for &n in &basin {
            let alt = linked_terrain.vertex_altitude(i64::from(n));
            let dn = self.water.borrow()[i64::from(n).wrap::<usize>()].depth;
            if !(lvl > alt + dn) {
                continue;
            }
            {
                let mut w = self.water.borrow_mut();
                let e = &mut w[n.cast_unsigned() as usize];
                let nd = lvl - linked_terrain.vertex_altitude(i64::from(n.cast_unsigned()));
                e.depth = nd;
                if nd > max {
                    e.depth = max;
                }
            }
            let (mut x, mut z) = (0, 0);
            t.get_vertex(n, &mut x, &mut z);
            if rect.x1 > x {
                rect.x1 = x;
            }
            if rect.x2 < x {
                rect.x2 = x;
            }
            if rect.y1 > z {
                rect.y1 = z;
            }
            if rect.y2 < z {
                rect.y2 = z;
            }
        }
    }

    /// When the flag is set, returns the rain brush function `BrushFnRain` as `Some`. Otherwise runs `rain_static` and returns `None`.
    pub fn rain(&self, i: i32, ctx: &mut TBrushContext, rect: &mut GridRect<i32>, amount: f32) -> Option<BrushFn> {
        if self.animate_flag.get() != 0 {
            return Some(Terrain::brush_fn_rain);
        }
        self.rain_static(i, ctx, rect, amount);
        None
    }

    /// Returns the class ID 0x0b8da7db.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_SURFACE_WATER
    }
}

/// Concrete type behind the surface-water interface. The terrain calls its non-virtual methods directly. Keyed by class ID 0x0b8da7db, which the interface query does not answer.
impl framework::object::InterfaceId for SurfaceWater {
    const IID: u32 = CLSID_SURFACE_WATER;
}
framework::role_slot!(SurfaceWater);

impl Object for SurfaceWater {
    // Interfaces answered by the query, plus the concrete one above.
    framework::interfaces! { SurfaceWater {
        dyn MessageTarget2Interface,
        dyn Object,
        dyn SurfaceWaterInterface,
        struct SurfaceWater,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // The count is observable behaviour: the last release runs shutdown and drops the object. The class is not in the counted-classes list. `RefCount::release` runs the action below a count of 2, the same threshold, but returns 0 there.
            // AddRef increments the reference count and returns it.
            framework::refcount::Op::AddRef => {
                let n = self.ref_count.get().wrapping_add(1);
                self.ref_count.set(n);
                n.cast_unsigned()
            }
            // If the count is 2 or more, decrements it and returns it. Otherwise runs shutdown and the deleting destructor (the Rc's drop frees the memory here), and returns 0.
            framework::refcount::Op::Release => {
                let n = self.ref_count.get();
                if n >= 2 {
                    self.ref_count.set(n - 1);
                    return (n - 1).cast_unsigned();
                }
                SurfaceWaterInterface::shutdown(self);
                self.destroy();
                0
            }
            framework::refcount::Op::Get => self.ref_count.get().cast_unsigned(),
        }
    }
}

impl MessageTarget2Interface for SurfaceWater {
    /// Always returns true. Handles these messages:
    /// - 0x89d3e9f3: the void1 occupant, viewed as a network occupant, when data1 is nonzero, it has network flag 0x40000, and the traffic network map is present. Takes its cell from its position. For each active edge bit 0..3, checks the neighbouring cell in direction (-1,0), (0,-1), (1,0) or (0,1) if it lies inside [0, CellCount-1). If `FindNetworkOccupant(x, z, 0x1f4f, true)` finds an occupant with flag 0x40000 that is not usable, it counts as found. If none is found, calls `UpdateBodiesOfWater`. Releases the occupant.
    /// - 0x99ef1142/0x99ef1143 with data3 == 0x2890d4de: the void1 occupant as a power pole occupant, when not a preview. Takes its cell. If `GetWaterDepthForCell` is above 0, sets an internal flag to 1.
    /// - 0x86ad10ee: calls `AnimateWater` when the flag is set.
    /// - 0x66956814: when the internal flag is set, calls `UpdateBodiesOfWater` and clears the flag.
    /// - 0x26d31ec1 (only when the city is established) and 0x26d31ec4: calls `UpdateNeighborConnections` and `UpdateBodiesOfWater`.
    fn do_message(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::NetworkOccupantChanged(m) => {
                self.on_network_occupant(m.occupant, m.flag_set);
            }
            msg::OccupantInserted(_) | msg::OccupantRemoved(_) => {
                if msg.get_data(3) != 0x2890_d4de {
                    return true;
                }
                // The pole is the message's typed object payload.
                let pole = framework::message2::take_unknown::<dyn av_iface::OccupantInterface>(&**msg)
                    .and_then(|o| o.as_power_pole_occupant());
                if let Some(p) = pole
                    && !p.is_preview() {
                        let (mut x, mut z) = (0, 0);
                        p.get_cell(&mut x, &mut z);
                        if self.get_water_depth_for_cell(x, z) > 0.0 {
                            self.update_bodies_pending.set(1);
                        }
                    }
                    // The query's add-ref and release correspond to the Rc clone and its drop here.
            }
            msg::AnimationTick(_) => {
                if self.animate_flag.get() != 0 {
                    self.animate_water();
                }
            }
            msg::Daily(_) => {
                if self.update_bodies_pending.get() != 0 {
                    self.update_bodies_of_water();
                    self.update_bodies_pending.set(0);
                }
            }
            msg::CityPostInit(_) => {
                if ctx().city().get_established() {
                    self.update_neighbor_connections();
                    self.update_bodies_of_water();
                }
            }
            msg::AdvisorSystemB(_) => {
                self.update_neighbor_connections();
                self.update_bodies_of_water();
            }
            _ => {}
        });
        true
    }
}

/// Interface ID of the power-pole occupant interface, queried in `do_message`.
pub const IID_POWER_POLE_OCCUPANT: u32 = 0xa8c8_6142;
/// Interface ID of the concrete network occupant, queried in `do_message`.
pub const IID_C_NETWORK_OCCUPANT: u32 = 0xa821_ef94;
/// Edge direction offsets for `do_message`, indexed by edge bit 0..3.
pub const EDGE_DX: [i32; 4] = [-1, 0, 1, 0];
pub const EDGE_DZ: [i32; 4] = [0, -1, 0, 1];
/// Delta X per neighbour direction for `UpdateNeighborConnections`.
pub const UNC_DELTA_X: [i32; 4] = [1, 0, 1, 0];
pub const UNC_DELTA_Z: [i32; 4] = [0, 1, 0, 1];
/// Output X/Z offsets per neighbour direction for `UpdateNeighborConnections`.
pub const UNC_OUT_X: [i32; 4] = [0, 1, 0, -1];
pub const UNC_OUT_Z: [i32; 4] = [-1, 0, 1, 0];
/// Occupant type that `is_navigable` asks the occupant manager for.
pub const NAV_OCCUPANT_TYPE: u32 = 0x2890_d4de;

impl SurfaceWater {
    /// The occupant comes from querying the unknown interface for the network occupant IID. `data1` is true when the message's first data field is nonzero.
    fn on_network_occupant(&self, occupant: Option<Rc<dyn NetworkOccupantInterface>>, has_data: bool) -> bool {
        let Some(occ) = occupant else { return true };
        if has_data
            && occ.has_network_flag(0x40000)
            && let Some(tnm) = ctx().try_traffic_network_map()
        {
            let city = ctx().city();
            let mut p = [0f32; 3];
            occ.as_occupant().expect("AsOccupant (the original does not test)").get_position(&mut p);
            let (mut cx, mut cz) = (0, 0);
            city.position_to_cell(p[0], p[2], &mut cx, &mut cz);
            let edges = occ.get_active_edges().trunc::<u8>();
            let mut found = false;
            for k in 0..4 {
                if edges >> k & 1 == 0 {
                    continue;
                }
                let x = EDGE_DX[k].wrapping_add(cx);
                let z = EDGE_DZ[k].wrapping_add(cz);
                if (x | z) < 0 {
                    continue;
                }
                if x >= city.cell_count_x().wrapping_sub(1) || z >= city.cell_count_z().wrapping_sub(1) {
                    continue;
                }
                let Some(n) = tnm.find_network_occupant_of_type(x, z, 0x1f4f, true) else { continue };
                if n.has_network_flag(0x40000) && !n.is_usable() {
                    found = true;
                }
            }
            if !found {
                self.update_bodies_of_water();
            }
        }
        // The query's add-ref and release correspond to the Rc clone and its drop here.
        true
    }
}

impl SurfaceWaterInterface for SurfaceWater {
    /// Runs once, guarded by the init flag. Takes the terrain as the terrain link; if it is null, returns false. Sizes the water info and the per-vertex value array to the vertex count, zeroing the water info and setting the values to 0.0. Builds the cell map if absent, and clears the two mode flags. Builds the body-of-water grid if absent (ref count 1, init flag 1, tract size 1, instance ID 0x4be3e78b). Registers the six message notifications with the message system. Adds this as an agent to the simulator (type 4, flag 2). Adds this as a tickable object (192) with the tick manager. Resets water to the terrain's sea level. Calls the city's `GetEstablished` (result unused). Sets the init flag to 1, and returns true.
    fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        let t = ctx().try_terrain();
        self.link_terrain(t.clone());
        let Some(t) = t else {
            return false;
        };
        let n = vertex_count(&*t) as usize;
        self.water.borrow_mut().resize(n, TWaterInfo::default());
        self.vertex_values.borrow_mut().resize(n, 0.0);
        if self.flood_cell_map.borrow().is_none() {
            let vx = vertex_stride(&*t);
            let vz = vertex_rows(&*t);
            let cells = vec![vec![false; vz.max(0).wrap::<usize>()]; vx.max(0).wrap::<usize>()];
            *self.flood_cell_map.borrow_mut() =
                Some(FloodCellMap { rect: GridRect { x1: 0, y1: 0, x2: vx - 1, y2: vz - 1 }, cells });
        }
        self.animate_flag.set(0);
        self.current_level.set(0);
        if self.body_of_water_map.borrow().is_none() {
            let g = SimGrid::<u16>::new();
            g.init();
            framework::refcount::add_ref(&*g); // Increments the reference count.
            let g: Rc<dyn SimGridInterface<u16>> = g;
            *self.body_of_water_map.borrow_mut() = Some(g.clone());
            g.set_tract_size(1);
            g.set_instance_id(BODY_OF_WATER_MAP_ID);
        }
        let target = self.as_target();
        if let (Some(ms), Some(tg)) = (ms2(), target.as_ref()) {
            NOTIFICATIONS.add(&*ms, tg);
        }
        if let Some(sim) = ctx().try_simulator() {
            sim.add_agent(target.as_ref(), 4, &EngineString::from_str("cSTESurfaceWater"), 2);
        }
        if let Some(a) = atm() {
            a.add_tickable_object(target.as_ref(), TICK_PRIORITY);
        }
        self.reset_water_to_sea_level(&vertex_rect(&*t));
        ctx().city().get_established();
        self.initialized.set(true);
        true
    }

    /// Does nothing and returns true if not initialized. Otherwise clears the init flag and removes this as a tickable object (192). Removes this agent from the city's simulator, removes the six message notifications, clears the water info, releases the terrain link, shuts down and releases the body-of-water grid, and frees the cell map. Returns true.
    fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.initialized.set(false);
        let target = self.as_target();
        if let Some(a) = atm() {
            a.remove_tickable_object(target.as_ref(), TICK_PRIORITY);
        }
        if let Some(sim) = ctx().city().get_simulator() {
            sim.remove_agent_by_target(target.as_ref());
        }
        if let (Some(ms), Some(tg)) = (ms2(), target.as_ref()) {
            NOTIFICATIONS.remove(&*ms, tg);
        }
        self.water.borrow_mut().clear();
        self.link_terrain(None);
        let g = self.body_of_water_map.borrow_mut().take();
        if let Some(g) = g {
            g.shutdown();
            framework::refcount::release(&*g); // Drops a reference count.
        }
        *self.flood_cell_map.borrow_mut() = None;
        true
    }

    /// Returns the water depth stored for vertex `i`.
    fn get_water_depth_at_vertex(&self, i: i32) -> f32 {
        self.water.borrow()[(i as isize).cast_unsigned()].depth
    }

    /// Returns the water depth for cell (x, z). Looks up the vertex index from the terrain. Takes the lower of the depths at that vertex and the next one, then reduces it by the lower of the two depths at the offset vertices. Never returns a negative value.
    fn get_water_depth_for_cell(&self, x: i32, z: i32) -> f32 {
        let t = self.terrain();
        let i = t.get_vert_index(x, z);
        let stride = vertex_stride(&*t);
        let w = self.water.borrow();
        let at = |k: i32| w[(k as isize).cast_unsigned()].depth;
        let a = at(i);
        let b = at(i.wrapping_add(1));
        let m = if a > b { b } else { a };
        let c = at(stride.wrapping_add(1).wrapping_add(i));
        let m = if c < m { c } else { m };
        let d = at(i.wrapping_add(stride));
        let m = if d < m { d } else { m };
        if m > 0.0 { m } else { 0.0 }
    }

    /// Returns whether a vessel can navigate the square of radius `r` around (x, z). Walks every cell in the square from (x-r, z-r) to (max(x+r, x-r), max(z+r, z-r)) in spiral order. Every cell must be inside the city bounds and have draft clearance. If a lot is given, the lot found at the cell's centre at sea level must be empty or be that lot. A network occupant in a cell with flag 0x40000 decides at once: returns false if `GetPassageCeiling` returns false, otherwise navigable only if ceiling - (altitude + depth) >= 20.0. Otherwise a power pole in the cell makes it non-navigable. An empty spiral is navigable.
    fn is_navigable(&self, x: i32, z: i32, r: i32, lot: Option<&Rc<dyn LotInterface>>) -> bool {
        let (x0, z0) = (x.wrapping_sub(r), z.wrapping_sub(r));
        let (x1, z1) = (r.wrapping_add(x), r.wrapping_add(z));
        let mut it = ::av_lib::spiral_iterator::SpiralIterator {
            cur_x: x,
            cur_z: z,
            leg_end_x: x.wrapping_add(1),
            leg_end_z: z,
            min_x: x0,
            min_z: z0,
            max_x: if x0 > x1 { x0 } else { x1 },
            max_z: if z1 < z0 { z0 } else { z1 },
            mode: 1,
            leg_len: 1,
            state: 0,
            axis: 1,
            blocked_mask: 0,
            ring_counter: 0,
        };
        let (mut cx, mut cz) = (0, 0);
        // -0x60: the position's x after the lot test. The original reads it as the ceiling when
        // GetPassageCeiling leaves it unwritten (stack garbage, or the occupant list's header
        // from the previous cell); 0.0 here.
        let mut l60 = 0.0f32;
        while it.get_next(&mut cx, &mut cz) {
            let city = ctx().city();
            if !city.cell_is_in_bounds(cx, cz) {
                return false;
            }
            if !self.has_draft_clearance(cx, cz) {
                return false;
            }
            if let Some(lot) = lot {
                let sea = ctx().terrain().get_sea_level();
                let mut p = Vector3 { x: 0.0, y: sea, z: 0.0 };
                city.cell_center_to_position(cx, cz, &mut p.x, &mut p.z);
                l60 = p.x;
                let found = ctx().lot_manager().get_lot_by_position(&p);
                if let Some(found) = found
                    && Rc::as_ptr(&found).cast::<()>() != Rc::as_ptr(lot).cast::<()>()
                {
                    return false;
                }
            }
            let tnm = ctx().traffic_network_map();
            if let Some(n) = tnm.find_network_occupant_of_type(cx, cz, 0x1f4f, true)
                && n.has_network_flag(0x40000)
            {
                if !n.get_passage_ceiling(&mut l60) {
                    return false;
                }
                let v = i64::from(self.terrain().get_vert_index(cx, cz));
                let s = self.linked_terrain().vertex_altitude(v) + self.water.borrow()[v.wrap::<usize>()].depth;
                return l60 - s >= 20.0;
            }
            let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
            let cell = [cx, cz];
            let om = ctx().occupant_manager();
            if om.get_occupants_by_standard_city_cells(
                &mut list,
                Some(&cell),
                Some(&cell),
                NAV_OCCUPANT_TYPE,
                0xffff_ffff,
            ) {
                let mut pole = false;
                for o in &list {
                    if let Some(p) = o.as_power_pole_occupant() {
                        let (mut px, mut pz) = (0, 0);
                        p.get_cell(&mut px, &mut pz);
                        if px == cx && pz == cz {
                            pole = true;
                        }
                    }
                    // The occupant's release and the pole's: the Rc drops.
                }
                if pole {
                    return false;
                }
            }
        }
        true
    }

    /// Converts the position to a cell, then returns `is_navigable` for that cell with radius `r` and the lot.
    fn is_navigable_at(&self, p: Vector3, r: i32, lot: Option<&Rc<dyn LotInterface>>) -> bool {
        let city = ctx().city();
        let (mut x, mut z) = (0, 0);
        city.position_to_cell(p.x, p.z, &mut x, &mut z);
        self.is_navigable(x, z, r, lot)
    }

    /// Returns the body-of-water grid.
    fn get_body_of_water_map(&self) -> Option<Rc<dyn SimGridInterface<u16>>> {
        self.body_of_water_map.borrow().clone()
    }

    /// Returns the altitude at which flooding would occur at (x, z). At the cell's vertex, the water surface (altitude + depth) is used when there is water, otherwise sea level. This is raised to the surface of any neighbour inside the grid that has water. A NaN depth counts as no water. When a max comparison involves NaN, the second value is kept.
    fn altitude_at_which_flooding_will_occur(&self, x: i32, z: i32) -> f32 {
        let t = self.terrain();
        let linked_terrain = self.linked_terrain();
        let i = i64::from(t.get_vert_index(x, z));
        let maxss = |a: f32, b: f32| if a > b { a } else { b };
        let sea = t.get_sea_level();
        let d = self.water.borrow()[i.wrap::<usize>()].depth;
        let s = linked_terrain.vertex_altitude(i) + d;
        let mut r = if 0.0 < d { maxss(s, sea) } else { sea };
        let (mut vx, mut vz) = (0, 0);
        t.get_vertex(i.trunc::<i32>(), &mut vx, &mut vz);
        let nb = linked_terrain.neighbors(vx, vz);
        for (k, bit) in neighbor_bits() {
            if nb & bit == 0 {
                continue;
            }
            let n = i.wrapping_add(i64::from(linked_terrain.neighbor_offset(k)));
            let dn = self.water.borrow()[n.wrap::<usize>()].depth;
            let sn = dn + linked_terrain.vertex_altitude(n);
            if 0.0 < dn {
                r = maxss(sn, r);
            }
        }
        r
    }

    /// Returns a copy of the water velocity at (x, z).
    fn get_water_velocity(&self, x: i32, z: i32) -> Vector3 {
        let i = self.terrain().get_vert_index(x, z);
        self.water.borrow()[(i as isize).cast_unsigned()].velocity
    }

    /// Returns the water type at (x, z). Returns 0 when the depth is zero or negative (NaN does not take this branch). Otherwise returns 2 when sea level is below the surface (depth + altitude) or the two are unordered, and 3 otherwise.
    fn get_water_type(&self, x: i32, z: i32) -> i32 {
        let t = self.terrain();
        let i = t.get_vert_index(x, z);
        let depth = self.water.borrow()[(i as isize).cast_unsigned()].depth;
        if 0.0 >= depth {
            return 0;
        }
        let surf = depth + t.get_altitude_by_index(i);
        let sea = t.get_sea_level();
        if sea < surf || sea.is_nan() || surf.is_nan() { 2 } else { 3 }
    }

    /// Returns whether the cell has draft clearance, meaning its water depth is greater than 5.0.
    fn has_draft_clearance(&self, x: i32, z: i32) -> bool {
        self.get_water_depth_for_cell(x, z) > 5.0
    }
}

/// In production, the terrain link is set by the class factory's init or read, and is reached through the terrain's local minimum lookup.
#[cfg(test)]
mod tests_link_terrain;

/// Rectangular giant-city maps (wider than tall and taller than wide) next to square ones.
#[cfg(test)]
mod tests_rect_map;

#[cfg(test)]
mod tests_any_water_drawn {
    use super::*;

    fn depth(d: f32) -> TWaterInfo {
        TWaterInfo { depth: d, ..TWaterInfo::default() }
    }

    /// Behaviour: a terrain draws water when one vertex is under water or one vertex's ground lies below the sea
    /// level, and draws none when every vertex is dry ground at or above the sea level (also with no vertex at all).
    /// Why: a dry vertex's water surface sits at the sea level, so a row of water shows only where it rises above the
    /// row's lowest ground; a neighbouring city of dry ground would otherwise run a live water pass every frame that
    /// draws nothing.
    #[test]
    fn water_is_drawn_only_over_wet_or_sunken_ground() {
        let sea = 250.0;
        let dry = [depth(0.0), depth(-3.0), depth(0.0)];
        assert!(!any_water_drawn(&dry, [250.0, 260.0, 400.0], sea), "dry ground at or above the sea");
        assert!(any_water_drawn(&dry, [250.0, 249.5, 400.0], sea), "ground below the sea level");
        let wet = [depth(0.0), depth(0.25), depth(0.0)];
        assert!(any_water_drawn(&wet, [300.0, 300.0, 300.0], sea), "a lake above the sea level");
        assert!(!any_water_drawn(&[], [200.0], sea), "no vertex");
        assert!(!any_water_drawn(&[depth(f32::NAN)], [f32::NAN], sea), "an unreadable record reads as dry");
    }
}

#[cfg(test)]
mod seam_tests {
    //! The occupant-inserted message carries the occupant; the pole is found through the occupant's power-pole accessor, and `IsPreview` is called on it.
    use super::*;
    use av_api::msg::MessageId;
    use framework::message2::{Message2, StandardMessage};

    /// A power pole that counts how often it was asked whether it is a preview.
    struct Pole {
        preview_calls: std::cell::Cell<u32>,
    }
    impl Object for Pole {}
    impl av_iface::FakePowerPoleOccupantInterface for Pole {
        fn is_preview(&self) -> bool {
            self.preview_calls.set(self.preview_calls.get() + 1);
            true
        }
    }
    /// An occupant that answers the power-pole interface.
    struct Occ {
        pole: Rc<Pole>,
    }
    impl Object for Occ {}
    impl av_iface::FakeOccupantInterface for Occ {
        fn as_power_pole_occupant(&self) -> Option<Rc<dyn PowerPoleOccupantInterface>> {
            Some(self.pole.clone())
        }
    }

    #[test]
    fn occupant_inserted_finds_the_power_pole() {
        let w = SurfaceWater::new();
        let pole = Rc::new(Pole { preview_calls: std::cell::Cell::new(0) });
        let occ = Rc::new(Occ { pole: pole.clone() });
        let m = StandardMessage::with_type(<msg::OccupantInserted as MessageId>::ID);
        m.set_data(3, 0x2890_d4de);
        m.set_unknown(Some(av_iface::occupant_handle(occ.clone())));
        let m: MessageRef = m;
        assert!(MessageTarget2Interface::do_message(&*w, &m));
        assert_eq!(pole.preview_calls.get(), 1);
        // GetData3 != 0x2890d4de: not a power pole, no interface lookup
        m.set_data(3, 0);
        assert!(MessageTarget2Interface::do_message(&*w, &m));
        assert_eq!(pole.preview_calls.get(), 1);
    }
}

#[cfg(test)]
mod tests_corrupt_counts {
    use super::*;
    use av_testkit::RamSegment;

    /// Behaviour: a water info count of 0xFFFFFFFF fails the load and leaves the water list empty. Why: the count is read from the file and sizes the list.
    #[test]
    fn huge_water_count_is_rejected() {
        let seg = RamSegment::new();
        let mut b = 1u16.to_le_bytes().to_vec();
        b.extend(u32::MAX.to_le_bytes());
        seg.set_record(WATER_INFO_TYPE, WATER_INFO_GROUP, WATER_INFO_INSTANCE, b);
        let w = SurfaceWater::new();
        assert!(!w.load_water_info(Some(&seg.segment())));
        assert!(w.water.borrow().is_empty());
    }
}
