//! Pipe occupant: an underground occupant that stores its irrigation (watered) state in a field of its own.
//! The network-occupant part and the virtual methods called on `this` go through [`UndergroundOccupantHost`], which the complete object implements, as in the base module (`underground_occupant.rs`).
//! Validated by the tests in `subway_occupant.rs`, which initialise both classes' static data.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::*;

use crate::network_model::VfV3fC4ubT2f;
use crate::network_occupant as no;
use crate::underground_occupant::{
    self as uo, CustomGeometryInfo, CustomGeometryRef, UndergroundOccupant, UndergroundOccupantHost,
};
use framework::cast::*;

/// Class ID returned by `get_gzclsid`, the interface ID used by the interface lookup, the IID passed to `init`, and the sort value returned by `get_sort_value` when there is no piece.
pub const CLSID_PIPE_OCCUPANT: u32 = 0x49c0_5b9f;
/// Network type reported by this occupant: 4, the pipe network.
pub const PIPE_NETWORK_TYPE: u32 = 4;
/// Model instance offset reported by this occupant.
pub const PIPE_MODEL_INSTANCE_OFFSET: u32 = 0x600_0000;
/// Version of the serialised record, written and read as a 16-bit value.
pub const PIPE_VERSION: u16 = 3;
/// Sort value: when the `0x600_0000` network flag is set, the piece is used; otherwise the sort value is the class ID.
pub const SORT_PIECE_NETWORK_FLAG: u32 = 0x600_0000;
/// Draw colours indexed by the watered state.
pub const WATERED_STATE_RGBS: [[f32; 3]; 2] = [[0.8, 0.23, 0.23], [1.0, 1.0, 1.0]];
/// Vertex indices for diagonal piece edge 0 and the hinge, taken from the original data. The subway occupant uses the same values.
pub const DIAGONAL_PIECE_EDGE0_VERT_INDICES: [i32; 5] = [1, 3, 5, 7, 9];
pub const DIAGONAL_PIECE_HINGE_VERT_INDICES: [i32; 5] = [0, 2, 4, 6, 8];
/// Wall and trench texture IDs of the custom geometry info.
pub const PIPE_WALL_TEXTURE: u32 = 0x095a_8d70;
pub const PIPE_TRENCH_TEXTURE: u32 = 0xe95a_8d8d;

/// A `sVF_V3F_C4UB_T2F` with only the position (color and uv zeroed, as in the binary's tables).
pub(crate) const fn vert(x: f32, y: f32, z: f32) -> VfV3fC4ubT2f {
    VfV3fC4ubT2f { x, y, z, color: [0; 4], u: 0.0, v: 0.0 }
}

/// The 21 vertices of the diagonal piece, stored in the custom geometry's vertex list, whose count is held in its count field.
pub const DIAGONAL_PIECE_VERTS: [VfV3fC4ubT2f; 21] = [
    vert(0.0, 0.0, 0.0),
    vert(-8.0, 0.0, 8.0),
    vert(2.813, 0.0, 2.813),
    vert(-2.374, 0.0, 8.0),
    vert(3.507, 1.133, 3.507),
    vert(-0.985, 1.133, 8.0),
    vert(4.493, 1.133, 4.493),
    vert(0.985, 1.133, 8.0),
    vert(5.187, 0.0, 5.187),
    vert(2.374, 0.0, 8.0),
    vert(8.0, 0.0, 8.0),
    vert(5.187, 0.0, 5.187),
    vert(8.0, 0.0, 2.374),
    vert(4.493, 1.133, 4.493),
    vert(8.0, 1.133, 0.985),
    vert(3.507, 1.133, 3.507),
    vert(8.0, 1.133, -0.985),
    vert(2.813, 0.0, 2.813),
    vert(8.0, 0.0, -2.374),
    vert(0.0, 0.0, 0.0),
    vert(8.0, 0.0, -8.0),
];

/// The static custom geometry info of a diagonal piece (the same shape for pipe and subway occupants): vertices, indices, edge fractions (`DiagonalPieceEdgeDistancePercentages` and `DiagonalCapEdgeDistancePercentages`, zeroed until `StaticInit`), 5 segments and textures.
pub(crate) fn diagonal_geometry_info(verts: &[VfV3fC4ubT2f], wall: u32, trench: u32) -> CustomGeometryInfo {
    CustomGeometryInfo {
        section_verts: verts.to_vec(),
        segment_start_indices: DIAGONAL_PIECE_EDGE0_VERT_INDICES.to_vec(),
        segment_end_indices: DIAGONAL_PIECE_HINGE_VERT_INDICES.to_vec(),
        start_fractions: vec![0.0; 5],
        end_fractions: vec![0.0; 5],
        segment_count: 5,
        wall_texture_id: wall,
        trench_texture_id: trench,
        ..Default::default()
    }
}

/// The tables of the straight pieces and the ends of the custom geometry info and the textures;
/// the rest is that of [`diagonal_geometry_info`].
pub(crate) struct PieceTables<'a> {
    pub straight: &'a [VfV3fC4ubT2f],
    pub zipper_top: &'a [VfV3fC4ubT2f],
    pub zipper_bottom: &'a [VfV3fC4ubT2f],
    pub straight_cap_top: &'a [VfV3fC4ubT2f],
    pub straight_cap_end: &'a [VfV3fC4ubT2f],
    pub diagonal_cap_top: &'a [VfV3fC4ubT2f],
    pub diagonal_cap_end: &'a [VfV3fC4ubT2f],
    pub tex: [u32; 15],
}

/// The whole tCustomGeometryInfo: [`diagonal_geometry_info`] plus [`PieceTables`]; the index lists and the fractions of
/// the straight pieces are the same in pipe and subway (copies in the binary).
pub(crate) fn geometry_info(diagonal: &[VfV3fC4ubT2f], wall: u32, trench: u32, t: &PieceTables) -> CustomGeometryInfo {
    CustomGeometryInfo {
        straight_piece_verts: t.straight.to_vec(),
        zipper_piece_verts_b: t.zipper_top.to_vec(),
        zipper_piece_verts_a: t.zipper_bottom.to_vec(),
        straight_piece_edge0_vert_indices: STRAIGHT_PIECE_EDGE0_VERT_INDICES.to_vec(),
        straight_piece_edge1_vert_indices: STRAIGHT_PIECE_EDGE1_VERT_INDICES.to_vec(),
        straight_piece_edge_distance_percentages: STRAIGHT_PIECE_EDGE_DISTANCE_PERCENTAGES.to_vec(),
        straight_cap_top_verts: t.straight_cap_top.to_vec(),
        straight_cap_end_verts: t.straight_cap_end.to_vec(),
        diagonal_piece_edge1_vert_indices: DIAGONAL_PIECE_EDGE1_VERT_INDICES.to_vec(),
        diagonal_cap_top_verts: t.diagonal_cap_top.to_vec(),
        diagonal_cap_end_verts: t.diagonal_cap_end.to_vec(),
        diagonal_cap_edge0_vert_indices: DIAGONAL_CAP_EDGE0_VERT_INDICES.to_vec(),
        tex: t.tex,
        ..diagonal_geometry_info(diagonal, wall, trench)
    }
}

/// Texture IDs of the pipe pieces, part of the custom geometry info.
pub const PIPE_PIECE_TEXTURES: [u32; 15] =
    [0x8a1b_1d4a, 0xea38_125b, 0xea38_125b, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xea1b_27f1, 0x0a38_13e1, 0x0a38_13e1];

/// The 12 vertices of the straight piece.
pub const STRAIGHT_PIECE_VERTS: [VfV3fC4ubT2f; 12] = [
    vert(-8.0, 0.0, -8.0),
    vert(-8.0, 0.0, 8.0),
    vert(-1.679, 0.0, -8.0),
    vert(-1.679, 0.0, 8.0),
    vert(-0.697, 1.133, -8.0),
    vert(-0.697, 1.133, 8.0),
    vert(0.697, 1.133, -8.0),
    vert(0.697, 1.133, 8.0),
    vert(1.679, 0.0, -8.0),
    vert(1.679, 0.0, 8.0),
    vert(8.0, 0.0, -8.0),
    vert(8.0, 0.0, 8.0),
];
/// The 12 top-cap vertices of the straight piece.
pub const STRAIGHT_CAP_TOP_VERTS: [VfV3fC4ubT2f; 12] = [
    vert(-8.0, 0.0, 0.0),
    vert(-8.0, 0.0, 8.0),
    vert(-1.679, 0.0, 0.0),
    vert(-1.679, 0.0, 8.0),
    vert(-0.697, 1.133, 0.0),
    vert(-0.697, 1.133, 8.0),
    vert(0.697, 1.133, 0.0),
    vert(0.697, 1.133, 8.0),
    vert(1.679, 0.0, 0.0),
    vert(1.679, 0.0, 8.0),
    vert(8.0, 0.0, 0.0),
    vert(8.0, 0.0, 8.0),
];
/// The 6 end-cap vertices of the straight piece.
pub const STRAIGHT_CAP_END_VERTS: [VfV3fC4ubT2f; 6] = [
    vert(-1.679, 0.0, 0.0),
    vert(-0.697, -1.133, 0.0),
    vert(-0.697, 1.133, 0.0),
    vert(0.697, -1.133, 0.0),
    vert(0.697, 1.133, 0.0),
    vert(1.679, 0.0, 0.0),
];
/// The 11 top-cap vertices of the diagonal piece.
pub const DIAGONAL_CAP_TOP_VERTS: [VfV3fC4ubT2f; 11] = [
    vert(-8.0, 0.0, 8.0),
    vert(-5.187, 0.0, 5.187),
    vert(-2.374, 0.0, 8.0),
    vert(-4.493, 1.133, 4.493),
    vert(-0.985, 1.133, 8.0),
    vert(-3.507, 1.133, 3.507),
    vert(0.985, 1.133, 8.0),
    vert(-2.813, 0.0, 2.813),
    vert(2.374, 0.0, 8.0),
    vert(0.0, 0.0, 0.0),
    vert(8.0, 0.0, 8.0),
];
/// The 6 end-cap vertices of the diagonal piece.
pub const DIAGONAL_CAP_END_VERTS: [VfV3fC4ubT2f; 6] = [
    vert(-5.187, 0.0, 5.187),
    vert(-4.493, -1.133, 4.493),
    vert(-4.493, 1.133, 4.493),
    vert(-3.507, -1.133, 3.507),
    vert(-3.507, 1.133, 3.507),
    vert(-2.813, 0.0, 2.813),
];
/// Edge 0 vertex indices of the straight piece.
pub const STRAIGHT_PIECE_EDGE0_VERT_INDICES: [i32; 6] = [1, 3, 5, 7, 9, 11];
/// Edge 1 vertex indices of the straight piece.
pub const STRAIGHT_PIECE_EDGE1_VERT_INDICES: [i32; 6] = [0, 2, 4, 6, 8, 10];
/// Edge 1 vertex indices of the diagonal piece.
pub const DIAGONAL_PIECE_EDGE1_VERT_INDICES: [i32; 5] = [20, 18, 16, 14, 12];
/// Edge 0 vertex indices of the diagonal cap.
pub const DIAGONAL_CAP_EDGE0_VERT_INDICES: [i32; 5] = [2, 4, 6, 8, 10];
/// Edge distance fractions of the straight piece, all 0.5.
pub const STRAIGHT_PIECE_EDGE_DISTANCE_PERCENTAGES: [f32; 6] = [0.5, 0.5, 0.5, 0.5, 0.5, 0.5];

/// Shared by the pipe and subway `static_init`: for each of the 5 segments, computes the XZ distance between the Edge0 vertex and the hinge vertex. Edge[0] and Cap[4] are set to 1; for i = 1..4, `r = d[i] / (d[5-i] + d[i])` fills Edge[i] and Cap[4-i].
pub fn diagonal_edge_percentages(verts: &[VfV3fC4ubT2f], e0: &[i32; 5], hinge: &[i32; 5]) -> ([f32; 5], [f32; 5]) {
    let mut d = [0f32; 5];
    for i in 0..5 {
        let a = verts[e0[i].wrap::<usize>()];
        let b = verts[hinge[i].wrap::<usize>()];
        let dx = a.x - b.x;
        let dz = a.z - b.z;
        d[i] = (dx * dx + dz * dz).sqrt();
    }
    let mut edge = [0f32; 5];
    let mut cap = [0f32; 5];
    edge[0] = 1.0;
    cap[4] = 1.0;
    for i in 1..5 {
        let r = d[i] / (d[5 - i] + d[i]);
        edge[i] = r;
        cap[4 - i] = r;
    }
    (edge, cap)
}

thread_local! {
    /// Flag recording whether the pipe static data has been initialised.
    pub static PIPES_INITED: Cell<bool> = const { Cell::new(false) };
    /// Custom geometry info shared by all pipe occupants.
    pub static CUSTOM_GEOMETRY_INFO: CustomGeometryRef =
        Rc::new(RefCell::new(geometry_info(&DIAGONAL_PIECE_VERTS, PIPE_WALL_TEXTURE, PIPE_TRENCH_TEXTURE, &PieceTables {
            straight: &STRAIGHT_PIECE_VERTS,
            zipper_top: &[],
            zipper_bottom: &[],
            straight_cap_top: &STRAIGHT_CAP_TOP_VERTS,
            straight_cap_end: &STRAIGHT_CAP_END_VERTS,
            diagonal_cap_top: &DIAGONAL_CAP_TOP_VERTS,
            diagonal_cap_end: &DIAGONAL_CAP_END_VERTS,
            tex: PIPE_PIECE_TEXTURES,
        })));
}

/// Runs only once; later calls return false. Writes the diagonal piece fractions into the custom geometry info and sets the initialised flag. If the network occupant base is not yet initialised, returns the result of the underground occupant's static init; otherwise returns true.
pub fn static_init() -> bool {
    if PIPES_INITED.with(Cell::get) {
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
    PIPES_INITED.with(|c| c.set(true));
    if !no::INITED.with(Cell::get) {
        return uo::static_init();
    }
    true
}

/// The virtual slots that the own bodies of PipeOccupant call on `this` and that the
/// [`UndergroundOccupantHost`] does not have. The complete COM object (R-O1-03) implements them.
pub trait PipeOccupantVirtuals {
    /// `ModelStateChanged(bool)` (virtual slot 119): the complete object delegates to the underground occupant's [`UndergroundOccupant::model_state_changed`] with itself.
    fn model_state_changed(&self, b: bool);
}

/// The `static_cast<PipeOccupant*>` of a pipe seen as NetworkOccupantInterface (the water simulator keeps the pipes that
/// way, through QI 0x49c05b9f): gives the own fields and the slots of `this` of the complete object to the closure.
pub type PipeCast = fn(&Rc<dyn NetworkOccupantInterface>, &mut dyn FnMut(&PipeOccupant, &dyn PipeOccupantVirtuals));

#[cfg(test)]
thread_local! {
    static PIPE_CAST: Cell<Option<PipeCast>> = const { Cell::new(None) };
}

/// Test seam: replaces the [`PipeCast`] of the port's COM object
/// ([`crate::underground_occupant_com::pipe_cast`]).
#[cfg(test)]
pub fn set_pipe_cast(f: Option<PipeCast>) {
    PIPE_CAST.with(|c| c.set(f));
}

/// Sets the watered state of a pipe occupant directly, not through virtual dispatch, as the plumbing simulator does with the pipes in its list.
pub fn set_watered_state_of(occ: &Rc<dyn NetworkOccupantInterface>, watered: bool) {
    #[cfg(test)]
    let cast = PIPE_CAST.with(Cell::get).unwrap_or(crate::underground_occupant_com::pipe_cast);
    #[cfg(not(test))]
    let cast: PipeCast = crate::underground_occupant_com::pipe_cast;
    cast(occ, &mut |pipe, this| pipe.set_watered_state(this, watered));
}

/// Pipe occupant fields. Dropping it simply drops the base; no extra teardown is needed.
pub struct PipeOccupant {
    pub base: UndergroundOccupant,
    /// The irrigation state, as an index into [`WATERED_STATE_RGBS`].
    pub watered_state: Cell<u32>,
}

impl Default for PipeOccupant {
    fn default() -> Self {
        Self::new()
    }
}

impl PipeOccupant {
    /// No separate pool here: the object's memory belongs to the `Rc` of its owner. Fields are left as the constructor sets them.
    pub fn new() -> Self {
        Self { base: UndergroundOccupant::new(), watered_state: Cell::new(0) }
    }

    /// Builds the base object and sets the watered state to 0.
    pub fn construct(&self, this: &dyn UndergroundOccupantHost) {
        self.base.construct(this);
        self.watered_state.set(0);
    }

    /// Runs static init if needed. If already started (virtual slot 5), returns true. Otherwise runs the underground occupant's init and sets up the packed render state. Always returns true.
    pub fn init(&self, this: &dyn UndergroundOccupantHost) -> bool {
        if !PIPES_INITED.with(Cell::get) {
            static_init();
        }
        if this.is_initialized() {
            return true;
        }
        self.base.init(this);
        uo::setup_packed_render_state();
        true
    }

    /// Runs static init if needed. If already started, returns true. Otherwise initialises the base with the pipe IID and the custom geometry info, and sets the watered state to 0. Always returns true.
    pub fn init_with_verts(&self, this: &dyn UndergroundOccupantHost, verts: &[[f32; 3]; 4]) -> bool {
        if !PIPES_INITED.with(Cell::get) {
            static_init();
        }
        if this.is_initialized() {
            return true;
        }
        let info = CUSTOM_GEOMETRY_INFO.with(Rc::clone);
        self.base.init_with_geometry(this, verts, CLSID_PIPE_OCCUPANT, Some(info));
        self.watered_state.set(0);
        true
    }

    /// Shuts down by delegating to the underground occupant's shutdown.
    pub fn shutdown(&self, this: &dyn UndergroundOccupantHost) -> bool {
        self.base.shutdown(this)
    }

    /// Writes the version as a 16-bit value (3), then the base data. If that succeeded, writes the watered state as a 32-bit value. Returns true when the stream reports no error.
    pub fn write(&self, this: &dyn UndergroundOccupantHost, s: &dyn OStream) -> bool {
        s.set_uint16(PIPE_VERSION);
        if self.base.write(this, s) {
            s.set_uint32(self.watered_state.get());
        }
        !s.get_error()
    }

    /// A version other than 3 returns false. After the base's read, reads the watered state as a
    /// 32-bit value and sets another flag field to 1. Returns true when the stream reports no error.
    /// Unlike the original game, if the 32-bit read fails, the watered state is set to 0
    /// rather than left undefined.
    pub fn read(&self, this: &dyn UndergroundOccupantHost, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != PIPE_VERSION {
            return false;
        }
        if self.base.read(this, s) {
            let mut v = 0u32;
            s.get_uint32(&mut v);
            self.watered_state.set(v);
            self.base.dirty_340_set(true);
        }
        !s.get_error()
    }

    /// Sort value: if `has_network_flag(0x600_0000)` is set, the piece is used; otherwise the class ID. Returns the result of `has_network_flag`.
    pub fn get_sort_value(&self, this: &dyn UndergroundOccupantHost, out: &mut u32) -> bool {
        let r = this.has_network_flag(SORT_PIECE_NETWORK_FLAG);
        *out = if r { this.network().piece_id.get().cast_unsigned() } else { CLSID_PIPE_OCCUPANT };
        r
    }

    /// Returns the draw colour for the current watered state, by value.
    /// Unlike the original game, out-of-range states, from an edited or corrupt save, use the table's
    /// first colour instead of reading past the table.
    pub fn get_draw_color(&self) -> [f32; 3] {
        WATERED_STATE_RGBS.get(self.watered_state.get() as usize).copied().unwrap_or(WATERED_STATE_RGBS[0])
    }

    /// Sets the watered state. Only acts when the current state differs from the argument, treating the current state as watered only when it is exactly 1 and as dry otherwise. Then stores the new state as 0 or 1 and calls `model_state_changed(false)`, discarding its result.
    pub fn set_watered_state(&self, this: &dyn PipeOccupantVirtuals, watered: bool) {
        if (self.watered_state.get() == 1) == watered {
            return;
        }
        self.watered_state.set(u32::from(watered));
        this.model_state_changed(false);
    }

    /// Returns the class ID of this pipe occupant.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_PIPE_OCCUPANT
    }

    pub fn get_network_type(&self) -> u32 {
        PIPE_NETWORK_TYPE
    }

    pub fn get_model_instance_offset(&self) -> u32 {
        PIPE_MODEL_INSTANCE_OFFSET
    }

    /// Returns a reference to `sCustomGeometryInfo`, ensuring its static tables are initialized.
    pub fn get_custom_geometry_info(&self) -> Option<CustomGeometryRef> {
        if !PIPES_INITED.with(Cell::get) {
            static_init();
        }
        Some(CUSTOM_GEOMETRY_INFO.with(Rc::clone))
    }
}

#[cfg(test)]
mod tests_draw_color {
    use super::*;

    /// `GetDrawColor` indexes `sWateredStateRGBs` by the watered-state field: states 0 and 1 are the table's colors.
    /// A state outside the table (from an edited or corrupt save) draws with the first color rather than reading past the end of the table, so it does not panic.
    #[test]
    fn draw_color_in_and_out_of_table() {
        let p = PipeOccupant::new();
        p.watered_state.set(0);
        assert_eq!(p.get_draw_color(), WATERED_STATE_RGBS[0]);
        p.watered_state.set(1);
        assert_eq!(p.get_draw_color(), WATERED_STATE_RGBS[1]);
        p.watered_state.set(7);
        assert_eq!(p.get_draw_color(), WATERED_STATE_RGBS[0]);
        p.watered_state.set(u32::MAX);
        assert_eq!(p.get_draw_color(), WATERED_STATE_RGBS[0]);
    }
}

/// The pipe adds no world-space data of its own beyond the underground base.
impl av_iface::world_translate::WorldTranslate for PipeOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        self.base.translate_world(dx_cells, dz_cells);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn pipe_shifts_its_underground_base() {
        let p = PipeOccupant::new();
        p.base.cell_x_set(5);
        p.base.cell_z_set(6);
        p.watered_state.set(2);
        p.translate_world(256, 256);
        assert_eq!((p.base.cell_x_get(), p.base.cell_z_get()), (261, 262));
        assert_eq!(p.watered_state.get(), 2);
    }
}
