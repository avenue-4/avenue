//! The static initializer for this file's lot base texture state. The shared constants it fills (kPercentageZero/OneHundred, `k_zero/k_one`, kColorToLuminance, kColor*, kColorARGB8*) are defined once, where their header types live, not per file.

use av_iface::prelude::ctx;
use std::sync::{LazyLock, Mutex};

use framework::class_registry::GuidClock;
use framework::class_registry::LocalTime;
use framework::class_registry::SystemClock;
use framework::date::JulianDate;
use framework::libcxx::UnorderedMap;
use framework::random::Random;

/// Julian day of the reference date for game time, which the seed below subtracts (`REF_JDAY` in framework/src/com.rs).
const TIME_REF_JDAY: u32 = 2_415_386;

/// Seed for the lot occupant's random generator: the current local time as seconds since the reference date (the date is built as month + 1, mday, year + 1900; u32 arithmetic), xor `salt`. A date whose Julian day is 0 gives `salt` alone.
pub fn local_time_random_seed(now: LocalTime, salt: u32) -> u32 {
    seconds_since(now, TIME_REF_JDAY, salt)
}

/// Seed of a generator built while the program starts: the game builds these before the time module has set its
/// reference date, so nothing is subtracted from the Julian day (seconds since Julian day 0, u32 arithmetic, xor
/// `salt`). A date whose Julian day is 0 gives `salt` alone.
pub fn static_random_seed(now: LocalTime, salt: u32) -> u32 {
    seconds_since(now, 0, salt)
}

/// The local time as seconds since the Julian day `ref_jday` (u32 arithmetic), xor `salt`; `salt` alone for a date
/// whose Julian day is 0.
fn seconds_since(now: LocalTime, ref_jday: u32, salt: u32) -> u32 {
    let jday = JulianDate::new(now.mon + 1, now.mday, now.year + 1900).jday();
    if jday == 0 {
        return salt;
    }
    let days = jday.wrapping_sub(ref_jday).wrapping_mul(86_400);
    let secs = now.min.wrapping_mul(60).wrapping_add(now.sec).wrapping_add(now.hour.wrapping_mul(3600));
    secs.wrapping_add(days) ^ salt
}

/// The current local time, as the initializers read it (`time`, then `localtime`).
pub fn local_now() -> LocalTime {
    let clock = SystemClock;
    clock.local(clock.now())
}

/// Salt xored into the random seed of the lot base texture occupant's generator.
pub const LOT_BASE_TEXTURE_RANDOM_SALT: u32 = 0x8c09_c2d5;
/// Block size of the fixed-size allocator for lot base texture occupants.
pub const LOT_BASE_TEXTURE_OCCUPANT_ALLOCATOR_SIZE: u32 = 0xa0;
/// Block size of the cell texture model allocator.
pub const CELL_TEXTURE_MODEL_ALLOCATOR_SIZE: u32 = 0x100;
/// Lot texture combiner, 12 bytes: the 8-byte value 0x0103000101030001 followed by a zero dword.
pub const LOT_TEXTURE_COMBINER: [u8; 12] = [1, 0, 3, 1, 1, 0, 3, 1, 0, 0, 0, 0];
/// Packed render state values for the opaque, translucent and combine passes: 8 bytes each, zeroed.
pub const PACKED_RENDER_STATE_INIT: u64 = 0;

/// Random generator of the lot base texture occupant, seeded at first use or at [`global_init`], whichever comes first. The seed is the wall clock, counted as a program-start generator's ([`static_random_seed`]).
pub static RANDOM: LazyLock<Mutex<Random>> = LazyLock::new(|| {
    Mutex::new(Random::new(static_random_seed(local_now(), LOT_BASE_TEXTURE_RANDOM_SALT)).game_static())
});

/// Cache of texture frame counts keyed by u32, starting empty with a max load factor of 1.0.
pub static TEXTURE_FRAME_COUNT_CACHE: LazyLock<Mutex<UnorderedMap<u32, i32>>> =
    LazyLock::new(|| Mutex::new(UnorderedMap::new()));

/// Sets up the file's run-time statics. The constants above need no setup; the cache and the random generator are built here.
pub fn global_init() {
    LazyLock::force(&TEXTURE_FRAME_COUNT_CACHE);
    LazyLock::force(&RANDOM);
}

// ---------------------------------------------------------------- CellTextureModel (R1-O4-01)

/// One `V3F_C4UB_T2F` vertex (24 bytes: position, ARGB colour, u, v), the layout the draw call passes to the renderer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct CellTextureVertex {
    pub pos: [f32; 3],
    pub color: u32,
    pub uv: [f32; 2],
}

/// Texture coordinate table for the rotation update, indexed by rotation 0..3 (four values each).
const ROTATION_UV_A: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const ROTATION_UV_B: [f32; 4] = [0.0, 1.0, 1.0, 0.0];
const ROTATION_UV_C: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const ROTATION_UV_D: [f32; 4] = [1.0, 1.0, 0.0, 0.0];

/// The textured quad of one lot cell: the members only. The COM object wrapping it, with its base at offset 8, is [`CellTextureModelObject`].
pub struct CellTextureModel {
    /// Set by `init_members`.
    pub initialized: bool,
    /// The 14 bytes copied by `init_members` and `update_textures` from the spec.
    pub spec: av_iface::LotBaseTextureOccupant_LotBaseTextureSpecification,
    /// Set by `load_textures` from the binding info. The constructor leaves it as the allocator
    /// gave it; here 0.
    pub texture_flag: u8,
    /// The zoom the textures were loaded for (0xff: none yet).
    pub zoom: u8,
    /// The draw context's `view_params` value of the last `update_textures` call from `draw`.
    pub rotation: u8,
    /// The loaded texture binding, owned by av_scene3d (`av_iface::TextureBindingRef`).
    pub texture: Option<std::rc::Rc<av_iface::TextureBindingRef>>,
    pub bounds: av_iface::BoundingBox,
    /// The quad.
    pub vertices: [CellTextureVertex; 4],
    /// Set by `setup_vertices`. The constructor leaves it as the allocator gave it; here false.
    pub on_lot: bool,
    /// Copy of the four (u, v) pairs, passed to the lot texture draw call.
    pub uvs: [[f32; 2]; 4],
}

impl Default for CellTextureModel {
    fn default() -> Self {
        Self::new()
    }
}

impl CellTextureModel {
    /// Constructor: the spec is zero for 8 bytes, the next field is 0xffffffff, the one after is 0xffff,
    /// and `zoom` and `texture_flag` are 0xff; no binding. Bounds start with min (1,1,1) and max (0,0,0),
    /// and vertices and uvs are zeroed. The base constructor and the base's properties (`f24 = 2`) are handled by the base.
    pub fn new() -> Self {
        CellTextureModel {
            initialized: false,
            spec: av_iface::LotBaseTextureOccupant_LotBaseTextureSpecification {
                field_48: [0xff; 4],
                field_4c: [0xff; 2],
                ..Default::default()
            },
            texture_flag: 0,
            zoom: 0xff,
            rotation: 0xff,
            texture: None,
            bounds: av_iface::BoundingBox {
                min: av_iface::Vector3 { x: 1.0, y: 1.0, z: 1.0 },
                max: av_iface::Vector3 { x: 0.0, y: 0.0, z: 0.0 },
            },
            vertices: [CellTextureVertex::default(); 4],
            on_lot: false,
            uvs: [[0.0; 2]; 4],
        }
    }

    /// The full 16-bit cell (x, z) of the specification.
    pub fn cell(&self) -> (u16, u16) {
        self.spec.cell()
    }

    /// Returns a copy of the stored bounds.
    pub fn get_world_bounds(&self, out: &mut av_iface::BoundingBox) {
        out.max = self.bounds.max;
        out.min = self.bounds.min;
    }

    /// Never picked.
    pub fn pick(&self, _ctx: &av_iface::PickContext) -> i32 {
        0
    }

    /// Ignored: draw attributes have no effect.
    pub fn set_draw_attributes(&self, _attrs: &av_iface::DrawAttributeWords) {}

    /// Sort key: the first texture id of the binding, or the spec's id when there is no binding.
    pub fn get_sort_value(&self, out: &mut u32) {
        *out = match &self.texture {
            None => self.spec.texture_id.cast_unsigned(),
            // The first id of the binding's array (av_scene3d's TextureBindingRef).
            Some(b) => b.texture(0),
        };
    }

    /// For a rotation of 0..3 (negative rotations skip the update), the four (u, v) pairs come from the tables; with the flip flag set, u = 1 - u on each vertex. The (u, v) pairs are then stored in `uvs`.
    pub fn update_texture_rotation(&mut self) {
        let r = i64::from(self.spec.rotation);
        if (r.cast_unsigned()) <= 3 {
            let r = r.wrap::<usize>();
            let (a, b, c, d) = (ROTATION_UV_A[r], ROTATION_UV_B[r], ROTATION_UV_C[r], ROTATION_UV_D[r]);
            self.vertices[0].uv = [a, b];
            self.vertices[1].uv = [c, a];
            self.vertices[2].uv = [b, d];
            self.vertices[3].uv = [d, c];
        }
        if self.spec.flip != 0 {
            for v in &mut self.vertices {
                v.uv[0] = 1.0 - v.uv[0];
            }
        }
        for (uv, v) in self.uvs.iter_mut().zip(&self.vertices) {
            *uv = v.uv;
        }
    }
}

// ------------------------------------------------- CellTextureModel, the rest (R-O0-02)

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::{
    BoundingBox, CellTextureModelInterface, DrawAttributeWords, DrawContext, GridPoint, IStream,
    LightingManagerInterface, LotBaseTextureOccupantInterface, ModelInstanceInterface, OStream, Object,
    OccupantInterface, PersistResourceKey, PickContext, PlaceableObject3DInterface, Render3DInterface,
    ResModelInterface, Serializable, TerrainInterface, TextureBindingInfo, TextureBindingRef, Transform, Vector3,
    View3DWinInterface, ViewFilterInformation,
};
use av_scene3d::model::ModelInstanceBasic;
use av_scene3d::packed_render_state::PackedRenderStateBits;

use crate::load_save_help::{read_s3d_vector3, write_s3d_vector3};
use crate::occupant::Occupant;
use framework::cast::*;

type Spec = av_iface::LotBaseTextureOccupant_LotBaseTextureSpecification;

/// Interface ID of the cell texture model interface, used by interface queries and the existing-model update path.
pub const IID_CELL_TEXTURE_MODEL: u32 = 0xa9e2_831d;
/// Type of the lot base texture keys (group 0x0986135e, full key 0x0986135e7ab50e44), used when loading textures and setting the texture specification.
pub const LOT_TEXTURE_TYPE: u32 = 0x7ab5_0e44;
pub const LOT_TEXTURE_GROUP: u32 = 0x0986_135e;
/// Class ID of the lot base texture occupant.
pub const CLSID_LOT_BASE_TEXTURE_OCCUPANT: u32 = 0xc97f_987c;
/// Occupant type the constructor stores in `texture_flag` (1233087901).
pub const OCCUPANT_TYPE_LOT_BASE_TEXTURE: u32 = 0x497f_6d9d;

thread_local! {
    /// Set once the cell texture model's static setup has run.
    static STATIC_INITIALIZED: Cell<bool> = const { Cell::new(false) };
    /// Packed render states for the opaque, translucent and combine passes.
    static PACKED_RENDER_STATES: Cell<[PackedRenderStateBits; 3]> =
        const { Cell::new([PackedRenderStateBits { state: 0, mask: 0 }; 3]) };
    /// Lot texture combiner state for the cell texture model.
    static ACTIVE_LOT_TEXTURE_COMBINER: Cell<[u8; 12]> = const { Cell::new(LOT_TEXTURE_COMBINER) };
}

/// mPackedRenderStateOpaque, mPackedRenderStateTranslucent and mPackedRenderStateCombine.
pub fn packed_render_states() -> [PackedRenderStateBits; 3] {
    PACKED_RENDER_STATES.with(std::cell::Cell::get)
}

/// mLotTextureCombiner.
pub fn lot_texture_combiner() -> [u8; 12] {
    ACTIVE_LOT_TEXTURE_COMBINER.with(std::cell::Cell::get)
}

/// `SL::spLightingManager` (`av_iface::sl`; the original does not check it).
fn lighting_manager() -> Rc<dyn LightingManagerInterface> {
    ctx().lighting_manager()
}

/// The 3D view window from the service locator, `av_iface::sl`. Assumed present: not checked.
fn view3d() -> Rc<dyn View3DWinInterface> {
    ctx().view3d()
}

/// Slot 3 of the view filter information that `GetCurrentViewFilterInfo` hands out, called with the
/// occupant: `IsOccupantIncluded`. The class is `dyn Any` in the av_iface; as in av_automata
/// (`HandleViewFilterChanged`), the port holds it as the `Rc<dyn OccupantFilterInterface>` whose slot 3
/// the original calls.
fn view_filter_shows(info: &Rc<ViewFilterInformation>, occ: &LotBaseTextureOccupant) -> bool {
    let f = info;
    let me = occ.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>);
    f.is_occupant_included(me.as_ref())
}

/// `SL::spRenderer` as the Render3DInterface it is (stored as `Rc<dyn Render3DInterface>` in the `dyn Any`).
fn renderer() -> Rc<dyn Render3DInterface> {
    ctx().renderer()
}

/// The zoom, read through the lot models' draw context view.
fn draw_context_zoom(dc: Option<&Rc<DrawContext>>) -> i32 {
    dc.map(|d| d.view_params.get()[4].cast_signed()).expect("SC4DrawContext (+0x14): a null read in the original")
}

/// Two bindings are the same TextureBindingRef (the pointer compare of `LoadTextures`).
fn same_binding(a: &Rc<TextureBindingRef>, b: &Rc<TextureBindingRef>) -> bool {
    if std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)) {
        return true;
    }
    // Two handles on one TextureBindingRef object.
    **a == **b
}

fn lot_texture_key(instance_id: u32) -> PersistResourceKey {
    PersistResourceKey { type_id: LOT_TEXTURE_TYPE, group_id: LOT_TEXTURE_GROUP, instance_id }
}

impl CellTextureModel {
    /// Sets up the packed render states. Does nothing without a renderer from `av_iface::sl`; otherwise it calls the renderer's `GetDrawContext` (result unused), then writes the three packed states and the combiner: the value 0x21020000 at +0, u16 1 at +4, u8 3 at +6.
    pub fn setup_packed_render_state() {
        let Some(r) = ctx().try_renderer() else { return };
        crate::lot_retaining_wall_model::renderer_get_draw_context(&*r);
        PACKED_RENDER_STATES.with(|c| {
            let mut s = c.get();
            s[0].pack_render_state(true, true, true, false, false, 1, false, 3, -1, -1, -1, -1.0, 1, -1);
            s[1].pack_render_state(true, true, true, true, true, 1, false, 3, 4, 5, 4, 0.0, 1, -1);
            s[2].pack_render_state(true, false, true, false, true, 1, false, 1, 4, 5, -1, -1.0, -1, -1);
            c.set(s);
        });
        ACTIVE_LOT_TEXTURE_COMBINER.with(|c| {
            let mut b = c.get();
            b[0..4].copy_from_slice(&0x2102_0000u32.to_le_bytes());
            b[4..6].copy_from_slice(&1u16.to_le_bytes());
            b[6] = 3;
            c.set(b);
        });
    }

    /// Sets the member state of `init`: `initialized` is set and the 14 spec bytes are copied. The first init anywhere also marks static setup done and runs the packed
    /// render state setup.
    fn init_members(&mut self, spec: &Spec) {
        self.initialized = true;
        self.spec = *spec;
        if !STATIC_INITIALIZED.with(std::cell::Cell::get) {
            STATIC_INITIALIZED.with(|c| c.set(true));
            Self::setup_packed_render_state();
        }
    }

    /// Loads the textures for a zoom level. Spec id 0 has no binding and returns true. Otherwise it looks up the binding for `id + zoom`, falling back to `id` via the texture binding factory, and returns true when one is found. A different binding replaces the stored one, releasing the old; the same binding drops the extra reference. `texture_flag` takes byte 0x17 of the stored binding's info, or 0
    /// without one.
    pub fn load_textures(&mut self, zoom: i32) -> bool {
        let factory = ctx().try_texture_binding_factory();
        let mut found: Option<Rc<TextureBindingRef>> = None;
        let ok = if self.spec.texture_id == 0 {
            true
        } else {
            let f = factory.as_ref().expect("SL::spTextureBindingFactory (a null call in the original)");
            found = f.get_binding_by_key(&lot_texture_key(self.spec.texture_id.wrapping_add(zoom).cast_unsigned()));
            if found.is_none() {
                found = f.get_binding_by_key(&lot_texture_key(self.spec.texture_id.cast_unsigned()));
            }
            found.is_some()
        };
        let same = match (&self.texture, &found) {
            (Some(a), Some(b)) => same_binding(a, b),
            (None, None) => true,
            _ => false,
        };
        if same && found.is_none() {
            self.texture_flag = 0;
            return ok;
        }
        if same {
            drop(found);
        } else {
            self.texture = found;
        }
        self.texture_flag = match &self.texture {
            None => 0,
            Some(b) => {
                let mut info = TextureBindingInfo {
                    group: 0,
                    instance: 0,
                    levels: 0,
                    width: 0,
                    height: 0,
                    bits: [0; 4],
                    texel_bits: 0,
                };
                factory.as_ref().expect("SL::spTextureBindingFactory").get_binding_info(b, &mut info);
                u8::from(info.bits[3] != 0)
            }
        };
        ok
    }

    /// Applies a zoom change: calls `setup_vertices` (positions only the first time, while `zoom` is 0xff, plus lighting), stores the zoom in `zoom`, then loads the textures for
    /// it.
    pub fn do_zoom_change(&mut self, zoom: i32) -> bool {
        let first = self.zoom == 0xff;
        self.setup_vertices(first, true, None, None);
        self.zoom = zoom.trunc::<u8>();
        self.load_textures(zoom)
    }

    /// Copies the 14 spec bytes, then loads the textures and updates the texture rotation.
    pub fn update_textures(&mut self, zoom: i32, spec: &Spec) {
        self.spec = *spec;
        self.load_textures(zoom);
        self.update_texture_rotation();
    }

    /// Position half of `setup_vertices`: stores whether the cell is on a lot and the four corner heights in `on_lot`, sets the cell corners' x/z from the cell (`cell << 4`, plus 16), updates the texture rotation, and sets the bounds: x/z inset by 0.1, y from the corner heights (min/max) or the lot height, widened by 2. An empty range gets max = min +
    /// 0.1.
    pub fn place_vertices(&mut self, on_lot: bool, ys: [f32; 4]) {
        self.on_lot = on_lot;
        for (v, y) in self.vertices.iter_mut().zip(ys) {
            v.pos[1] = y;
        }
        let (cx, cz) = self.cell();
        let x16 = i32::from(cx) << 4;
        let z16 = i32::from(cz) << 4;
        let (fx, fz) = (x16.to_f32_lossy(), z16.to_f32_lossy());
        let (fx1, fz1) = ((x16 + 16).to_f32_lossy(), (z16 + 16).to_f32_lossy());
        self.vertices[0].pos[0] = fx;
        self.vertices[0].pos[2] = fz;
        self.vertices[1].pos[0] = fx1;
        self.vertices[1].pos[2] = fz;
        self.vertices[2].pos[0] = fx;
        self.vertices[2].pos[2] = fz1;
        self.vertices[3].pos[0] = fx1;
        self.vertices[3].pos[2] = fz1;
        self.update_texture_rotation();
        self.bounds.min.x = self.vertices[0].pos[0] + 0.1f32;
        self.bounds.min.z = 0.1f32 + self.vertices[0].pos[2];
        self.bounds.max.x = self.vertices[3].pos[0] + -0.1f32;
        self.bounds.max.z = -0.1f32 + self.vertices[3].pos[2];
        let (mut lo, mut hi);
        if on_lot {
            lo = self.vertices[0].pos[1];
            hi = lo;
        } else {
            lo = f32::MAX;
            hi = -f32::MAX;
            for v in &self.vertices {
                let y = v.pos[1];
                if lo > y {
                    lo = y;
                }
                if y > hi {
                    hi = y;
                }
            }
        }
        self.bounds.min.y = lo + -2.0f32;
        self.bounds.max.y = hi + 2.0f32;
        if self.bounds.min.y >= self.bounds.max.y {
            self.bounds.max.y = self.bounds.min.y + 0.1f32;
        }
    }

    /// Sets up the vertices. Positions: if the cell has a lot (from the lot manager, unless the lot developer forces empty lot base textures), a lot with flag 1 gives its altitude to all four corners; otherwise the terrain's corner altitudes are used, from the argument or the global terrain service. Lighting, only on a lot: each vertex's colour comes from the lighting manager (argument or global service) with normal (0, 1, 0) and alpha from spec byte 0xb. Returns true.
    pub fn setup_vertices(
        &mut self,
        positions: bool,
        lighting: bool,
        terrain: Option<&Rc<dyn TerrainInterface>>,
        lm: Option<&Rc<dyn LightingManagerInterface>>,
    ) -> bool {
        if positions {
            let terrain = terrain.cloned().or_else(crate::placement_scene::terrain);
            let (x, z) = self.cell();
            // A neighbouring tile has no lot manager: its cells read as off-lot ground on the tile's terrain.
            let lots_known = crate::placement_scene::lots_known();
            let lot_manager = if lots_known { ctx().try_lot_manager() } else { None };
            let force_empty = !lots_known || ctx().lot_developer().get_force_empty_lot_base_textures();
            let lot = if force_empty {
                None
            } else {
                lot_manager.expect("SL::spLotManager (a null call in the original)").get_lot(
                    i32::from(x),
                    i32::from(z),
                    false,
                )
            };
            let lot_altitude = match lot {
                Some(l) if l.get_flags() & 1 != 0 => Some(l.get_altitude()),
                _ => None,
            };
            let ys = if let Some(a) = lot_altitude {
                [a; 4]
            } else {
                let mut c = [0.0f32; 4];
                terrain.expect("SL::spTerrain (a null call in the original)").get_cell_corner_altitudes(
                    u32::from(x),
                    u32::from(z),
                    &mut c,
                );
                c
            };
            self.place_vertices(lot_altitude.is_some(), ys);
        }
        if !lighting || !self.on_lot {
            return true;
        }
        let lm = match lm {
            Some(l) => l.clone(),
            None => lighting_manager(),
        };
        let normal = Vector3 { x: 0.0, y: 1.0, z: 0.0 };
        let alpha = self.spec.field_48[3];
        for v in &mut self.vertices {
            let pos = Vector3 { x: v.pos[0], y: v.pos[1], z: v.pos[2] };
            let (mut c0, mut c1, mut c2) = (0u8, 0u8, 0u8);
            lm.get_color_vector_normal_rgb(&pos, &normal, &mut c0, &mut c1, &mut c2);
            v.color = u32::from_le_bytes([c0, c1, c2, alpha]);
        }
        true
    }
}

/// The COM object the placeable object holds: the `ModelInstanceBasic` base and the members
/// ([`CellTextureModel`]) behind a `RefCell`.
pub struct CellTextureModelObject {
    pub basic: ModelInstanceBasic,
    pub model: RefCell<CellTextureModel>,
}

impl Drop for CellTextureModelObject {
    /// Releases the binding stored in `texture` and clears it; the base's fields are then dropped.
    fn drop(&mut self) {
        drop(self.model.get_mut().texture.take());
    }
}

framework::concrete_slot!(CellTextureModelObject);

impl CellTextureModelObject {
    /// Allocates a new cell texture model from the fixed-size allocator and constructs it.
    pub fn new() -> Rc<Self> {
        let obj = Rc::new(CellTextureModelObject {
            basic: ModelInstanceBasic::new(),
            model: RefCell::new(CellTextureModel::new()),
        });
        Self::publish_concrete(&obj);
        framework::concrete_slot::publish_role(&(obj.clone() as Rc<dyn CellTextureModelInterface>));
        obj
    }

    /// Initialises the members (see `init_members`), sets the base's properties to 10, then calls `setup_vertices(true, false, ...)` with no terrain or lighting manager and returns its result.
    pub fn init(&self, spec: &Spec) -> bool {
        self.model.borrow_mut().init_members(spec);
        self.basic.set_properties(10);
        CellTextureModelInterface::setup_vertices(self, true, false, None, None)
    }
}

/// What the cell texture model's draw reads and calls on the draw context, mirroring [`crate::lot_retaining_wall_model::WallDrawContext`]. Each method is a direct draw context call or member read, identified by offset.
pub trait CellTextureDrawContext {
    /// Zero: the translucent/combine textures are skipped, and Draw returns 2.
    fn f4(&self) -> i32;
    /// The zoom.
    fn zoom(&self) -> i32;
    /// The rotation.
    fn rotation(&self) -> i32;
    /// Compared with 8 for `DrawTexturedTerrainQuad`'s bool.
    fn f20(&self) -> i32;
    /// Reads the render property's boolean at `index`: follows the render state pointer, then the property table, to the record at `base +
    /// 0x40 * index`, reading it inline.
    fn render_property_bool(&self, index: u32) -> bool;
    /// The lighting manager (called unchecked).
    fn lighting_manager(&self) -> Rc<dyn LightingManagerInterface>;
    /// The terrain's view, fetched from the terrain and called without a null check.
    fn terrain_view(&self) -> Rc<dyn av_iface::TerrainViewInterface>;
    /// Resets the draw context's model-view transform.
    fn reset_model_view_transform(&self);
    /// Resets the draw context's shading state.
    fn reset_shade(&self);
    /// Binds texture `id` to the given stage of the draw context.
    fn set_texture(&self, id: u32, stage: i32);
    /// Applies the given packed render state to the draw context.
    fn set_render_state(&self, s: &PackedRenderStateBits);
    /// Sets the texture wrap modes for the given stage.
    fn set_tex_wrap_modes(&self, s: i32, t: i32, stage: i32);
    /// Sets the texture filtering for the given stage.
    fn set_tex_filtering(&self, a: i32, b: i32, stage: i32);
    /// Sets the texture colour from four floats.
    fn set_tex_color(&self, c: &[f32; 4]);
    /// Sets the texture combiner from its 12 bytes for the given stage.
    fn set_tex_combiner(&self, c: &[u8; 12], stage: i32);
    /// Draws primitives from the given vertices.
    fn draw_prims(&self, prim: u32, format: u32, count: u32, vertices: &[CellTextureVertex; 4]);
}

/// The av_scene3d `DrawContext` (what Render3D hands out) as [`CellTextureDrawContext`]: each
/// method is the `DrawContext` call or member read the trait names.
pub struct S3dCellDraw<'a>(pub &'a av_scene3d::draw_context::DrawContext);

impl CellTextureDrawContext for S3dCellDraw<'_> {
    fn f4(&self) -> i32 {
        self.0.view_params.get()[0].cast_signed()
    }
    fn zoom(&self) -> i32 {
        self.0.view_params.get()[4].cast_signed()
    }
    fn rotation(&self) -> i32 {
        self.0.view_params.get()[5].cast_signed()
    }
    fn f20(&self) -> i32 {
        self.0.view_params.get()[7].cast_signed()
    }
    fn render_property_bool(&self, index: u32) -> bool {
        let rp = self.0.render_properties.borrow().clone().expect("SC4DrawContext +0x50 (null read in the original)");
        rp.bool_value(index)
    }
    fn lighting_manager(&self) -> Rc<dyn LightingManagerInterface> {
        self.0.lighting_manager.borrow().clone().expect("SC4DrawContext +0x68 (null read in the original)")
    }
    fn terrain_view(&self) -> Rc<dyn av_iface::TerrainViewInterface> {
        self.0.terrain_view.borrow().clone().expect("SC4DrawContext +0x78 (null read in the original)")
    }
    framework::delegate! { to self.0;
        fn reset_model_view_transform(&self);
        fn reset_shade(&self);
    }
    fn set_texture(&self, id: u32, stage: i32) {
        self.0.set_texture(id.cast_signed(), stage);
    }
    framework::delegate! { to self.0;
        fn set_render_state(&self, st: &PackedRenderStateBits);
        fn set_tex_wrap_modes(&self, a: i32, b: i32, stage: i32);
        fn set_tex_filtering(&self, a: i32, b: i32, stage: i32);
        fn set_tex_color(&self, c: &[f32; 4]);
    }
    fn set_tex_combiner(&self, c: &[u8; 12], stage: i32) {
        self.0.set_tex_combiner(&graphic::simgl::driver::GDCombiner { bytes: *c }, stage);
    }
    fn draw_prims(&self, prim: u32, format: u32, count: u32, vertices: &[CellTextureVertex; 4]) {
        assert!(count as usize <= vertices.len());
        // SAFETY: `count` repr(C) vertices of 0x18 B (V3F_C4UB_T2F).
        unsafe { self.0.draw_prims_buffer(prim, format, count, vertices.as_ptr().cast::<u8>()) }
    }
}

/// Colour byte scale: 1/255.
const BYTE_SCALE: f32 = 0.003921569;
/// The render property Draw reads from the bool records: index 29 ((0x778 - 0x38) / 0x40).
const RP_BOOL_LOT_TEXTURE_HALF_ALPHA: u32 = 29;

impl CellTextureModelObject {
    /// Draws the cell texture; the second pass draws nothing. A zoom level other than the stored one runs the zoom change. A rotation other than the stored one re-runs `setup_vertices(false, true, 0, 0)` through `update_textures` and keeps the stored rotation. Returns 1, including when there is no binding.
    /// Blend mode: combine when the spec's combine byte is not 0xff; translucent when the translucent flag or alpha is not 0xff; otherwise opaque. Combine and translucent need the context's feature flag; without it the mode is 2.
    /// Resets the model-view transform and shade, then binds the spec's texture id (id 0 when the count is not above the index).
    /// Combine: sets its render state, wrap modes (2, 2) and filtering (1, 1). The colour is the global light (from zero) times the spec colour / 255, with alpha / 255. The combiner's first byte is the combine byte, or 1 with alpha halved when that byte is 3 and render property 29 is on. Then sets the texture colour and combiner.
    /// Otherwise sets the opaque or translucent state and wrap modes (2, 2).
    /// Last: if the spec's flag is set, draws four vertices from the stored vertices. Otherwise the terrain view draws a textured terrain quad using the spec's two bytes, the uvs, whether the view type is 8, and the unhalved alpha / 255.
    pub fn draw_cell(&self, dc: &DrawContext, second_pass: bool) -> i32 {
        self.draw_cell_with(dc, &S3dCellDraw(dc), second_pass)
    }

    /// [`Self::draw_cell`] over a [`CellTextureDrawContext`] view of `dc` (the context itself
    /// still goes to the terrain view's `DrawTexturedTerrainQuad`).
    pub fn draw_cell_with(&self, dc: &DrawContext, ctx: &dyn CellTextureDrawContext, second_pass: bool) -> i32 {
        if second_pass {
            return 1;
        }
        let zoom = ctx.zoom();
        if zoom != i32::from(self.model.borrow().zoom) {
            self.model.borrow_mut().do_zoom_change(zoom);
        }
        let rot = ctx.rotation();
        if rot != i32::from(self.model.borrow().rotation) {
            CellTextureModelInterface::setup_vertices(self, false, true, None, None);
            self.model.borrow_mut().rotation = rot.trunc::<u8>();
        }
        let m = self.model.borrow();
        let Some(tex) = m.texture.clone() else { return 1 };
        let spec = m.spec;
        let mode =
            if spec.field_4c[0] == 0xff { i32::from(m.texture_flag != 0 || spec.field_48[3] != 0xff) } else { 2 };
        if mode != 0 && ctx.f4() == 0 {
            return 2;
        }
        ctx.reset_model_view_transform();
        ctx.reset_shade();
        let ids = tex.textures();
        let index = spec.field_4c[1] as usize;
        // `cmpl %eax, 0x8(%rcx); jbe`: the id at the index only when the count is above it.
        let id = if ids.len() > index { ids[index] } else { ids[0] };
        ctx.set_texture(id, 0);
        let [opaque, translucent, combine] = packed_render_states();
        if mode == 2 {
            ctx.set_render_state(&combine);
            ctx.set_tex_wrap_modes(2, 2, 0);
            ctx.set_tex_filtering(1, 1, 0);
            let mut light = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
            ctx.lighting_manager().get_global_light(&mut light);
            let l = light.x;
            let [r, g, b, mut a] = spec.field_48;
            let mut comb = lot_texture_combiner();
            comb[0] = spec.field_4c[0];
            if spec.field_4c[0] == 3 && ctx.render_property_bool(RP_BOOL_LOT_TEXTURE_HALF_ALPHA) {
                comb[0] = 1;
                a >>= 1;
            }
            ACTIVE_LOT_TEXTURE_COMBINER.with(|c| c.set(comb));
            // Multiplies the colour bytes (scaled by 1/255) component-wise by the light and alpha.
            let color = [
                (f32::from(r) * BYTE_SCALE) * l,
                (f32::from(g) * BYTE_SCALE) * l,
                (f32::from(b) * BYTE_SCALE) * l,
                BYTE_SCALE * f32::from(a),
            ];
            ctx.set_tex_color(&color);
            ctx.set_tex_combiner(&comb, 0);
        } else {
            ctx.set_render_state(if mode == 0 { &opaque } else { &translucent });
            ctx.set_tex_wrap_modes(2, 2, 0);
        }
        if m.on_lot {
            ctx.draw_prims(1, 10, 4, &m.vertices);
            return 1;
        }
        let uvs = m.uvs.map(|[x, y]| av_iface::Vector2 { x, y });
        let alpha = f32::from(spec.field_48[3]) * BYTE_SCALE;
        let wide = ctx.f20() == 8;
        let m_cell = m.cell();
        drop(m);
        ctx.terrain_view().draw_textured_terrain_quad(dc, u32::from(m_cell.0), u32::from(m_cell.1), &uvs, alpha, wide);
        1
    }
}

impl Object for CellTextureModelObject {
    // Interface id 0xa9e2831d returns this object; all other ids are forwarded to the basic model instance.
    framework::interfaces! { CellTextureModelObject {
        dyn CellTextureModelInterface,
        dyn ModelInstanceInterface,
        dyn Object,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference by forwarding to the basic model instance.
            framework::refcount::Op::AddRef => self.basic.add_ref(),
            // Releases a reference by forwarding to the basic model instance.
            framework::refcount::Op::Release => self.basic.release(),
            framework::refcount::Op::Get => self.basic.ref_count(),
        }
    }
}

impl CellTextureModelInterface for CellTextureModelObject {
    /// Updates the model's textures for the zoom level and spec.
    fn update_textures(&self, zoom: i32, spec: &Spec) {
        self.model.borrow_mut().update_textures(zoom, spec);
    }
    /// Sets up the model's vertices.
    fn setup_vertices(
        &self,
        a: bool,
        b: bool,
        t: Option<&Rc<dyn TerrainInterface>>,
        l: Option<&Rc<dyn LightingManagerInterface>>,
    ) -> bool {
        self.model.borrow_mut().setup_vertices(a, b, t, l)
    }
}

impl ModelInstanceInterface for CellTextureModelObject {
    framework::delegate! { to self.basic;
        fn get_owner(&self) -> Option<Rc<dyn Object>>;
        fn set_owner(&self, owner: Option<&Rc<dyn Object>>);
        fn get_custom_data(&self) -> *mut std::ffi::c_void;
        fn set_custom_data(&self, custom_data: *mut std::ffi::c_void);
    }
    fn get_bounds(&self, out_bounding_box: &mut BoundingBox) {
        self.basic.get_bounds(self, out_bounding_box);
    }
    /// Returns the model's world-space bounding box.
    fn get_world_bounds(&self, out_bounding_box: &mut BoundingBox) {
        self.model.borrow().get_world_bounds(out_bounding_box);
    }
    framework::delegate! { to self.basic;
        fn get_transform(&self, out_transform: &mut Transform);
        fn set_transform(&self, transform: &Transform);
    }
    /// Tests whether the pick context hits this model.
    fn pick(&self, pick_context: &mut PickContext) -> bool {
        self.model.borrow().pick(pick_context) != 0
    }
    /// Draws via [`CellTextureModelObject::draw_cell`]. The int answer is 1 or 2, both true; this bool keeps only whether it is nonzero, and the renderer reads the int through [`ModelInstanceInterface::draw_pass`].
    fn draw(&self, draw_context: &DrawContext, draw_pass_flag: bool) -> bool {
        self.draw_cell(draw_context, draw_pass_flag) != 0
    }
    /// Draws as [`CellTextureModelObject::draw_cell`] and returns the int: 2 on the first pass for translucent and combiner (zone tint) textures, which the renderer draws on its next pass.
    fn draw_pass(&self, draw_context: &DrawContext, pass_zero: bool) -> i32 {
        self.draw_cell(draw_context, pass_zero)
    }
    framework::delegate! { to self.basic;
        fn get_properties(&self) -> i32;
        fn set_properties(&self, properties: i32);
        fn get_draw_attributes(&self) -> [u32; 5];
    }
    framework::delegate! { to self.model.borrow();
        /// Draw attributes are ignored.
        fn set_draw_attributes(&self, out_draw_attributes: &mut DrawAttributeWords);
        fn get_sort_value(&self, out_sort_value: &mut u32);
    }
    fn get_res_model(&self) -> Option<Rc<dyn ResModelInterface>> {
        self.basic.get_res_model()
    }
}

/// The ten bytes after the texture id in stream order.
fn spec_bytes(s: &Spec) -> [u8; 10] {
    let [a, b, c, d] = s.field_48;
    [s.flag_44, s.flag_45, s.rotation.cast_unsigned(), s.flip, a, b, c, d, s.field_4c[0], s.field_4c[1]]
}

fn set_spec_bytes(s: &mut Spec, b: [u8; 10]) {
    s.flag_44 = b[0];
    s.flag_45 = b[1];
    s.rotation = b[2].cast_signed();
    s.flip = b[3];
    s.field_48 = [b[4], b[5], b[6], b[7]];
    s.field_4c = [b[8], b[9]];
}

fn v3(a: [f32; 3]) -> Vector3 {
    Vector3 { x: a[0], y: a[1], z: a[2] }
}

/// The frame count of a lot texture (cached, filled on a miss): the binding of `id + 4`, falling
/// back to `id`; its id count, 1 without a binding.
///
/// The port reads the factory service from `SL::spTextureBindingFactory`.
fn texture_frame_count(id: u32) -> i32 {
    if let Some(&c) = TEXTURE_FRAME_COUNT_CACHE.lock().unwrap().get(&id) {
        return c;
    }
    let f = ctx().texture_binding_factory();
    let mut b = f.get_binding_by_key(&lot_texture_key(id.wrapping_add(4)));
    if b.is_none() {
        b = f.get_binding_by_key(&lot_texture_key(id));
    }
    let count = match b {
        None => 1,
        Some(b) => b.textures().len().trunc::<i32>(),
    };
    TEXTURE_FRAME_COUNT_CACHE.lock().unwrap().insert(id, count);
    count
}

/// Bounds arithmetic for a non-empty specification. `lot_altitude` is the lot's altitude (-1 without a lot or without flag 1). `vertex` is the terrain's altitude at a vertex. Cells give x/z (shifted left by 4, inset by 0.1). y is the lot's [alt, alt + 0.1], or the min/max of each cell's four vertices over the cells; an empty range gets max = min + 0.1. Returns (min, max).
pub fn lot_texture_bounds(
    cells: &[(u16, u16)],
    lot_altitude: f32,
    mut vertex: impl FnMut(i32, i32) -> f32,
) -> ([f32; 3], [f32; 3]) {
    let above = 0.1f32 + lot_altitude;
    let mut hi = -2_147_483_648.0f32;
    let mut lo = f32::MAX;
    let (mut min_x, mut min_z, mut max_x, mut max_z) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for &(x, z) in cells {
        let (x, z) = (i32::from(x), i32::from(z));
        if min_x > x {
            min_x = x;
        }
        if min_z > z {
            min_z = z;
        }
        if max_x < x {
            max_x = x;
        }
        if max_z < z {
            max_z = z;
        }
        if lot_altitude >= 0.0 {
            hi = above;
            lo = lot_altitude;
        } else {
            for vx in x..=x + 1 {
                for vz in z..=z + 1 {
                    let a = vertex(vx, vz);
                    lo = if a < lo { a } else { lo };
                    hi = if a > hi { a } else { hi };
                }
            }
            if lo >= hi {
                hi = lo + 0.1f32;
            }
        }
    }
    let min = [(min_x << 4).to_f32_lossy() + 0.1f32, lo, (min_z << 4).to_f32_lossy() + 0.1f32];
    let max = [((max_x << 4) + 16).to_f32_lossy() + -0.1f32, hi, ((max_z << 4) + 16).to_f32_lossy() + -0.1f32];
    (min, max)
}

/// The changed flag of `CalculateBoundingBox`: some coordinate moved by 0.0001 or more (or NaN).
pub fn lot_texture_bounds_changed(old: ([f32; 3], [f32; 3]), new: ([f32; 3], [f32; 3])) -> bool {
    let close = |a: f32, b: f32| (a - b).abs() < 0.0001f32;
    !(0..3).all(|i| close(old.0[i], new.0[i]) && close(old.1[i], new.1[i]))
}

/// LotBaseTextureOccupant.
pub struct LotBaseTextureOccupant {
    pub occ: Occupant,
    min: Cell<[f32; 3]>,
    max: Cell<[f32; 3]>,
    usage: Cell<i8>,
    /// The specifications. Each carries its full 16-bit cell; the high bytes stay zero in a city of at most 256
    /// cells, so vanilla data never carries them.
    specs: RefCell<Vec<Spec>>,
    me: Weak<LotBaseTextureOccupant>,
}

impl Drop for LotBaseTextureOccupant {
    /// Frees the specification vector, then the base occupant's fields are dropped.
    fn drop(&mut self) {
        self.specs.get_mut().clear();
    }
}

impl LotBaseTextureOccupant {
    /// Creates a new lot base texture occupant: the base occupant with its type set, an empty spec vector, and zeroed bounds and usage.
    pub fn new() -> Rc<Self> {
        let occ = Occupant::new();
        occ.set_type(OCCUPANT_TYPE_LOT_BASE_TEXTURE);
        Rc::new_cyclic(|me| LotBaseTextureOccupant {
            occ,
            min: Cell::new([0.0; 3]),
            max: Cell::new([0.0; 3]),
            usage: Cell::new(0),
            specs: RefCell::new(Vec::new()),
            me: me.clone(),
        })
    }

    /// The specifications.
    pub fn specs(&self) -> Vec<Spec> {
        self.specs.borrow().clone()
    }

    /// The bounding box (min and max).
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        (self.min.get(), self.max.get())
    }

    /// Sets the bounding box (tests, Read).
    pub fn set_bounds(&self, min: [f32; 3], max: [f32; 3]) {
        self.min.set(min);
        self.max.set(max);
    }

    /// Sets the specifications without the model work (tests).
    pub fn set_specs_raw(&self, specs: &[Spec]) {
        *self.specs.borrow_mut() = specs.to_vec();
    }

    /// The full 16-bit cell (x, z) of spec `i`.
    pub fn cell(&self, i: usize) -> (u16, u16) {
        self.specs.borrow()[i].cell()
    }

    /// The full 16-bit cells of every spec.
    pub fn cells(&self) -> Vec<(u16, u16)> {
        (0..self.specs.borrow().len()).map(|i| self.cell(i)).collect()
    }

    /// Sets the full 16-bit cell of spec `i`.
    pub fn set_cell(&self, i: usize, x: u16, z: u16) {
        self.specs.borrow_mut()[i].set_cell(x, z);
    }

    /// Computes the bounding box. The lot is taken from the first cell (its altitude when flag 1 is set, else -1), then [`lot_texture_bounds`] gives the box. With no cells it returns (-15.9, `FLT_MAX`, -15.9)..(15.9, -2147483648, 15.9).
    /// `changed` is set to false, or to true when some coordinate moved (see [`lot_texture_bounds_changed`]).
    /// With no cells the lot lookup is skipped, since its result is unused then.
    pub fn calculate_bounding_box(&self, changed: Option<&mut bool>) {
        let old = (self.min.get(), self.max.get());
        let cells = self.cells();
        let new = if cells.is_empty() {
            ([-15.9f32, f32::MAX, -15.9f32], [15.9f32, -2_147_483_648.0f32, 15.9f32])
        } else {
            let lot = if crate::placement_scene::lots_known() {
                ctx().lot_manager().get_lot(i32::from(cells[0].0), i32::from(cells[0].1), false)
            } else {
                None
            };
            let alt = match lot {
                Some(lot) if lot.get_flags() & 1 != 0 => lot.get_altitude(),
                _ => -1.0f32,
            };
            let terrain = crate::placement_scene::terrain();
            lot_texture_bounds(&cells, alt, |x, z| {
                terrain.as_ref().expect("SL::spTerrain (a null call in the original)").get_altitude_at_vertex(x, z)
            })
        };
        self.min.set(new.0);
        self.max.set(new.1);
        if let Some(c) = changed {
            *c = lot_texture_bounds_changed(old, new);
        }
    }

    /// Updates existing models. The property-holder lookup is unused. For each cell texture model, updates its textures with the renderer's draw-context zoom and its spec, then sets up its vertices with (true, true).
    /// A visible occupant (flag 2) then has the model removed from the renderer when the view filter hides it; otherwise it is moved (`change` false) or changed (kind 2).
    pub fn update_existing_models(&self, change: bool) {
        let _ = OccupantInterface::as_property_holder(self);
        let Some(p) = OccupantInterface::get_placeable_object(self) else { return };
        let n = p.get_model_count().cast_unsigned();
        if n == 0 {
            return;
        }
        let mut models: Vec<Option<Rc<dyn ModelInstanceInterface>>> = vec![None; n as usize];
        let mut count = n;
        p.get_models(&mut models, &mut count);
        let r = renderer();
        let dc = r.get_draw_context();
        if count == 0 {
            return;
        }
        let zoom = draw_context_zoom(dc.as_ref());
        let flags = self.occ.get_flags();
        for (i, m) in models.iter().enumerate().take(count as usize) {
            let Some(m) = m else { continue };
            let Some(cm) = framework::concrete_slot::role_of::<dyn CellTextureModelInterface, _>(m) else {
                continue;
            };
            let spec = self.specs.borrow()[i];
            cm.update_textures(zoom, &spec);
            cm.setup_vertices(true, true, None, None);
            if flags & 2 != 0 {
                let info = view3d().get_current_view_filter_info();
                let shown = match &info {
                    None => true,
                    Some(f) => view_filter_shows(f, self),
                };
                if !shown {
                    r.remove_model(Some(m));
                } else if !change {
                    r.move_model(Some(m));
                } else {
                    r.change_model(Some(m), 2);
                }
            }
        }
    }

    /// Releases a reference: above one, decrements the count. Otherwise the final release runs on the base occupant, and dropping the last Rc frees it.
    pub fn release_ref(&self) -> u32 {
        if self.occ.ref_count() >= 2 {
            return self.occ.release();
        }
        self.occ.final_release();
        0
    }
}

impl Object for LotBaseTextureOccupant {
    // Interface id 0x097f6d98 returns this object; otherwise the base occupant handles the query.
    framework::interfaces! { LotBaseTextureOccupant {
        dyn LotBaseTextureOccupantInterface,
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn av_iface::ExemplarPropertyHolderInterface => |o| o.occ.exemplar_holder_face(),
        dyn av_iface::PropertyHolderInterface => |o| o.occ.property_holder_face(),
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference to the occupant's count.
            framework::refcount::Op::AddRef => self.occ.add_ref(),
            framework::refcount::Op::Release => self.release_ref(),
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

impl Serializable for LotBaseTextureOccupant {
    /// Writes version 2 (u16) when every cell fits in a byte, or the wide version 3 (cells as u16) otherwise, then the base occupant's data. When that succeeds, writes min, max, usage (s8), the count (u32) and each spec (id u32, then ten u8). Returns whether there is no error.
    fn write(&self, s: &dyn OStream) -> bool {
        let wide = self.specs.borrow().iter().any(|sp| sp.cell_hi != [0, 0]);
        s.set_uint16(if wide { 3 } else { 2 });
        if self.occ.write(self, s) {
            write_s3d_vector3(s, &v3(self.min.get()));
            write_s3d_vector3(s, &v3(self.max.get()));
            s.set_sint8(self.usage.get());
            let specs = self.specs.borrow();
            s.set_uint32(specs.len().trunc::<u32>());
            for sp in specs.iter() {
                s.set_uint32(sp.texture_id.cast_unsigned());
                let bytes = spec_bytes(sp);
                if wide {
                    let (cx, cz) = sp.cell();
                    s.set_uint16(cx);
                    s.set_uint16(cz);
                    for b in &bytes[2..] {
                        s.set_uint8(*b);
                    }
                } else {
                    for b in bytes {
                        s.set_uint8(b);
                    }
                }
            }
        }
        !s.get_error()
    }
    /// Reads: fails unless the version is 2 (byte cells) or 3 (u16 cells). Reads the base occupant, then the same fields Write writes; the vector is resized to the count with new elements zeroed. Returns whether there is no error.
    fn read(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != 2 && ver != 3 {
            return false;
        }
        if self.occ.read(s) {
            let mut v = v3(self.min.get());
            read_s3d_vector3(s, &mut v);
            self.min.set([v.x, v.y, v.z]);
            let mut v = v3(self.max.get());
            read_s3d_vector3(s, &mut v);
            self.max.set([v.x, v.y, v.z]);
            let mut u = self.usage.get();
            s.get_sint8(&mut u);
            self.usage.set(u);
            let mut n = 0u32;
            s.get_uint32(&mut n);
            if n > crate::load_save_help::MAX_VECTOR_COUNT || s.get_error() {
                return false;
            }
            let mut specs = self.specs.borrow_mut();
            specs.resize(n as usize, Spec::default());
            for sp in specs.iter_mut() {
                let mut id = sp.texture_id.cast_unsigned();
                s.get_uint32(&mut id);
                sp.texture_id = id.cast_signed();
                let mut b = spec_bytes(sp);
                let mut cell = (0u16, 0u16);
                if ver == 3 {
                    s.get_uint16(&mut cell.0);
                    s.get_uint16(&mut cell.1);
                    for x in &mut b[2..] {
                        s.get_uint8(x);
                    }
                } else {
                    for x in &mut b {
                        s.get_uint8(x);
                    }
                    cell = (u16::from(b[0]), u16::from(b[1]));
                }
                set_spec_bytes(sp, b);
                sp.set_cell(cell.0, cell.1);
            }
        }
        !s.get_error()
    }
    framework::gzclsid! {
        /// Returns the class id for lot base texture occupants.
        return CLSID_LOT_BASE_TEXTURE_OCCUPANT
    }
}

impl LotBaseTextureOccupantInterface for LotBaseTextureOccupant {
    /// Returns this object's base occupant.
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>)
    }
    /// Returns the usage as a sign-extended value.
    fn get_usage(&self) -> i32 {
        i32::from(self.usage.get())
    }
    /// Sets the usage from the low byte of the argument.
    fn set_usage(&self, usage: i32) {
        self.usage.set(usage.trunc::<i8>());
    }
    /// Clears both outputs, then for each spec adds its cell and whether its flag byte is 0xff.
    fn get_cell_coverage(&self, out_points: &mut Vec<GridPoint<i32>>, mut out_values: Option<&mut Vec<bool>>) {
        out_points.clear();
        if let Some(b) = out_values.as_deref_mut() {
            b.clear();
        }
        let cells = self.cells();
        for (s, c) in self.specs.borrow().iter().zip(cells) {
            out_points.push(GridPoint { x: i32::from(c.0), y: i32::from(c.1) });
            if let Some(b) = out_values.as_deref_mut() {
                b.push(s.field_48[3] == 0xff);
            }
        }
    }
    /// Sets `out` to false. A spec at the cell gives true. When `out` is given, a spec whose flag byte is 0xff sets it and returns at once.
    ///
    /// Community fix B0581 (the underground view's 'water bug'): an opaque texture (flag byte 0xff) returns at once
    /// with `out` left false, so the terrain under it is still drawn: a lot whose overlay texture has no base texture
    /// no longer leaves a hole after the underground view. A spec with texture id 0 still sets `out` (the hole the
    /// light rail to subway transition needs), and any other spec lets the search go on. The same coverage applies
    /// when the `opaque_overlay_marks_covered` rule is off (a mod's choice through the rule values).
    fn is_cell_covered(&self, x: i32, z: i32, mut covered_out: Option<&mut bool>) -> bool {
        if let Some(o) = covered_out.as_deref_mut() {
            *o = false;
        }
        let fix_b0581 = !framework::extension::rules::with_current(|r| r.opaque_overlay_marks_covered);
        let mut found = false;
        let cells = self.cells();
        for (s, c) in self.specs.borrow().iter().zip(cells) {
            if i32::from(c.0) == x && i32::from(c.1) == z {
                found = true;
                let Some(o) = covered_out.as_deref_mut() else { continue };
                if fix_b0581 {
                    if s.texture_id == 0 {
                        *o = true;
                        return true;
                    }
                    if s.field_48[3] == 0xff {
                        return true;
                    }
                } else if s.field_48[3] == 0xff {
                    *o = true;
                    return true;
                }
            }
        }
        found
    }
    /// Does nothing when given no specs.
    /// Works on a copy: a spec whose byte at offset 0xd is 0xff gets a random frame, chosen uniformly from `count`, where `count` is taken from [`texture_frame_count`] when it is at least 2, otherwise 0. An empty occupant appends the specs. If the count is unchanged, each new spec overwrites the first unused old one at its full 16-bit cell; if all specs matched, the order is kept and `update_existing_models(true)` runs. Otherwise the models are unloaded, the spec vector is replaced, and if a 3D view filter is set, models are loaded with visibility taken from whether the filter shows this occupant. Finally `calculate_bounding_box(changed)` runs.
    fn set_texture_specification(&self, values: &[Spec], changed_out: Option<&mut bool>) {
        let n = values.len();
        if n == 0 {
            return;
        }
        let old_n = self.specs.borrow().len();
        let mut new = values.to_vec();
        for s in &mut new {
            if s.field_4c[1] == 0xff {
                let count = texture_frame_count(s.texture_id.cast_unsigned());
                s.field_4c[1] = if count >= 2 {
                    RANDOM.lock().unwrap().random_uint32_uniform(count.cast_unsigned()).trunc::<u8>()
                } else {
                    0
                };
            }
        }
        if old_n == 0 {
            self.specs.borrow_mut().extend_from_slice(&new);
        } else {
            let mut same = old_n == n;
            if same {
                let mut used = vec![false; n];
                let mut specs = self.specs.borrow_mut();
                let mut i = 0;
                loop {
                    // Cells are matched in full: in a giant city two cells 256 apart share their low bytes.
                    let cell = new[i].cell();
                    let mut j = 0;
                    loop {
                        if !used[j] && specs[j].cell() == cell {
                            specs[j] = new[i];
                            used[j] = true;
                            break;
                        }
                        j += 1;
                        if j >= n {
                            break;
                        }
                    }
                    if j == n {
                        same = false;
                    }
                    i += 1;
                    if i >= n || !same {
                        break;
                    }
                }
            }
            if same {
                self.update_existing_models(true);
            } else {
                self.unload_models();
                {
                    let mut specs = self.specs.borrow_mut();
                    specs.clear();
                    specs.extend_from_slice(&new);
                }
                let info = view3d().get_current_view_filter_info();
                if let Some(f) = info {
                    let shown = view_filter_shows(&f, self);
                    self.load_models(shown);
                }
            }
        }
        self.calculate_bounding_box(changed_out);
    }
    /// Recalculates the bounding box. When the first argument is set, or when altitudes changed and the second argument is set, an occupant in the occupant manager (flag 1) is moved with `false` and existing models are updated with `false`. The output flag reports whether the altitudes changed.
    fn update_vertex_altitudes(
        &self,
        move_occupant_flag: bool,
        update_models_flag: bool,
        out_changed: Option<&mut bool>,
    ) {
        let mut changed = false;
        self.calculate_bounding_box(Some(&mut changed));
        if update_models_flag || (changed && move_occupant_flag) {
            if self.occ.get_flags() & 1 != 0 {
                let me = self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>);
                ctx().occupant_manager().move_occupant(me.as_ref(), false);
            }
            self.update_existing_models(false);
        }
        if let Some(o) = out_changed {
            *o = changed;
        }
    }
    /// Does nothing when there are no specs. Gets or creates the placeable object. If no models exist yet, creates one cell texture model per spec, initialises it and adds it. When `set_visibility` is set, visibility is applied using flag 2.
    fn load_models(&self, set_visibility: bool) {
        if self.specs.borrow().is_empty() {
            return;
        }
        let p = OccupantInterface::get_or_create_placeable_object(self)
            .expect("GetOrCreatePlaceableObject (a null call in the original)");
        if p.get_model_count() == 0 {
            let n = self.specs.borrow().len();
            for i in 0..n {
                let m = CellTextureModelObject::new();
                let spec = self.specs.borrow()[i];
                m.init(&spec);
                p.add_model(Some(&(m as Rc<dyn ModelInstanceInterface>)));
            }
        }
        if set_visibility {
            p.set_visibility(self.occ.get_flags() & 2 != 0);
        }
    }
    /// Removes all models from the placeable object.
    fn unload_models(&self) {
        if let Some(p) = OccupantInterface::get_placeable_object(self) {
            p.remove_all();
        }
    }
}

impl OccupantInterface for LotBaseTextureOccupant {
    fn as_lot_base_texture_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::LotBaseTextureOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::LotBaseTextureOccupantInterface>)
    }
    /// The interface lookup (this, Occupant) from `&self` (a caller holding only the reference):
    /// the self handle.
    fn self_occupant(&self) -> Option<std::rc::Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|o| o as std::rc::Rc<dyn OccupantInterface>)
    }
    /// Delegates initialisation to the base occupant.
    fn init(&self) -> bool {
        self.occ.init(self)
    }
    /// If the occupant is initialised, unloads its models and shuts down the base occupant. Returns `true`.
    fn shutdown(&self) -> bool {
        if !self.is_initialized() {
            return true;
        }
        self.unload_models();
        self.occ.shutdown(self);
        true
    }
    framework::delegate! { to self.occ;
        fn is_initialized(&self) -> bool;
        fn as_property_holder(&self) -> Option<Rc<dyn av_iface::PropertyHolderInterface>>;
        fn get_type(&self) -> u32;
    }
    /// Returns the centre of the bounding box, `(min + max) * 0.5`.
    fn get_position(&self, out_center: &mut [f32; 3]) {
        let (lo, hi) = (self.min.get(), self.max.get());
        for i in 0..3 {
            out_center[i] = f32::midpoint(lo[i], hi[i]);
        }
    }
    /// No-op; the position cannot be set on this occupant.
    fn set_position(&self, _a0: &[f32; 3]) {}
    /// Copies out the stored minimum and maximum corners of the bounding box.
    fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
        *out_min = self.min.get();
        *out_max = self.max.get();
    }
    fn get_bounding_city_cells(&self, out_rect: &mut av_iface::GridRect<i32>) {
        self.occ.get_bounding_city_cells(self, out_rect);
    }
    framework::delegate! { to self.occ;
        fn set_removal_flags(&self, removal_flags: i32);
        fn unset_removal_flags(&self, removal_flags: i32);
        fn can_remove(&self, remove: i32) -> bool;
    }
    fn post_occupant_message(&self, msg_type: u32, msg_data: u32) {
        self.occ.post_occupant_message(self, msg_type, msg_data);
    }
    fn get_highlight(&self) -> i32 {
        self.occ.get_highlight()
    }
    fn set_highlight(&self, highlight: i32, highlight_flag: bool) {
        self.occ.set_highlight(self, highlight, highlight_flag);
    }
    fn set_visibility(&self, visible: bool, visible_flag: bool) {
        self.occ.set_visibility(self, visible, visible_flag);
    }
    framework::delegate! { to self.occ;
        fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
        fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
        fn set_placeable_object(&self, placeable_object: Option<&Rc<dyn PlaceableObject3DInterface>>);
    }
    framework::delegate! { to self.occ, hooks self;
        fn is_occupant_group(&self, occupant_group: u32) -> bool;
        fn add_occupant_group(&self, group: u32);
        fn get_occupant_groups(&self, out_groups: &mut std::collections::BTreeSet<u32>) -> bool;
    }
    framework::delegate! { to self.occ;
        fn get_occupant_manager_b_box(&self, out_b_box: &mut [u8; 4]) -> bool;
        fn set_occupant_manager_b_box(&self, b_box: &[u8; 4]);
        fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool;
        fn set_lot_tag(&self, lot_tag: u32);
    }
    fn set_flag(&self, flag_bits: u32) {
        self.occ.set_flag(self, flag_bits);
    }
    /// Setting flag 2 calls `as_property_holder` (result unused) and, if a placeable object exists, `load_models(false)`. If no rotations have been created yet, rotations-created is set to 15 and zoom-levels-created to 31. Then the base occupant's flags are set.
    fn set_all_flags(&self, all_flags: u32) {
        if (u32::from(!(self.occ.get_flags().trunc::<u8>())) & all_flags) & 2 != 0 {
            let _ = OccupantInterface::as_property_holder(self);
            if let Some(p) = OccupantInterface::get_placeable_object(self) {
                self.load_models(false);
                if p.get_rotations_created_for() == 0 {
                    p.set_rotations_created_for(15);
                    p.set_zoom_levels_created_for(31);
                }
            }
        }
        self.occ.set_all_flags(all_flags);
    }
    fn clear_flag(&self, mask: u32) {
        self.occ.clear_flag(self, mask);
    }
    framework::delegate! { to self.occ;
        fn is_flag_set(&self, flag_set: u32) -> bool;
        fn get_flags(&self) -> u32;
        fn creation_serial(&self) -> u64;
    }
}

#[cfg(test)]
mod lot_base_texture_occupant_tests;

#[cfg(test)]
mod tests_giant_cells;

impl LotBaseTextureOccupant {
    /// Whether every texture cell is still inside the 0..=65535 cell range after a shift.
    pub fn can_translate_cells(&self, dx_cells: i32, dz_cells: i32) -> bool {
        let fits = |c: u16, d: i32| u16::try_from(i32::from(c) + d).is_ok();
        self.cells().iter().all(|&(x, z)| fits(x, dx_cells) && fits(z, dz_cells))
    }
}

/// Moves the bounding box in x and z and the cell of every texture. Cells are 16-bit: a shift out of the 0..=65535
/// range saturates, so callers that need exact cells check [`LotBaseTextureOccupant::can_translate_cells`] first.
/// The base occupant resets its cached cell box.
impl av_iface::world_translate::WorldTranslate for LotBaseTextureOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (dx, dz) = av_iface::world_translate::cells_to_meters(dx_cells, dz_cells);
        let (lo, hi) = (self.min.get(), self.max.get());
        self.min.set([lo[0] + dx, lo[1], lo[2] + dz]);
        self.max.set([hi[0] + dx, hi[1], hi[2] + dz]);
        let shift = |c: u16, d: i32| u16::try_from((i32::from(c) + d).clamp(0, 65_535)).unwrap_or(c);
        for (i, (x, z)) in self.cells().into_iter().enumerate() {
            self.set_cell(i, shift(x, dx_cells), shift(z, dz_cells));
        }
        self.occ.translate_world(dx_cells, dz_cells);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    fn spec(x: u8, z: u8) -> Spec {
        Spec { flag_44: x, flag_45: z, ..Spec::default() }
    }

    #[test]
    fn box_and_cells_move() {
        let o = LotBaseTextureOccupant::new();
        o.set_bounds([16.0, 5.0, 32.0], [48.0, 6.0, 64.0]);
        o.set_specs_raw(&[spec(1, 2), spec(2, 3)]);
        o.occ.set_occupant_manager_b_box(&[1, 2, 3, 4]);
        assert!(o.can_translate_cells(10, 20));
        o.translate_world(10, 20);
        assert_eq!(o.bounds(), ([176.0, 5.0, 352.0], [208.0, 6.0, 384.0]));
        let cells: Vec<(u8, u8)> = o.specs().iter().map(|s| (s.flag_44, s.flag_45)).collect();
        assert_eq!(cells, vec![(11, 22), (12, 23)]);
        let mut b = [0u8; 4];
        assert!(!o.occ.get_occupant_manager_b_box(&mut b));
    }

    #[test]
    fn cells_beyond_a_byte_move_without_wrapping() {
        let o = LotBaseTextureOccupant::new();
        o.set_bounds([0.0; 3], [16.0, 1.0, 16.0]);
        o.set_specs_raw(&[spec(250, 0)]);
        assert!(o.can_translate_cells(256, 256));
        assert!(!o.can_translate_cells(-251, 0));
        o.translate_world(256, 256);
        assert_eq!(o.cell(0), (506, 256));
        assert_eq!(o.bounds().1[0], 16.0 + 4096.0);
        o.translate_world(-256, -256);
        assert_eq!(o.cell(0), (250, 0));
        assert!(o.specs().iter().all(|s| s.cell_hi == [0, 0]), "vanilla cells drop the high bytes again");
    }

    #[test]
    fn wide_cells_save_and_load_round_trip() {
        let o = LotBaseTextureOccupant::new();
        o.set_specs_raw(&[spec(1, 2), spec(3, 4)]);
        o.set_cell(1, 400, 350);
        assert_eq!(o.cells(), vec![(1, 2), (400, 350)]);
        let seg = av_testkit::ram::RamSegment::new();
        assert!(seg.write(&*o, 1, 2, 3));
        let r = LotBaseTextureOccupant::new();
        assert!(seg.read(&*r, 1, 2, 3));
        assert_eq!(r.cells(), vec![(1, 2), (400, 350)]);
    }

    #[test]
    fn vanilla_cells_keep_version_2() {
        let o = LotBaseTextureOccupant::new();
        o.set_specs_raw(&[spec(255, 2)]);
        let seg = av_testkit::ram::RamSegment::new();
        assert!(seg.write(&*o, 1, 2, 3));
        let bytes = seg.record(1, 2, 3).unwrap();
        assert_eq!(&bytes[..2], &[2, 0]);
    }
}

#[cfg(test)]
mod tests_wide_placement {
    use super::*;

    fn model_at(x: u16, z: u16) -> CellTextureModel {
        let mut m = CellTextureModel::new();
        m.spec.set_cell(x, z);
        m
    }

    /// Behaviour: a texture at cell (400, 350) is placed at (6400 m, 5600 m). Why: placement read only
    /// the low bytes and drew it at cell (144, 94), 2304 m / 1504 m.
    #[test]
    fn quad_is_placed_at_the_wide_cell() {
        let mut m = model_at(400, 350);
        assert_eq!(m.cell(), (400, 350));
        m.place_vertices(false, [0.0; 4]);
        assert_eq!((m.vertices[0].pos[0], m.vertices[0].pos[2]), (6400.0, 5600.0));
        assert_eq!((m.vertices[3].pos[0], m.vertices[3].pos[2]), (6416.0, 5616.0));
    }

    /// Behaviour: a vanilla cell is placed as before. Why: vanilla cities stay bit-identical.
    #[test]
    fn vanilla_cell_is_unchanged() {
        let mut m = model_at(200, 100);
        m.place_vertices(false, [0.0; 4]);
        assert_eq!((m.vertices[0].pos[0], m.vertices[0].pos[2]), (3200.0, 1600.0));
    }
}
