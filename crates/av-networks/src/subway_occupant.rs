//! The subway tunnel: an underground occupant whose path-bottom quadrilateral (four vertices, set up by `init_path_bottom_quad`) is what `get_altitude` interpolates to give the height of the paths.
//! The base-class part and the virtual calls on `this` go through [`UndergroundOccupantHost`] (and [`SubwayOccupantHost`]), which the complete object implements.

use av_iface::prelude::RoleLookup;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::*;

use crate::network_model::VfV3fC4ubT2f;
use crate::network_occupant as no;
use crate::network_occupant_with_pre_built_model::{
    IID_PATH_INFO, PRE_BUILT_PATH_INFO_GROUP, PRE_BUILT_PATH_INFO_TYPE,
};
use crate::pipe_occupant::{
    DIAGONAL_PIECE_EDGE0_VERT_INDICES, DIAGONAL_PIECE_HINGE_VERT_INDICES, PieceTables, diagonal_edge_percentages,
    geometry_info, vert,
};
use crate::thread_state::THREAD_STATE;
use crate::underground_occupant::{
    self as uo, CustomGeometryRef, PIECE_4B00, PIECE_300, UndergroundOccupant, UndergroundOccupantHost,
};
use framework::cast::*;

/// Class identifier, also used as the query IID, the IID passed to `init`, and the sort value when no piece applies (as a signed value, -904513713).
pub const CLSID_SUBWAY_OCCUPANT: u32 = 0xca16_374f;
/// Network type of subways: 7 (metro).
pub const SUBWAY_NETWORK_TYPE: u32 = 7;
/// Model instance offset reported for subways.
pub const SUBWAY_MODEL_INSTANCE_OFFSET: u32 = 0x700_0000;
/// Version of the subway's serialized record, used by write and read.
pub const SUBWAY_VERSION: u16 = 2;
/// The sort value uses the piece when the 0x6000000 network flag is set.
pub const SORT_PIECE_NETWORK_FLAG: u32 = 0x600_0000;
/// The path instance is the piece id with the 0x6000000 flag set.
pub const SUBWAY_PATH_PIECE_FLAG: u32 = 0x600_0000;
/// Height factor applied to each lane in `get_altitude`; the result is then offset by -0.5.
pub const ALTITUDE_SCALE: f32 = 0.0625;
pub const ALTITUDE_OFFSET: f32 = -0.5;
/// The subway's custom geometry uses the same values as the pipe's.
pub const SUBWAY_WALL_TEXTURE: u32 = 0x095a_8d70;
pub const SUBWAY_TRENCH_TEXTURE: u32 = 0xe95a_8d8d;

/// Vertices of the diagonal piece (21 entries).
pub const DIAGONAL_PIECE_VERTS: [VfV3fC4ubT2f; 21] = [
    vert(0.0, 0.0, 0.0),
    vert(-8.0, 0.0, 8.0),
    vert(1.033, 0.0, 1.033),
    vert(-5.935, 0.0, 8.0),
    vert(2.769, 2.971, 2.769),
    vert(-2.463, 2.971, 8.0),
    vert(5.231, 2.971, 5.231),
    vert(2.463, 2.971, 8.0),
    vert(6.967, 0.0, 6.967),
    vert(5.935, 0.0, 8.0),
    vert(8.0, 0.0, 8.0),
    vert(6.967, 0.0, 6.967),
    vert(8.0, 0.0, 5.935),
    vert(5.231, 2.971, 5.231),
    vert(8.0, 2.971, 2.463),
    vert(2.769, 2.971, 2.769),
    vert(8.0, 2.971, -2.463),
    vert(1.033, 0.0, 1.033),
    vert(8.0, 0.0, -5.935),
    vert(0.0, 0.0, 0.0),
    vert(8.0, 0.0, -8.0),
];

/// Vertices of the straight piece (12 entries).
pub const STRAIGHT_PIECE_VERTS: [VfV3fC4ubT2f; 12] = [
    vert(-8.0, 0.0, -8.0),
    vert(-8.0, 0.0, 8.0),
    vert(-4.197, 0.0, -8.0),
    vert(-4.197, 0.0, 8.0),
    vert(-1.741, 2.971, -8.0),
    vert(-1.741, 2.971, 8.0),
    vert(1.741, 2.971, -8.0),
    vert(1.741, 2.971, 8.0),
    vert(4.197, 0.0, -8.0),
    vert(4.197, 0.0, 8.0),
    vert(8.0, 0.0, -8.0),
    vert(8.0, 0.0, 8.0),
];
/// Vertices of the top of the straight zipper piece (12 entries).
pub const STRAIGHT_ZIPPER_PIECE_TOP_VERTS: [VfV3fC4ubT2f; 12] = [
    vert(-8.0, 0.0, -8.0),
    vert(-8.0, 0.0, 8.0),
    vert(-4.197, 0.0, -8.0),
    vert(-4.197, 0.0, 8.0),
    vert(-1.741, 2.971, -8.0),
    vert(-1.741, 2.971, 4.0),
    vert(1.741, 2.971, -8.0),
    vert(1.741, 2.971, 4.0),
    vert(4.197, 0.0, -8.0),
    vert(4.197, 0.0, 8.0),
    vert(8.0, 0.0, -8.0),
    vert(8.0, 0.0, 8.0),
];
/// Vertices of the bottom of the straight zipper piece (12 entries).
pub const STRAIGHT_ZIPPER_PIECE_BOTTOM_VERTS: [VfV3fC4ubT2f; 12] = [
    vert(-8.0, 0.0, -8.0),
    vert(-8.0, 0.0, 8.0),
    vert(-4.197, 0.0, -8.0),
    vert(-4.197, 0.0, 8.0),
    vert(-3.483, -3.555, -8.0),
    vert(-3.483, -3.555, 8.0),
    vert(3.483, -3.555, -8.0),
    vert(3.483, -3.555, 8.0),
    vert(4.197, 0.0, -8.0),
    vert(4.197, 0.0, 8.0),
    vert(8.0, 0.0, -8.0),
    vert(8.0, 0.0, 8.0),
];
/// Vertices of the top of the straight cap (12 entries).
pub const STRAIGHT_CAP_TOP_VERTS: [VfV3fC4ubT2f; 12] = [
    vert(-8.0, 0.0, 0.0),
    vert(-8.0, 0.0, 8.0),
    vert(-4.197, 0.0, 0.0),
    vert(-4.197, 0.0, 8.0),
    vert(-1.741, 2.971, 0.0),
    vert(-1.741, 2.971, 8.0),
    vert(1.741, 2.971, 0.0),
    vert(1.741, 2.971, 8.0),
    vert(4.197, 0.0, 0.0),
    vert(4.197, 0.0, 8.0),
    vert(8.0, 0.0, 0.0),
    vert(8.0, 0.0, 8.0),
];
/// Vertices of the end of the straight cap (6 entries).
pub const STRAIGHT_CAP_END_VERTS: [VfV3fC4ubT2f; 6] = [
    vert(-4.197, 0.0, 0.0),
    vert(-2.612, -4.528, 0.0),
    vert(-1.741, 2.971, 0.0),
    vert(2.612, -4.528, 0.0),
    vert(1.741, 2.971, 0.0),
    vert(4.197, 0.0, 0.0),
];
/// Vertices of the top of the diagonal cap (11 entries).
pub const DIAGONAL_CAP_TOP_VERTS: [VfV3fC4ubT2f; 11] = [
    vert(-8.0, 0.0, 8.0),
    vert(-6.967, 0.0, 6.967),
    vert(-5.935, 0.0, 8.0),
    vert(-5.231, 2.971, 5.231),
    vert(-2.463, 2.971, 8.0),
    vert(-2.769, 2.971, 2.769),
    vert(2.463, 2.971, 8.0),
    vert(-1.033, 0.0, 1.033),
    vert(5.935, 0.0, 8.0),
    vert(0.0, 0.0, 0.0),
    vert(8.0, 0.0, 8.0),
];
/// Vertices of the end of the diagonal cap (6 entries).
pub const DIAGONAL_CAP_END_VERTS: [VfV3fC4ubT2f; 6] = [
    vert(-6.967, 0.0, 6.967),
    vert(-5.749, -3.449, 5.749),
    vert(-5.231, 2.971, 5.231),
    vert(-2.251, -3.449, 2.251),
    vert(-2.769, 2.971, 2.769),
    vert(-1.033, 0.0, 1.033),
];

/// Texture ids for the subway's custom geometry pieces (15 entries).
pub const SUBWAY_PIECE_TEXTURES: [u32; 15] = [
    0xe953_f219,
    0xe953_f219,
    0xe953_f219,
    0x8a11_ce6f,
    0x8a11_ce6f,
    0x8a11_ce6f,
    0xaa1b_0446,
    0xaa1b_0446,
    0xaa1b_0446,
    0x6a1b_0358,
    0x6a1b_0358,
    0x6a1b_0358,
    0xa961_018a,
    0xa961_018a,
    0xa961_018a,
];

thread_local! {
    /// Custom geometry shared by all subways, built from the fraction and index tables.
    pub static CUSTOM_GEOMETRY_INFO: CustomGeometryRef =
        Rc::new(RefCell::new(geometry_info(&DIAGONAL_PIECE_VERTS, SUBWAY_WALL_TEXTURE, SUBWAY_TRENCH_TEXTURE, &PieceTables {
            straight: &STRAIGHT_PIECE_VERTS,
            zipper_top: &STRAIGHT_ZIPPER_PIECE_TOP_VERTS,
            zipper_bottom: &STRAIGHT_ZIPPER_PIECE_BOTTOM_VERTS,
            straight_cap_top: &STRAIGHT_CAP_TOP_VERTS,
            straight_cap_end: &STRAIGHT_CAP_END_VERTS,
            diagonal_cap_top: &DIAGONAL_CAP_TOP_VERTS,
            diagonal_cap_end: &DIAGONAL_CAP_END_VERTS,
            tex: SUBWAY_PIECE_TEXTURES,
        })));
}

/// Static initialisation, the same as the pipe's, but with the subway's tables (`diagonal_edge_percentages`).
pub fn static_init() -> bool {
    if THREAD_STATE.with(|tls| Cell::get(&tls.sb_subways_inited)) {
        return false;
    }
    let (edge, cap) = diagonal_edge_percentages(
        &DIAGONAL_PIECE_VERTS,
        &DIAGONAL_PIECE_EDGE0_VERT_INDICES,
        &DIAGONAL_PIECE_HINGE_VERT_INDICES,
    );
    CUSTOM_GEOMETRY_INFO.with(|g| {
        let mut g = g.borrow_mut();
        g.start_fractions[..5].copy_from_slice(&edge);
        g.end_fractions[..5].copy_from_slice(&cap);
    });
    THREAD_STATE.with(|tls| tls.sb_subways_inited.set(true));
    if !no::INITED.with(Cell::get) {
        return uo::static_init();
    }
    true
}

/// What the subway's bodies call on `this` besides [`UndergroundOccupantHost`].
pub trait SubwayOccupantHost: UndergroundOccupantHost {
    /// Creates the geometry of the underground occupant, given the boolean flag.
    fn create_geometry(&self, b: bool);
    /// `this` as the network occupant: the argument of the calls to the path info.
    fn as_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>>;
}

/// The subway-specific fields, which follow the base's fields.
/// Dropping it drops the base; there is no other teardown.
pub struct SubwayOccupant {
    pub base: UndergroundOccupant,
    /// The bottom of the path, read by `GetAltitude`. The constructor does not initialize it
    /// (zero here).
    pub path_bottom_quad: Cell<[VfV3fC4ubT2f; 4]>,
}

impl Default for SubwayOccupant {
    fn default() -> Self {
        Self::new()
    }
}

impl SubwayOccupant {
    /// There is no fixed-size allocator here: the owner's `Rc` manages the memory.
    pub fn new() -> Self {
        Self { base: UndergroundOccupant::new(), path_bottom_quad: Cell::new([VfV3fC4ubT2f::default(); 4]) }
    }

    /// Constructs the base part; there is no other state to set up.
    pub fn construct(&self, this: &dyn UndergroundOccupantHost) {
        self.base.construct(this);
    }

    /// Runs static initialisation if needed. If already started, returns true; otherwise initialises the base and sets up the packed render state.
    pub fn init(&self, this: &dyn UndergroundOccupantHost) -> bool {
        if !THREAD_STATE.with(|tls| Cell::get(&tls.sb_subways_inited)) {
            static_init();
        }
        if this.is_initialized() {
            return true;
        }
        self.base.init(this);
        uo::setup_packed_render_state();
        true
    }

    /// Runs static initialisation if needed. If already started, returns true; otherwise initialises the base with the subway's class identifier and the custom geometry info. Always returns true.
    pub fn init_with_verts(&self, this: &dyn UndergroundOccupantHost, verts: &[[f32; 3]; 4]) -> bool {
        if !THREAD_STATE.with(|tls| Cell::get(&tls.sb_subways_inited)) {
            static_init();
        }
        if this.is_initialized() {
            return true;
        }
        let info = CUSTOM_GEOMETRY_INFO.with(Rc::clone);
        self.base.init_with_geometry(this, verts, CLSID_SUBWAY_OCCUPANT, Some(info));
        true
    }

    /// Shuts down the base.
    pub fn shutdown(&self, this: &dyn UndergroundOccupantHost) -> bool {
        self.base.shutdown(this)
    }

    /// Writes the version (2), then the base's data; the base's result is ignored. Returns whether the stream has no error.
    pub fn write(&self, this: &dyn UndergroundOccupantHost, s: &dyn OStream) -> bool {
        s.set_uint16(SUBWAY_VERSION);
        self.base.write(this, s);
        !s.get_error()
    }

    /// Returns false if the version is not 2. After reading the base's data, sets a flag to 1. Returns whether the stream has no error.
    pub fn read(&self, this: &dyn UndergroundOccupantHost, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != SUBWAY_VERSION {
            return false;
        }
        if self.base.read(this, s) {
            self.base.dirty_340_set(true);
        }
        !s.get_error()
    }

    /// If the 0x6000000 network flag is set, the sort value is the piece; otherwise it is the class identifier. Returns the value of the flag check.
    pub fn get_sort_value(&self, this: &dyn UndergroundOccupantHost, out: &mut u32) -> bool {
        let r = this.has_network_flag(SORT_PIECE_NETWORK_FLAG);
        *out = if r { this.network().piece_id.get().cast_unsigned() } else { CLSID_SUBWAY_OCCUPANT };
        r
    }

    /// Returns the cached path info if present.
    /// Otherwise, if the path is not yet marked as built, creates the geometry without the flag and initialises the path bottom quad.
    /// The path resource is looked up by two fixed ids and an instance: the stored instance value or the piece id, with the 0x6000000 flag. Its elevation flag is turned off and a transformed copy is made.
    /// On the copy, each path in the path map has its length reset to zero. For each point, the height comes from `get_altitude` and the length grows by the 3D distance from the previous point. The copy is cached.
    /// With the cache in place, the path edges are verified, the 32 connection bytes are zeroed, and the network connection bitmap is initialised.
    /// Structure divergence: the trait returns the path map by copy, so the altered map is applied to the concrete path info (found via the interface lookup, through `paths_mut`).
    pub fn get_path_info(&self, this: &dyn SubwayOccupantHost) -> Option<Rc<dyn PathInfoInterface>> {
        let net = this.network();
        if let Some(p) = net.path_info.borrow().clone() {
            return Some(p);
        }
        if !self.base.model_built_342_get() {
            this.create_geometry(false);
        }
        self.init_path_bottom_quad(this);
        let piece = net.piece_id.get().cast_unsigned() | SUBWAY_PATH_PIECE_FLAG;
        let ov = net.path_id_override.get();
        let key = PersistResourceKey {
            type_id: PRE_BUILT_PATH_INFO_TYPE,
            group_id: PRE_BUILT_PATH_INFO_GROUP,
            instance_id: if ov != 0 { ov } else { piece },
        };
        let res = ::av_res::exemplar_cache::sp_rm_slots()
            .expect("cSC4NetworkOccupant::spResMan")
            .get_resource(&key, IID_PATH_INFO)
            .and_then(|b| b.role::<dyn PathInfoInterface>());
        let me = this.as_network_occupant();
        if let Some(found) = res {
            found.set_use_elevation_flag(false);
            let copy = found.create_transformed_copy(me.as_ref());
            drop(found);
            if let Some(copy) = copy {
                {
                    let mut map = copy.path_map_mut();
                    for (_, path) in map.iter_mut() {
                        self.elevate_path(path);
                    }
                }
                *net.path_info.borrow_mut() = Some(copy);
            }
        }
        let p = net.path_info.borrow().clone()?;
        p.verify_path_edges(me.as_ref());
        net.path_connections.set([0; 32]);
        p.initialize_network_connection_bitmap(me.as_ref());
        Some(p)
    }

    /// Sets each path point's height with `get_altitude` and accumulates the 3D distance from the previous point. The first point is measured from the origin but not added to the length, which starts at zero.
    pub fn elevate_path(&self, path: &mut PathInfoPath) {
        path.length = 0.0;
        let (mut px, mut py, mut pz) = (0f32, 0f32, 0f32);
        for i in 0..path.points.len() {
            let p = path.points[i];
            let y = self.get_altitude(p.x, p.z);
            path.points[i].y = y;
            if i != 0 {
                let dx = p.x - px;
                let dz = p.z - pz;
                let dy = y - py;
                path.length += ((dx * dx + dy * dy) + dz * dz).sqrt();
            }
            px = p.x;
            py = y;
            pz = p.z;
        }
    }

    /// Interpolates the height inside the bottom quad at (x, z). With dx = x - q0.x and dz = z - q0.z: if dz >= dx (false for NaN) it uses triangle 0-1-2, otherwise triangle 0-3-2.
    /// The height is `((q0.y + (d1 * (qa.y - q0.y)) * 0.0625) + (d2 * (q2.y - qa.y)) * 0.0625) + -0.5`.
    pub fn get_altitude(&self, x: f32, z: f32) -> f32 {
        let q = self.path_bottom_quad.get();
        let y0 = q[0].y;
        let dz = z - q[0].z;
        let dx = x - q[0].x;
        let (lane0, lane1) = if dz >= dx {
            (dx * (q[2].y - q[1].y), dz * (q[1].y - y0))
        } else {
            (dz * (q[2].y - q[3].y), dx * (q[3].y - y0))
        };
        let lane0 = lane0 * ALTITUDE_SCALE;
        let lane1 = lane1 * ALTITUDE_SCALE;
        ((y0 + lane1) + lane0) + ALTITUDE_OFFSET
    }

    /// Fills the path bottom quad, taking the zipper piece type and rotation from this host through `init_path_bottom_quad_with`.
    pub fn init_path_bottom_quad(&self, this: &dyn UndergroundOccupantHost) {
        let piece = this.network().piece_id.get();
        self.init_path_bottom_quad_with(
            piece,
            || {
                let mut b = false;
                self.base.get_zipper_piece_type(this, &mut b)
            },
            || this.get_rotation(),
        );
    }

    /// For a piece that is neither 0x300 nor 0x4b00, the first four trench vertices are used.
    /// Otherwise the zipper piece type is read. With 8 or more vertices in the piece and rotation r, vertices 4, 5, 7 and 6 go to q[(4-r)&3], q[(5-r)&3], q[(6-r)&3] and q[(7-r)&3].
    /// Without a zipper, the y of each of the bottom vertices 0, 1, 11 and 10 is lowered by 2*(y - `y_bottom`). With fewer than 8 vertices, the trench is used.
    /// Out-of-range vertex reads (a trench with fewer than 4 vertices, or a piece with 8 to 11) yield zero instead of reading past the end.
    pub fn init_path_bottom_quad_with(&self, piece: i32, zipper: impl FnOnce() -> i32, rotation: impl FnOnce() -> i32) {
        let mut q = self.path_bottom_quad.get();
        if piece == PIECE_4B00 || piece == PIECE_300 {
            let z = zipper();
            let p = self.base.piece.borrow();
            if p.len() >= 8 {
                let r = rotation();
                let slot = |k: i32| ((k - r) & 3).wrap::<usize>();
                let src = [4usize, 5, 7, 6];
                let low = [0usize, 1, 11, 10];
                for (k, &s) in src.iter().enumerate() {
                    q[slot(4 + k.trunc::<i32>())] = p[s];
                }
                if z == 0 {
                    for (k, &s) in src.iter().enumerate() {
                        let lo = p.get(low[k]).map_or(0.0, |v| v.y);
                        let d = p[s].y - lo;
                        let d = d + d;
                        let i = slot(4 + k.trunc::<i32>());
                        q[i].y -= d;
                    }
                }
                self.path_bottom_quad.set(q);
                return;
            }
        }
        let t = self.base.trench.borrow();
        for (i, qi) in q.iter_mut().enumerate() {
            *qi = t.get(i).copied().unwrap_or_default();
        }
        self.path_bottom_quad.set(q);
    }

    /// Returns the class identifier (`CLSID_SC4_SUBWAY_OCCUPANT`).
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_SUBWAY_OCCUPANT
    }

    /// Returns the network type (`SUBWAY_NETWORK_TYPE`).
    pub fn get_network_type(&self) -> u32 {
        SUBWAY_NETWORK_TYPE
    }

    /// Returns the model instance offset.
    pub fn get_model_instance_offset(&self) -> u32 {
        SUBWAY_MODEL_INSTANCE_OFFSET
    }

    /// Returns the custom geometry info for subways, ensuring its static tables are initialized.
    pub fn get_custom_geometry_info(&self) -> Option<CustomGeometryRef> {
        if !THREAD_STATE.with(|tls| Cell::get(&tls.sb_subways_inited)) {
            static_init();
        }
        Some(CUSTOM_GEOMETRY_INFO.with(Rc::clone))
    }
}

/// Moves the underground base and the bottom quad of the subway path by `(dx_cells, dz_cells)` cells.
impl av_iface::world_translate::WorldTranslate for SubwayOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (dx, dz) = av_iface::world_translate::cells_to_meters(dx_cells, dz_cells);
        self.base.translate_world(dx_cells, dz_cells);
        let mut q = self.path_bottom_quad.get();
        crate::network_occupant::shift_vertices_xz(&mut q, dx, dz);
        self.path_bottom_quad.set(q);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn subway_shifts_base_and_bottom_quad() {
        let s = SubwayOccupant::new();
        s.base.cell_x_set(1);
        s.base.cell_z_set(2);
        let mut q = [VfV3fC4ubT2f::default(); 4];
        q[3].x = 8.0;
        q[3].y = 1.5;
        q[3].z = 24.0;
        s.path_bottom_quad.set(q);
        s.translate_world(256, 256);
        assert_eq!((s.base.cell_x_get(), s.base.cell_z_get()), (257, 258));
        let q = s.path_bottom_quad.get();
        assert_eq!((q[3].x, q[3].y, q[3].z), (4104.0, 1.5, 4120.0));
        assert_eq!((q[0].x, q[0].z), (4096.0, 4096.0));
    }
}
