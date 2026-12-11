//! Network occupant whose model comes ready from the exemplar (the base of bridges and tunnels). Its own fields start at offset `0x1d0`, which is the size of the base network occupant.
//! The base network occupant is defined elsewhere. What these bodies read from it (fields and virtual slots called on `this`) goes through [`NetworkOccupantBase`], which the complete object implements.
//! Validated by the tests below.

use framework::object::RoleLookup as _;

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::*;

use crate::network_occupant::NetworkDrawContext;
use framework::cast::*;

pub const CLSID_NETWORK_OCCUPANT_WITH_PRE_BUILT_MODEL: u32 = 0x49c1_a034;
/// Chooses which diagonal splits the square into the two shear planes; see [`NETWORK_FLAG_ALT_DIAGONAL`].
pub const NETWORK_FLAG_ALT_DIAGONAL: u32 = 0x0100_0000;
/// In `AddModel`: if the exemplar already has this property, there is nothing to mark.
pub const PROP_ADD_MODEL_CHECK: u32 = 0x6a84_5768;
/// In `AddModel`: a boolean property `true` with ID `0x4835c6a6` is added.
pub const PROP_ADD_MODEL_MARK: u32 = 0x4835_c6a6;

/// O que os corpos daqui leem de NetworkOccupant (R7-O0-21a/b): slots virtuais chamados em
/// `this` e campos da base. O objeto completo implementa; os testes usam um falso.
pub trait NetworkOccupantBase {
    /// Base query: whether a network flag is set.
    fn has_network_flag(&self, network_flag: u32) -> bool;
    /// Base query: the occupant's rotation.
    fn get_rotation(&self) -> u8;
    /// Base query: whether the occupant is flipped.
    fn get_flip(&self) -> bool;
    /// Base setter: sets rotation and flip together from a single byte.
    fn set_rotation_and_flip(&self, rotation_and_flip: u8);
    /// Base query: writes the occupant's position.
    fn get_position(&self, pos: &mut [f32; 3]);
    /// Const read of the occupant's position.
    fn get_position_const(&self, pos: &mut [f32; 3]);
    /// Computes the occupant's bounding box and stores it in the occupant's own fields.
    fn compute_own_bounding_box(&self);
    /// Y coordinate of corner `i`. The four corners are stored as vertices in the occupant's vertex
    /// array.
    fn corner_y(&self, i: usize) -> f32;
    /// Overlapping connection path ID (0: none).
    fn connection_path_id_override(&self) -> u32;
    /// The (x, z) offset that goes with the overlapping path ID.
    fn connection_path_offset(&self) -> [f32; 2];
    /// Sets the default exemplar of the property holder held by this occupant.
    fn set_default_exemplar(&self, exemplar: Option<&Rc<dyn ResExemplarInterface>>);
    /// Adds a property to the property holder with the given replace flag.
    fn add_property(&self, prop: &Rc<dyn PropertyInterface>, replace: bool) -> bool;

    // What the bodies below read from the base.
    // Base constructor, called by the derived constructor.
    fn base_construct(&self);
    /// The network flags word, read and written directly rather than through the flag check.
    fn network_flag_field(&self) -> u32;
    fn set_network_flag_field(&self, flags: u32);
    /// The connection path offset (x, z) is written by the derived constructor.
    fn set_connection_path_offset(&self, off: [f32; 2]);
    /// The position of vertex `i` (x, y, z).
    fn corner_pos(&self, i: usize) -> [f32; 3];
    /// The three vertex positions of each add-on part.
    fn add_on_part_positions(&self) -> Vec<[[f32; 3]; 3]>;
    /// Whether the base occupant is initialized.
    fn is_initialized(&self) -> bool;
    /// Whether a given flag is set on the base occupant.
    fn is_flag_set(&self, flag_bit: u32) -> bool;
    /// Sets visibility on the base occupant, with two boolean arguments.
    fn occupant_set_visibility(&self, a: bool, b: bool);
    /// Sets all flags of the base occupant at once.
    fn occupant_set_all_flags(&self, flags: u32);
    /// Reference-count increment and decrement of the base occupant.
    fn base_add_ref(&self) -> u32;
    fn base_release(&self) -> u32;
    /// Shuts down the base occupant and returns a bool.
    fn base_shutdown(&self) -> bool;
    /// Writes the base occupant to a stream.
    fn base_write(&self, s: &dyn OStream) -> bool;
    /// Reads the base occupant from a stream.
    fn base_read(&self, s: &dyn IStream) -> bool;
    /// Draws the base occupant with the given context and flag.
    fn base_draw(&self, ctx: &mut dyn NetworkDrawContext, visible: bool) -> bool;
    /// Computes the base occupant's bounding box into two output arrays.
    fn base_compute_bounding_box(&self, mn: &mut [f32; 3], mx: &mut [f32; 3]);
    /// Sets translucency of the base occupant with an alpha value.
    fn base_set_translucency(&self, on: bool, alpha: u8);
    /// Updates lighting on the base occupant via the lighting manager.
    fn base_update_lighting(&self, lm: Option<Rc<dyn LightingManagerInterface>>);
    /// Sets the base occupant's lit state.
    fn base_set_lit(&self, on: bool);
    /// Returns the piece ID (read-only).
    fn piece_id(&self) -> u32;
    /// Returns the rotation and flip (read-only).
    fn get_rotation_and_flip(&self) -> u8;
    fn get_network_flag(&self) -> u32;
    /// Gets the edge store and reads its raised edge type configuration.
    fn raised_edge_type_config(&self) -> u32;
    fn get_occupied_cell(&self, x: &mut u32, z: &mut u32) -> bool;
    fn get_model_instances(
        &self,
        zoom: i32,
        rotation: i32,
        out: &mut [Option<Rc<dyn ModelInstanceInterface>>],
        max: i32,
        count: &mut i32,
    ) -> bool;
    /// `m == this + vtbl[-0x18]`: the occupant's own ModelInstanceInterface (virtual base).
    fn is_own_model(&self, m: &Rc<dyn ModelInstanceInterface>) -> bool;
    /// Returns the default exemplar from the property holder.
    fn get_default_exemplar(&self) -> Option<Rc<dyn ResExemplarInterface>>;
    /// Reads the path info.
    fn path_info(&self) -> Option<Rc<dyn PathInfoInterface>>;
    /// Writes the path info.
    fn set_path_info(&self, p: Option<Rc<dyn PathInfoInterface>>);
    /// The 32 path connection bytes are zeroed.
    fn clear_path_connections(&self);
    /// This occupant as a network occupant, the argument the path info calls receive.
    fn as_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>>;

    // What Init and GetModelInstances read from the base.
    // Base `Init`, which the derived `Init` calls.
    fn base_init(&self) -> bool;
    /// The model instance's properties word, read and written directly by Init.
    fn model_properties(&self) -> u32;
    fn set_model_properties(&self, properties: u32);
    /// Sets the lit state. This is the call Init makes.
    fn set_lit(&self, on: bool);
    /// Base `GetModelInstances`, called from the derived one.
    fn base_get_model_instances(
        &self,
        zoom: i32,
        rotation: i32,
        out: &mut [Option<Rc<dyn ModelInstanceInterface>>],
        max: i32,
        count: &mut i32,
    ) -> bool;
    /// Updates the base model. This is a virtual call that the bridge overrides.
    fn update_base_model(&self, model: Option<&Rc<dyn ModelInstanceInterface>>);
    /// The alpha byte (byte 3) of vertex 0's colour.
    fn vertex0_alpha(&self) -> u8;
    /// `this + 8` as OccupantInterface* (`GetModelInstanceID`'s occupant and the models' owner).
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>>;

    // Calls that GetModelInstances makes on other classes.
    // These are provided methods of the occupant object rather than direct calls, so tests can record them as stubs. The production bodies below perform the real calls.
    fn pre_built_res_model(&self, key: &PersistResourceKey) -> Option<Rc<dyn ResModelInterface>> {
        let rm = crate::network_occupant::RES_MAN
            .with(|r| r.borrow().clone())
            .expect("cSC4NetworkOccupant::spResMan (null call in the original)");
        let mut out = None;
        if !rm.get_resource(key, IID_IS3D_RES_MODEL, &mut out, 0, None) {
            return None;
        }
        out.and_then(|face| face.role::<dyn ResModelInterface>())
    }
    /// Looks up the pre-built model resource for `key` through the shared static resource manager, requesting an `ResModelInterface`. The manager is not checked for null.
    /// Returns the model, or None if it is not found.
    fn pre_built_new_model_instance(&self) -> Option<Rc<dyn PreBuiltModelInstance>> {
        Some(crate::network_model::NetworkOccupantModelInstanceCom::new())
    }
    /// Gets the model instance ID, passing null for both output pointers.
    fn pre_built_model_instance_id(
        &self,
        occupant: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rotation: i32,
        object_rotation: i32,
        skip_view: bool,
    ) -> u32 {
        crate::model_maker_utility::get_model_instance_id_occupant(
            &**occupant,
            zoom,
            rotation,
            object_rotation,
            skip_view,
            None,
            None,
        )
    }
}

/// `GetModelInstances` creates a pre-built model instance object. Its non-virtual members are called directly. Its virtual ones are reached through the model-instance base: `SetOwner`, Get/SetTransform and Get/SetDrawAttributes.
pub trait PreBuiltModelInstance {
    /// Initialises the instance with a resource model and a frame index.
    fn init(&self, res: &Rc<dyn ResModelInterface>, frame: u32) -> bool;
    /// Prelights the instance; its result is not used here.
    fn prelight(&self);
    /// Deforms the instance given a rotation and flip, two bounding vectors, an origin vector, and a boolean flag.
    fn deform(&self, rotation: i32, flip: bool, lo: &Vector3, hi: &Vector3, origin: &Vector3, swap: bool);
    /// Applies the flip and lighting to the instance.
    fn flip_and_light(&self, flip: bool);
    /// Clips the instance to the two bounds, with a flag for Y-only clipping.
    fn clip(&self, lo: &Vector3, hi: &Vector3, y_only: bool);
    /// The object as a model instance (what goes to the output array).
    fn as_model_instance(&self) -> Rc<dyn ModelInstanceInterface>;
}

/// The key used by `GetModelInstances` has type `0x5ad0e817` and group `0xbadb57f1`. The instance is the model ID from `GetModelInstanceID`, or the support model ID.
pub const PRE_BUILT_MODEL_TYPE: u32 = 0x5ad0_e817;
pub const PRE_BUILT_MODEL_GROUP: u32 = 0xbadb_57f1;
/// The interface ID requested from `GetResource`: `ResModelInterface`.
pub const IID_IS3D_RES_MODEL: u32 = 0x9ad0_e7e3;
/// When this property is present, the model turns with the view and the instance ID lookup is passed `false`.
pub const PROP_MODEL_TURNS_WITH_VIEW: u32 = 0x2781_2821;
/// Network flag: the model is clipped below the terrain (or water) instead of being deformed onto it.
pub const NETWORK_FLAG_CLIP_MODEL: u32 = 0x0004_0000;

/// Record version written as 4; reading accepts versions 3 and 4.
pub const PRE_BUILT_MODEL_VERSION: u16 = 4;

/// `minss a, b`: `a < b ? a : b` (NaN gives `b`).
fn minss(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

/// Render property int 12 holds the shadow setting.
pub const RENDER_PROP_INT_SHADOWS: u32 = 12;

/// Reads the shadow setting directly from the render properties, without a null check.
fn shadow_setting() -> i32 {
    ctx().render_properties().int_value(RENDER_PROP_INT_SHADOWS)
}

/// Gets zoom and rotation from the view utility statics.
fn zoom_and_rotation() -> (i32, i32) {
    let (mut zoom, mut rotation) = (0, 0);
    ctx().view_utility_statics().get_zoom_and_rotation(&mut zoom, &mut rotation);
    (zoom, rotation)
}

/// `SL::spRenderer` as Render3DInterface (`SetTranslucency`'s IsModelInserted/ChangeModel).
fn renderer_3d() -> Rc<dyn Render3DInterface> {
    ctx().renderer()
}

/// Gets the terrain view's overlay manager as an overlay manager.
fn overlay_manager(view: &dyn TerrainViewInterface, kind: u32) -> Option<Rc<dyn OverlayManagerInterface>> {
    view.get_overlay_manager(TerrainViewOverlayManagerType(kind))
}

/// The four corners of the occupied cell, used when placing the shadow.
pub const K_NEXT_X: [i32; 4] = [0, 0, 1, 1];
pub const K_NEXT_Z: [i32; 4] = [0, 1, 1, 0];
/// Shadow decal key: type 0x7ab50e44, group 0x2bc2759a. The instance is the piece (or the support offset) plus the zoom, mapped through `MapShadowTexture`.
pub const SHADOW_DECAL_TYPE: u32 = 0x7ab5_0e44;
pub const SHADOW_DECAL_GROUP: u32 = 0x2bc2_759a;
/// Type code of the pre-built path info key.
pub const PRE_BUILT_PATH_INFO_TYPE: u32 = 0x2966_78f7;
pub const PRE_BUILT_PATH_INFO_GROUP: u32 = 0xa966_883f;
pub const IID_PATH_INFO: u32 = 0xa966_7793;

/// `NetworkOccupantWithPreBuiltModel`: the type's own fields.
#[derive(Default)]
pub struct NetworkOccupantWithPreBuiltModel {
    /// The offset of the model, set by `AddModel`.
    pub model_offset: Cell<[f32; 3]>,
    /// The two shear planes (`RecomputeShearTransform`), `[a, b, c]` with height = a*u + b*v + c in local
    /// coordinates; the first holds where u + v < 0.
    pub shear: Cell<[[f32; 3]; 2]>,
    /// The ID of the support model, set by `AddSupportModel`.
    pub support_model_id: Cell<u32>,
    /// The float value of the support model.
    pub support_model_value: Cell<f32>,
    /// The position of the support model.
    pub support_model_offset: Cell<[f32; 3]>,
    /// Shadow decal ID that replaces the piece ID (0: none; read and written).
    pub shadow_id_override: Cell<u32>,
    /// The rotation/flip that goes with `shadow_id_override`.
    pub shadow_rot_flip_override: Cell<u8>,
    /// The shadow decal IDs in the terrain overlay managers 0 (land) and 1
    /// (water); -1 none, -2 pending.
    pub shadow_decal: [Cell<i32>; 2],
    /// The last zoom, as used by `get_model_instances`.
    pub last_zoom: Cell<u8>,
    /// The shadow setting that Draw last saw.
    pub last_shadow_setting: Cell<u8>,
    /// The pre-built model instance, and the support model instance.
    pub model: RefCell<Option<Rc<dyn ModelInstanceInterface>>>,
    pub support_model: RefCell<Option<Rc<dyn ModelInstanceInterface>>>,
}

/// Releases the support model, then the base model, without clearing them. The base object is dropped by its owner, not here.
impl Drop for NetworkOccupantWithPreBuiltModel {
    fn drop(&mut self) {
        let s = self.support_model.get_mut().take();
        drop(s);
        let m = self.model.get_mut().take();
        drop(m);
    }
}

impl NetworkOccupantWithPreBuiltModel {
    /// Allocation is handled by the owner's `Rc`. The type's own fields are initialised as `construct` sets them.
    pub fn new() -> Self {
        let s = Self::default();
        s.init_own_fields();
        s
    }

    /// Initialises the type's own fields: the support offset (`shadow_id_override`) and the shear
    /// planes and the adjacent fields are zeroed, `shadow_rot_flip_override` is 0, the flag bytes
    /// `last_zoom` and `last_shadow_setting` are 0xff, the decal indices `shadow_decal` are -1, and the
    /// model handles `model` and `support_model` are null. The model-offset fields and
    /// `support_model_value` are left at zero.
    fn init_own_fields(&self) {
        self.support_model_offset.set([0.0; 3]);
        self.shadow_id_override.set(0);
        self.shadow_rot_flip_override.set(0);
        self.last_zoom.set(0xff);
        self.last_shadow_setting.set(0xff);
        self.shadow_decal[0].set(-1);
        self.shadow_decal[1].set(-1);
        self.model.replace(None);
        self.support_model.replace(None);
        self.shear.set([[0.0; 3]; 2]);
        self.support_model_id.set(0);
    }

    /// Constructs the base occupant, sets the vtables and own fields, sets bit 0x40 of a flag byte
    /// (network flag 0x400000, immovable), and zeroes the connection path offset.
    pub fn construct(&self, this: &dyn NetworkOccupantBase) {
        this.base_construct();
        self.init_own_fields();
        this.set_network_flag_field(this.network_flag_field() | 0x40_0000);
        this.set_connection_path_offset([0.0, 0.0]);
    }

    /// Adds a reference by delegating to the base occupant.
    pub fn add_ref(&self, this: &dyn NetworkOccupantBase) -> u32 {
        this.base_add_ref()
    }

    /// Releases a reference by delegating to the base occupant.
    pub fn release(&self, this: &dyn NetworkOccupantBase) -> u32 {
        this.base_release()
    }

    /// If not initialised, reports true. Otherwise nulls and releases the models in `model` and
    /// `support_model`, then runs the base shutdown.
    pub fn shutdown(&self, this: &dyn NetworkOccupantBase) -> bool {
        if !this.is_initialized() {
            return true;
        }
        let m = self.model.borrow_mut().take();
        drop(m);
        let s = self.support_model.borrow_mut().take();
        drop(s);
        this.base_shutdown()
    }

    /// If the shadow setting's low byte (signed) differs from `last_shadow_setting`, updates the
    /// shadow (forced) and stores the new value. Then draws through the base.
    pub fn draw(&self, this: &dyn NetworkOccupantBase, ctx: &mut dyn NetworkDrawContext, visible: bool) -> bool {
        let v = shadow_setting();
        if v.trunc::<i8>() != self.last_shadow_setting.get().cast_signed() {
            self.update_shadow(this, true);
            self.last_shadow_setting.set(v.trunc::<u8>());
        }
        this.base_draw(ctx, visible)
    }

    /// Sets visibility through the base, then updates the shadow without forcing.
    pub fn set_visibility(&self, this: &dyn NetworkOccupantBase, a: bool, b: bool) {
        this.occupant_set_visibility(a, b);
        self.update_shadow(this, false);
    }

    /// Sets all flags through the base, then updates the shadow without forcing.
    pub fn set_all_flags(&self, this: &dyn NetworkOccupantBase, flags: u32) {
        this.occupant_set_all_flags(flags);
        self.update_shadow(this, false);
    }

    /// Updates lighting through the base, then forces a shadow update.
    pub fn update_lighting(&self, this: &dyn NetworkOccupantBase, lm: Option<Rc<dyn LightingManagerInterface>>) {
        this.base_update_lighting(lm);
        self.update_shadow(this, true);
    }

    /// Sets the lit state through the base, then forces a shadow update.
    pub fn set_lit(&self, this: &dyn NetworkOccupantBase, on: bool) {
        this.base_set_lit(on);
        self.update_shadow(this, true);
    }

    /// Decides whether a shadow should exist. It is wanted when flags 1 and 4 are set and the
    /// shadow setting is above 2.
    /// With a land decal (!= -1), it is removed and re-added when wanted and forced, otherwise
    /// only removed when not wanted or forced. Without one, a shadow is added when wanted and there
    /// is no water decal or the update is forced. A water decal (!= -1) is removed when adding, or
    /// when not wanted or forced.
    /// Decals live in overlay managers 0 and 1 of the city terrain view. Adding requires a lighting
    /// manager that is not in night. The shadow texture is mapped from the piece (or support offset)
    /// plus zoom, with rotation and flip, flags masked with 0x1fff, and the raised edge
    /// configuration. Decal indices are set to -2 after adding, and a zero instance stops there.
    /// Raised pieces (flags & 0x40304 == 0x40000) only get a shadow when more than 8 above the
    /// terrain at their lowest corner, or when their corners differ by more than 5.8.
    /// The decal is placed at cell * 16 + 8, offset by the shadow direction's x and z (divided by its
    /// y), size 16, angle rotation * 0.25 with the rotation folded by the flip. It goes into the water
    /// manager when the cell has water.
    pub fn update_shadow(&self, this: &dyn NetworkOccupantBase, force: bool) {
        let setting = shadow_setting();
        let want = if this.is_flag_set(1) {
            let f = this.is_flag_set(4);
            (setting > 2) & f
        } else {
            false
        };
        let (mut remove, mut add);
        if self.shadow_decal[0].get() == -1 {
            let water = self.shadow_decal[1].get();
            add = ((water == -1) | force) & want;
            remove = water != -1;
            if water != -1 && !add {
                remove = !want | force;
                add = false;
            }
        } else if want & force {
            remove = true;
            add = true;
        } else {
            remove = !want | force;
            add = false;
        }
        if !add && !remove {
            return;
        }
        let (land, water) = if ::av_lib::placement_scene::active() {
            // A neighbouring tile's piece casts its shadow into the tile's own overlay managers.
            (::av_lib::placement_scene::overlay_manager(0), ::av_lib::placement_scene::overlay_manager(1))
        } else {
            let Some(city) = ctx().try_city() else { return };
            let Some(terrain) = city.get_terrain() else { return };
            let Some(view) = terrain.get_view() else { return };
            (overlay_manager(&*view, 0), overlay_manager(&*view, 1))
        };
        let (Some(land), Some(water)) = (land, water) else { return };
        if remove {
            for (slot, mgr) in [(&self.shadow_decal[0], &land), (&self.shadow_decal[1], &water)] {
                match slot.get() {
                    -2 => slot.set(-1),
                    -1 => {}
                    id => {
                        mgr.remove_overlay(id.cast_unsigned());
                        slot.set(-1);
                    }
                }
            }
        }
        if !add {
            return;
        }
        let Some(lm) = ctx().try_lighting_manager() else { return };
        let night = ::av_lib::placement_scene::current().map_or_else(|| lm.is_night(), |scene| scene.night);
        if night {
            return;
        }
        let (zoom, _rotation) = zoom_and_rotation();
        let (mut cx, mut cz) = (0u32, 0u32);
        this.get_occupied_cell(&mut cx, &mut cz);
        let dir = lm.get_shadow_direction();
        let k = f32::from_bits(0x8000_0000); // Sign-bit-only value, i.e. negative zero.
        let sx = dir.x * k;
        let sy = dir.y;
        let sz = k * dir.z;
        let piece = this.piece_id();
        let mut rot_flip = this.get_rotation_and_flip();
        let mut id = self.shadow_id_override.get();
        if id != 0 {
            rot_flip = self.shadow_rot_flip_override.get();
        } else {
            id = piece;
        }
        let id = id.wrapping_add(zoom.cast_unsigned());
        let nm = ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager()");
        let flags = this.get_network_flag() & 0x1fff;
        let raised = this.raised_edge_type_config();
        let inst = nm.map_shadow_texture(id, &mut rot_flip, flags, raised);
        let key = PersistResourceKey { type_id: SHADOW_DECAL_TYPE, group_id: SHADOW_DECAL_GROUP, instance_id: inst };
        self.shadow_decal[0].set(-2);
        self.shadow_decal[1].set(-2);
        if inst == 0 {
            return;
        }
        let ter = ::av_lib::placement_scene::terrain().expect("SL::spTerrain (a null one crashes the original)");
        if this.network_flag_field() & 0x40304 == 0x40000 {
            let mut lo = 100000.0f32;
            let mut hi = 0.0f32;
            for i in 0..4 {
                let y = this.corner_y(i);
                let alt = ter.get_altitude_at_vertex(
                    (cx.cast_signed()).wrapping_add(K_NEXT_X[i]),
                    (cz.cast_signed()).wrapping_add(K_NEXT_Z[i]),
                );
                let d = y - alt;
                lo = if d < lo { d } else { lo };
                hi = if d > hi { d } else { hi };
            }
            // Thresholds: a height above terrain of 8, and a corner difference of 5.8.
            if !(lo > 8.0) && !(hi - lo > f32::from_bits(0x40b9_999a)) {
                return;
            }
        }
        let sx = sx / sy;
        let sz = sz / sy;
        let flip = (rot_flip.cast_signed()) < 0;
        let rot = if flip { rot_flip.wrapping_add(2) } else { rot_flip.wrapping_neg() } & 3;
        let x = ((cx << 4).to_f32_lossy() + sx) + 8.0;
        let z = ((cz << 4).to_f32_lossy() + sz) + 8.0;
        let angle = (f64::from(rot) * 0.25).to_f32_lossy(); // The shadow angle is the rotation times 0.25.
        let pos = Vector2 { x, y: z };
        if ter.cell_has_water(cx, cz) {
            self.shadow_decal[1].set(water.add_shadow_decal_key(&key, &pos, 16.0, angle, flip));
        } else {
            self.shadow_decal[0].set(land.add_shadow_decal_key(&key, &pos, 16.0, angle, flip));
        }
    }

    /// Without a default exemplar, defers to the base. Otherwise takes the bounds of the model instances for the current zoom and rotation (up to 10). The occupant's own model and empty bounds are skipped. The first non-empty box is used and the rest are joined onto it. Each instance is detached from its owner and released.
    /// If there are no instances, nothing is written. If the result is empty, the quad's vertices 0 and 2 are used. Add-on part vertices then widen the box, and x and z are clamped to the quad (vertex 0 for min, vertex 2 for max).
    pub fn compute_bounding_box(&self, this: &dyn NetworkOccupantBase, mn: &mut [f32; 3], mx: &mut [f32; 3]) {
        if this.get_default_exemplar().is_none() {
            this.base_compute_bounding_box(mn, mx);
            return;
        }
        let (zoom, rotation) = zoom_and_rotation();
        let mut list: [Option<Rc<dyn ModelInstanceInterface>>; 10] = Default::default();
        let mut count = 0i32;
        this.get_model_instances(zoom, rotation, &mut list, 10, &mut count);
        if count == 0 {
            return;
        }
        let mut lo = [1.0f32; 3];
        let mut hi = [0.0f32; 3];
        for slot in list.iter_mut().take(count.max(0).wrap::<usize>()) {
            let m = slot.take().expect("GetModelInstances: null instance");
            if !this.is_own_model(&m) {
                let mut b = BoundingBox { min: Vector3::new(1.0, 1.0, 1.0), max: Vector3::new(0.0, 0.0, 0.0) };
                m.get_world_bounds(&mut b);
                let (bl, bh) = ([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]);
                if !(bl[0] > bh[0]) {
                    if lo[0] > hi[0] {
                        lo = bl;
                        hi = bh;
                    } else {
                        for k in 0..3 {
                            hi[k] = if hi[k] > bh[k] { hi[k] } else { bh[k] };
                            lo[k] = if lo[k] < bl[k] { lo[k] } else { bl[k] };
                        }
                    }
                }
                m.set_owner(None);
            }
            drop(m);
        }
        if count < 0 || lo[0] > hi[0] {
            let corner_min = this.corner_pos(0);
            let corner_max = this.corner_pos(2);
            for k in 0..3 {
                lo[k] = if corner_min[k] < corner_max[k] { corner_min[k] } else { corner_max[k] };
                hi[k] = if corner_min[k] > corner_max[k] { corner_min[k] } else { corner_max[k] };
            }
        }
        *mn = lo;
        *mx = hi;
        for part in this.add_on_part_positions() {
            for v in part {
                for k in 0..3 {
                    if mn[k] > v[k] {
                        mn[k] = v[k];
                    }
                }
                for k in 0..3 {
                    if v[k] > mx[k] {
                        mx[k] = v[k];
                    }
                }
            }
        }
        let corner_min = this.corner_pos(0);
        let corner_max = this.corner_pos(2);
        mn[0] = if corner_min[0] > mn[0] { corner_min[0] } else { mn[0] };
        mn[2] = if corner_min[2] > mn[2] { corner_min[2] } else { mn[2] };
        mx[0] = if mx[0] > corner_max[0] { corner_max[0] } else { mx[0] };
        mx[2] = if mx[2] > corner_max[2] { corner_max[2] } else { mx[2] };
    }

    /// If already initialised, returns true. Otherwise runs the base init (returning false if it
    /// fails), masks the model property byte and sets bit 0x40, sets the lit state from whether it is
    /// night, recomputes the shear transform, and returns true.
    pub fn init(&self, this: &dyn NetworkOccupantBase) -> bool {
        if this.is_initialized() {
            return true;
        }
        if !this.base_init() {
            return false;
        }
        this.set_model_properties((this.model_properties() & 0xffff_ffaf) | 0x40);
        let lm = ctx().lighting_manager();
        this.set_lit(lm.is_night());
        self.recompute_shear_transform(this);
        true
    }

    /// Places a freshly fetched model. Starts from an identity transform, applies the Y rotation of the angle and then the flip (negating the first row), sets translation to offset plus position, and stores it on the model. Returns the translation, which the clip uses for its y.
    fn place_model(
        &self,
        this: &dyn NetworkOccupantBase,
        model: &dyn ModelInstanceInterface,
        angle: impl FnOnce() -> f32,
        offset: [f32; 3],
    ) -> [f32; 3] {
        let e = |x, y, z| Vector3 { x, y, z };
        let mut t = Transform {
            generation: 0,
            flags: 0,
            rot: Matrix3 { rows: [e(1.0, 0.0, 0.0), e(0.0, 1.0, 0.0), e(0.0, 0.0, 1.0)] },
            trans_scale: [0.0, 0.0, 0.0, 1.0],
        };
        model.get_transform(&mut t);
        let mut pos = [0f32; 3];
        this.get_position(&mut pos);
        let (s, c) = framework::x86_libm::sincosf(angle());
        let z = 0.0f32;
        let s0 = s * z;
        let nc0 = -(c * z);
        let s00 = s0 + z;
        t.rot.rows = [e(c, nc0, s), e(s00, 1.0 - s0 * z, nc0), e(z - s, s00, c)];
        t.flags |= 4;
        t.generation = t.generation.wrapping_add(1);
        if this.get_flip() {
            let r = &mut t.rot.rows[0];
            *r = e(-r.x, -r.y, -r.z);
            t.flags |= 4;
            t.generation = t.generation.wrapping_add(1);
        }
        let p = [offset[0] + pos[0], offset[1] + pos[1], offset[2] + pos[2]];
        t.trans_scale[0] = p[0];
        t.trans_scale[1] = p[1];
        t.trans_scale[2] = p[2];
        t.flags |= 1;
        t.generation = t.generation.wrapping_add(1);
        model.set_transform(&t);
        p
    }

    /// If vertex 0's alpha is not 0xff, copies the model's draw attributes: sets bit 1 of the first byte and sets the float alpha to alpha/255.
    fn copy_alpha(this: &dyn NetworkOccupantBase, model: &dyn ModelInstanceInterface) {
        if this.vertex0_alpha() == 0xff {
            return;
        }
        let mut attrs = model.get_draw_attributes();
        attrs[0] |= 2;
        attrs[4] = (i32::from(this.vertex0_alpha()).to_f32_lossy() * f32::from_bits(0x3b80_8081)).to_bits();
        model.set_draw_attributes(&mut attrs);
    }

    /// Adds the model to the output list and stores it in the slot, replacing the old one if different, with reference counts kept in step.
    fn keep_model(slot: &RefCell<Option<Rc<dyn ModelInstanceInterface>>>, model: &Rc<dyn ModelInstanceInterface>) {
        let same = slot.borrow().as_ref().is_some_and(|o| std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(model)));
        if !same {
            let old = slot.replace(Some(model.clone()));
            drop(old);
        }
    }

    /// Base instances come first. With a default exemplar, reads the turns-with-view property to get the
    /// model instance ID for the current zoom and rotation. An ID of 0 returns at once, with no support
    /// model and no shadow. The no-lighting check property disables lighting.
    /// Creates the main model from the pre-built model key and initialises it (on failure the main
    /// model is released), then places it. With the clip flag, it is clipped below the lowest corner of the
    /// occupied cell, using the water level where the water surface shows, otherwise the terrain
    /// altitude. With lighting it is prelit and flip-lit.
    /// Without the clip flag and with lighting, it is prelit and deformed onto the terrain using rotation,
    /// flip, the shear planes, an origin at the negated offset of any path ID override, and whether the
    /// view-dependent network flag is set. It is then flip-lit.
    /// Copies the alpha, sets the owner, records the output and stores the model, then updates the base
    /// model. A non-zero support model id places a second model with its own angle and offset, without
    /// clip or deform, stored separately. Finally, a zoom other than the stored shadow setting updates
    /// the shadow (forced) and stores it. The return value is always false.
    pub fn get_model_instances(
        &self,
        this: &dyn NetworkOccupantBase,
        zoom: i32,
        rotation: i32,
        out: &mut [Option<Rc<dyn ModelInstanceInterface>>],
        max: i32,
        count: &mut i32,
    ) -> bool {
        this.base_get_model_instances(zoom, rotation, out, max, count);
        if let Some(ex) = this.get_default_exemplar() {
            let mut key =
                PersistResourceKey { type_id: PRE_BUILT_MODEL_TYPE, group_id: PRE_BUILT_MODEL_GROUP, instance_id: 0 };
            let holder = ex.as_isc_property_holder().expect("AsISCPropertyHolder (null call in the original)");
            let with_view = holder.has_property(PROP_MODEL_TURNS_WITH_VIEW);
            let object_rotation = i32::from(this.get_rotation());
            let occ = this.as_occupant().expect("this+8 as cISC4Occupant");
            let owner = av_iface::occupant_handle(occ.clone());
            key.instance_id = this.pre_built_model_instance_id(&occ, zoom, rotation, object_rotation, !with_view);
            if key.instance_id == 0 {
                return false;
            }
            let no_light = holder.has_property(PROP_ADD_MODEL_CHECK);
            let angle = || {
                if with_view {
                    -ctx().view_utility_statics().rotation_angle_f24()
                } else {
                    ctx().view_utility_statics().get_object_y_rotation_angle(object_rotation)
                }
            };
            if let Some(res) = this.pre_built_res_model(&key) {
                let mi = this.pre_built_new_model_instance();
                match mi.as_ref().filter(|m| m.init(&res, 0)) {
                    None => {
                        let old = self.model.borrow_mut().take();
                        drop(old);
                    }
                    Some(m) => {
                        let model = m.as_model_instance();
                        let p = self.place_model(this, &*model, angle, self.model_offset.get());
                        if this.has_network_flag(NETWORK_FLAG_CLIP_MODEL) {
                            let (mut cx, mut cz) = (0u32, 0u32);
                            this.get_occupied_cell(&mut cx, &mut cz);
                            let h = clip_floor(cx, cz);
                            let lo = Vector3 { x: -f32::MAX, y: h - p[1], z: -f32::MAX };
                            let hi = Vector3 { x: f32::MAX, y: f32::MAX, z: f32::MAX };
                            m.clip(&lo, &hi, true);
                            if !no_light {
                                m.prelight();
                                m.flip_and_light(this.get_flip());
                            }
                        } else if !no_light {
                            let mut origin = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
                            if this.connection_path_id_override() != 0 {
                                this.get_flip();
                                this.get_rotation();
                                this.get_rotation();
                                let off = this.connection_path_offset();
                                origin.x = -off[0];
                                origin.z = -off[1];
                            }
                            m.prelight();
                            let rot = this.get_rotation();
                            let flip = this.get_flip();
                            let swap = this.has_network_flag(NETWORK_FLAG_ALT_DIAGONAL);
                            let [p0, p1] = self.shear.get();
                            let v = |a: [f32; 3]| Vector3 { x: a[0], y: a[1], z: a[2] };
                            m.deform(i32::from(rot), flip, &v(p0), &v(p1), &origin, swap);
                            m.flip_and_light(this.get_flip());
                        }
                        Self::copy_alpha(this, &*model);
                        model.set_owner(Some(&owner));
                        out[(*count).wrap::<usize>()] = Some(model.clone());
                        *count += 1;
                        this.update_base_model(Some(&model));
                        Self::keep_model(&self.model, &model);
                    }
                }
                drop(res);
                drop(mi);
            }
            let support = self.support_model_id.get();
            if support != 0 {
                key.instance_id = support;
                if let Some(res) = this.pre_built_res_model(&key) {
                    let mi = this.pre_built_new_model_instance();
                    match mi.as_ref().filter(|m| m.init(&res, 0)) {
                        None => {
                            let old = self.support_model.borrow_mut().take();
                            drop(old);
                        }
                        Some(m) => {
                            let model = m.as_model_instance();
                            let (o, so) = (self.model_offset.get(), self.support_model_offset.get());
                            let extra = self.support_model_value.get();
                            self.place_model(
                                this,
                                &*model,
                                || angle() + extra,
                                [o[0] + so[0], o[1] + so[1], o[2] + so[2]],
                            );
                            if !no_light {
                                m.prelight();
                                m.flip_and_light(this.get_flip());
                            }
                            model.set_owner(Some(&owner));
                            Self::copy_alpha(this, &*model);
                            out[(*count).wrap::<usize>()] = Some(model.clone());
                            *count += 1;
                            Self::keep_model(&self.support_model, &model);
                        }
                    }
                    drop(res);
                    drop(mi);
                }
            }
        }
        if i32::from(self.last_zoom.get().cast_signed()) != zoom {
            self.update_shadow(this, true);
            self.last_zoom.set(zoom.trunc::<u8>());
        }
        false
    }

    /// Returns the cached path info if present. Otherwise, with a default exemplar, looks up the path resource by its type and group key (using the path ID override if set), mapped through the network manager.
    /// A path without elevation is replaced by its elevation-enabled clone. The transformed copy for this occupant is cached. With an override, it is offset and scissored to the quad's x and z (vertices 0 and 2) plus the offset. Null returns null.
    /// Without network flag `0x10_0000`, wrong-way paths are removed. Then edges are verified, the 32 connection bytes are zeroed, and the connection bitmap is initialised.
    pub fn get_path_info(&self, this: &dyn NetworkOccupantBase) -> Option<Rc<dyn PathInfoInterface>> {
        if let Some(p) = this.path_info() {
            return Some(p);
        }
        let ex = this.get_default_exemplar()?;
        let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        ex.get_key(&mut key);
        let _ = ex.as_isc_property_holder();
        key.type_id = PRE_BUILT_PATH_INFO_TYPE;
        key.group_id = PRE_BUILT_PATH_INFO_GROUP;
        let ov = this.connection_path_id_override();
        if ov != 0 {
            key.instance_id = ov;
        }
        key.instance_id =
            ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager()").map_path(key.instance_id);
        let me = this.as_network_occupant();
        let res = ::av_res::exemplar_cache::sp_rm_slots()
            .expect("cSC4NetworkOccupant::spResMan")
            .get_resource(&key, IID_PATH_INFO)
            .and_then(|b| b.role::<dyn PathInfoInterface>());
        if let Some(mut found) = res {
            if !found.use_elevation()
                && let Some(c) = found.clone_path_info()
            {
                c.set_use_elevation_flag(true);
                found = c;
            }
            let copy = found.create_transformed_copy(me.as_ref());
            drop(found);
            if let Some(copy) = copy {
                if this.connection_path_id_override() == 0 {
                    this.set_path_info(Some(copy));
                } else {
                    let (corner_start, corner_end) = (this.corner_pos(0), this.corner_pos(2));
                    let rect =
                        GridRect { x1: corner_start[0], y1: corner_start[2], x2: corner_end[0], y2: corner_end[2] };
                    let off = this.connection_path_offset();
                    let cut = copy.offset_and_scissor(off[0], 0.0, off[1], &rect);
                    drop(copy);
                    let none = cut.is_none();
                    this.set_path_info(cut);
                    if none {
                        return None;
                    }
                }
                if !this.has_network_flag(0x10_0000) {
                    this.path_info().expect("+0x190").remove_wrong_way_paths(me.as_ref());
                }
            }
        }
        let p = this.path_info()?;
        p.verify_path_edges(me.as_ref());
        this.clear_path_connections();
        p.initialize_network_connection_bitmap(me.as_ref());
        Some(p)
    }

    /// Applies the base behaviour. Then, for each support model that exists, sets bit 1 of the first draw-attribute byte when on or clears it when off, and sets the float alpha to alpha/255 when on or 1.0 when off. A model the renderer already has is re-sent to it.
    pub fn set_translucency(&self, this: &dyn NetworkOccupantBase, on: bool, alpha: u8) {
        this.base_set_translucency(on, alpha);
        let a = i32::from(alpha).to_f32_lossy() * f32::from_bits(0x3b80_8081);
        for slot in [&self.model, &self.support_model] {
            let Some(m) = slot.borrow().clone() else { continue };
            let mut attrs = m.get_draw_attributes();
            let b0 = attrs[0].trunc::<u8>();
            let b0 = if on { b0 | 2 } else { b0 & 0xfd };
            attrs[0] = (attrs[0] & !0xff) | u32::from(b0);
            let f = if on { a } else { 1.0f32 }; // Alpha used: the given alpha when on, otherwise 1.0.
            attrs[4] = f.to_bits();
            m.set_draw_attributes(&mut attrs);
            let r = renderer_3d();
            if r.is_model_inserted(Some(&m)) {
                r.change_model(Some(&m), 5);
            }
        }
    }

    /// True if a support model id is set. Otherwise falls back to the base check of network flag bit 30 (0x40000000) in the flags word.
    pub fn is_support_pylon_present(&self, this: &dyn NetworkOccupantBase) -> bool {
        self.support_model_id.get() != 0 || this.has_network_flag(0x4000_0000)
    }

    pub fn is_managed_globally(&self) -> bool {
        true
    }

    pub fn get_gzclsid(&self) -> u32 {
        CLSID_NETWORK_OCCUPANT_WITH_PRE_BUILT_MODEL
    }

    /// Does nothing for this type.
    pub fn update_base_model(&self, _model: Option<&Rc<dyn ModelInstanceInterface>>) {}

    pub fn has_view_dependent_model(&self) -> bool {
        true
    }

    /// Builds the two shear planes from the corner heights and the y coordinate of the position (`GetPosition`).
    /// Without [`NETWORK_FLAG_ALT_DIAGONAL`] the diagonal runs from corner 0 to 2; with it, from corner 1 to 3.
    pub fn recompute_shear_transform(&self, this: &dyn NetworkOccupantBase) {
        let mut pos = [0f32; 3];
        this.get_position(&mut pos);
        let y = [this.corner_y(0), this.corner_y(1), this.corner_y(2), this.corner_y(3)];
        let k = 0.0625f32;
        let planes = if this.has_network_flag(NETWORK_FLAG_ALT_DIAGONAL) {
            let c = (y[1] + y[3]) * 0.5 - pos[1];
            [[(y[3] - y[0]) * k, (y[1] - y[0]) * k, c], [(y[2] - y[1]) * k, (y[2] - y[3]) * k, c]]
        } else {
            let c = (y[0] + y[2]) * 0.5 - pos[1];
            [[(y[2] - y[1]) * k, (y[1] - y[0]) * k, c], [(y[3] - y[0]) * k, (y[2] - y[3]) * k, c]]
        };
        self.shear.set(planes);
    }

    /// Adds a model using the default exemplar, rotation and mirror, displacement, and box.
    /// If the exemplar lacks property 0x6a845768, adds the bool property 0x4835c6a6 set to true to the occupant.
    pub fn add_model(
        &self,
        this: &dyn NetworkOccupantBase,
        exemplar: Option<&Rc<dyn ResExemplarInterface>>,
        offset: &[f32; 3],
        rotation_and_flip: u8,
    ) {
        this.set_default_exemplar(exemplar);
        this.set_rotation_and_flip(rotation_and_flip);
        self.model_offset.set(*offset);
        this.compute_own_bounding_box();
        let Some(exemplar) = exemplar else { return };
        // Gets the property holder from the exemplar, then checks it with `has_property`.
        // The original does not test the null holder.
        let holder = exemplar.as_isc_property_holder().expect("cISCResExemplar sem property holder");
        if holder.has_property(PROP_ADD_MODEL_CHECK) {
            return;
        }
        let prop = new_bool_property(PROP_ADD_MODEL_MARK, true);
        this.add_property(&prop, false);
    }

    /// Stores the support model's fields: the id (`support_model_id`), the value
    /// (`support_model_value`), and the offset.
    pub fn add_support_model(&self, id: u32, value: f32, offset: [f32; 3]) {
        self.support_model_id.set(id);
        self.support_model_value.set(value);
        self.support_model_offset.set(offset);
    }

    /// The shear plane for (u, v): if `!(s < 0)` holds (NaN included), it uses the second plane;
    /// otherwise it uses the first.
    fn plane(&self, s: f32) -> [f32; 3] {
        let p = self.shear.get();
        if s < 0.0 { p[0] } else { p[1] }
    }

    /// Moves the node into local coordinates (rotation 0..3, mirror, and displacement of the overlaid path ID), then adds the height of the shear plane to y.
    /// For rotation values above 3, u and v are set to 0 after the `GetFlip` call; leftover register contents are not reproduced.
    pub fn transform_node(&self, this: &dyn NetworkOccupantBase, p: &mut Vector3) {
        let rotation = this.get_rotation();
        let flip = this.get_flip();
        let (mut u, mut v) = match rotation {
            0 => (p.x, p.z),
            1 => (-p.z, p.x),
            2 => (-p.x, -p.z),
            3 => (p.z, -p.x),
            _ => (0.0, 0.0),
        };
        if flip {
            u = -u;
        }
        if this.connection_path_id_override() != 0 {
            let off = this.connection_path_offset();
            u += off[0];
            v += off[1];
        }
        let s = if this.has_network_flag(NETWORK_FLAG_ALT_DIAGONAL) { v } else { -v };
        let pl = self.plane(s + u);
        let h = v * pl[1] + u * pl[0];
        let h = h + pl[2];
        p.y += h;
    }

    /// Returns the height of the shear plane at world (x, z), relative to the position.
    pub fn get_altitude(&self, this: &dyn NetworkOccupantBase, x: f32, z: f32) -> f32 {
        let mut pos = [0f32; 3];
        this.get_position_const(&mut pos);
        let dx = x - pos[0];
        let dz = z - pos[2];
        let s = if this.has_network_flag(NETWORK_FLAG_ALT_DIAGONAL) { dz } else { -dz };
        let pl = self.plane(s + dx);
        let t = pos[1] + dx * pl[0];
        let t = dz * pl[1] + t;
        pl[2] + t
    }

    /// Writes version 4 as a u16, then the base occupant data. If that succeeds, writes three f32 values,
    /// `shadow_id_override` as u32, a u8, and `support_model_id` as u32. When `support_model_id` is
    /// non-zero, also writes the support model value and offset as f32.
    /// Returns true only if no error occurred.
    pub fn write(&self, this: &dyn NetworkOccupantBase, s: &dyn OStream) -> bool {
        s.set_uint16(PRE_BUILT_MODEL_VERSION);
        if this.base_write(s) {
            let off = self.model_offset.get();
            s.set_float32(off[0]);
            s.set_float32(off[1]);
            s.set_float32(off[2]);
            s.set_uint32(self.shadow_id_override.get());
            s.set_uint8(self.shadow_rot_flip_override.get());
            s.set_uint32(self.support_model_id.get());
            if self.support_model_id.get() != 0 {
                s.set_float32(self.support_model_value.get());
                let p = self.support_model_offset.get();
                s.set_float32(p[0]);
                s.set_float32(p[1]);
                s.set_float32(p[2]);
            }
        }
        !s.get_error()
    }

    /// Reads the data written by `write`. Only versions 3 and 4 are accepted; any other version returns
    /// false. The base occupant data is read first.
    /// If that succeeds, reads the same fields as `write`. In version 3, six u32 values are read and
    /// discarded before `shadow_id_override`, and one more u32 is discarded at the end.
    /// Each read receives the current value of its field by reference. Returns true only if no error
    /// occurred.
    pub fn read(&self, this: &dyn NetworkOccupantBase, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver.wrapping_sub(3) > 1 {
            return false;
        }
        if this.base_read(s) {
            let mut off = self.model_offset.get();
            s.get_float32(&mut off[0]);
            self.model_offset.set(off);
            s.get_float32(&mut off[1]);
            self.model_offset.set(off);
            s.get_float32(&mut off[2]);
            self.model_offset.set(off);
            if ver < 4 {
                let mut skip = 0u32;
                for _ in 0..6 {
                    s.get_uint32(&mut skip);
                }
            }
            let mut v = self.shadow_id_override.get();
            s.get_uint32(&mut v);
            self.shadow_id_override.set(v);
            let mut b = self.shadow_rot_flip_override.get();
            s.get_uint8(&mut b);
            self.shadow_rot_flip_override.set(b);
            let mut id = self.support_model_id.get();
            s.get_uint32(&mut id);
            self.support_model_id.set(id);
            if id != 0 {
                let mut f = self.support_model_value.get();
                s.get_float32(&mut f);
                self.support_model_value.set(f);
                let mut p = self.support_model_offset.get();
                s.get_float32(&mut p[0]);
                self.support_model_offset.set(p);
                s.get_float32(&mut p[1]);
                self.support_model_offset.set(p);
                s.get_float32(&mut p[2]);
                self.support_model_offset.set(p);
            }
            if ver <= 3 {
                let mut skip = 0u32;
                s.get_uint32(&mut skip);
            }
        }
        !s.get_error()
    }

    /// Returns the normal of the shear plane at (x, z). It is not normalized: `(-a, 1, -b)`.
    pub fn get_normal(&self, this: &dyn NetworkOccupantBase, x: f32, z: f32) -> Vector3 {
        let mut pos = [0f32; 3];
        this.get_position_const(&mut pos);
        let dx = x - pos[0];
        let dz = z - pos[2];
        let s = if this.has_network_flag(NETWORK_FLAG_ALT_DIAGONAL) { dz } else { -dz };
        let pl = self.plane(dx + s);
        Vector3 { x: -pl[0], y: 1.0, z: -pl[1] }
    }
}

/// Creates a new property with the given id, takes a reference, and sets its value from a bool wrapped as a variant, the same way `add_model` does.
fn new_bool_property(id: u32, value: bool) -> Rc<dyn PropertyInterface> {
    let prop: Rc<dyn PropertyInterface> = ::av_lib::property::Property::new(id).into_rc();
    // The temporary variant is dropped at the end of the scope.
    let v = ::av_lib::property::VariantCom::from_bool(value);
    prop.set_property_value(&v);
    prop
}

/// The prebuilt model only keeps offsets relative to the occupant's position, and its model instances follow the
/// network occupant body. There is no world-space data of its own to move.
impl av_iface::world_translate::WorldTranslate for NetworkOccupantWithPreBuiltModel {
    fn translate_world(&self, _dx_cells: i32, _dz_cells: i32) {}
}

/// The height a clipped prebuilt model (a bridge) is cut at over cell (`cx`, `cz`): the lowest water level at the
/// cell's four corners while the terrain shows water, otherwise the lowest ground at them. The terrain is the one
/// occupants are placed on, so a neighbouring tile's bridge is cut against that tile's own water and ground.
fn clip_floor(cx: u32, cz: u32) -> f32 {
    let terrain = ::av_lib::placement_scene::terrain().expect("SL::spTerrain (a null one crashes the original)");
    if terrain.get_water_surface_display_state() {
        let (x0, z0) = ((cx << 4).to_f32_lossy(), (cz << 4).to_f32_lossy());
        let a = terrain.get_water_level_xz(x0, z0);
        let x1 = x0 + 16.0;
        let b = terrain.get_water_level_xz(x1, z0);
        let z1 = z0 + 16.0;
        let c = terrain.get_water_level_xz(x1, z1);
        let d = terrain.get_water_level_xz(x0, z1);
        minss(minss(d, c), minss(b, a))
    } else {
        let (x, z) = (cx.cast_signed(), cz.cast_signed());
        let a = terrain.get_altitude_at_vertex(x, z);
        let b = terrain.get_altitude_at_vertex(x.wrapping_add(1), z);
        let c = terrain.get_altitude_at_vertex(x.wrapping_add(1), z.wrapping_add(1));
        let d = terrain.get_altitude_at_vertex(x, z.wrapping_add(1));
        minss(minss(d, c), minss(b, a))
    }
}

#[cfg(test)]
mod tests_tile_terrain;

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn relative_offsets_stay() {
        let m = NetworkOccupantWithPreBuiltModel::default();
        m.model_offset.set([1.0, 2.0, 3.0]);
        m.support_model_offset.set([4.0, 5.0, 6.0]);
        m.translate_world(256, 256);
        assert_eq!(m.model_offset.get(), [1.0, 2.0, 3.0]);
        assert_eq!(m.support_model_offset.get(), [4.0, 5.0, 6.0]);
    }
}
