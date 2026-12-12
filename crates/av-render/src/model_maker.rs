//! The concrete model maker type. av_iface keeps the `ModelMaker = dyn Any` placeholder,
//! so whoever holds the `Rc<dyn Any>` downcasts it with `downcast_ref::<ModelMaker>`.
//! State lives in Cell/RefCell because every method takes `&self`. Only the members the ported
//! functions touch have a field.
//! Unlike the original game, the resource manager handle is `dyn Any` without a `GetResource`
//! trait, and the framework has no system-memory query. Functions that depend on these have a
//! `_with` variant that takes the result as a parameter (the body), and the unsuffixed version
//! stays `todo!`.

use av_api::prelude::RoleLookup;
use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
/// The test modules reach `Cell` through `use super::*`; the model maker itself no longer uses it.
#[cfg(test)]
use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use ::av_lib::occupant_filter::OccupantTypesFilterHashed;
use av_iface::*;

use crate::model_background_loader::ModelBackgroundLoader;
use crate::model_maker_utils::ZoomRotationModelChangeOccupantFilter;
use framework::message2::{MessageServer2Interface, TargetRef};

/// COM class ID of the model maker.
pub const CLSID_MODEL_MAKER: u32 = 0xa9c7_41b3;
/// The model maker's primary interface ID.
pub const IID_MODEL_MAKER: u32 = 0xa9c7_41b3;
/// The id the lot developer is saved under in the model maker's state.
const LOT_DEVELOPER_SERIAL_ID: u32 = 0x4818_e5d2;
/// The message-target interface ID the model maker also answers.
pub const IID_MODEL_MAKER_452294AA: u32 = 0x4522_94aa;

/// Load radius increment per megabyte of system memory, one entry per zoom level.
pub const K_RADIUS_INCREMENT_PER_MEGABYTE: [f32; 5] = [0.5, 0.25, 0.125, 0.0625, 0.03125];
/// Minimum load radius for each zoom level.
pub const K_MIN_LOAD_RADIUS: [i32; 5] = [8, 8, 6, 6, 6];
/// Texture IDs used by the dynamic texture rebuild, one per zoom level.
pub const TEXTURE_IDS: [u32; 5] = [0x294e_cdd0, 0x294e_cdd0, 0x294e_cdd0, 0x294e_cdd0, 0x894f_d650];
/// Base instance IDs for the placeholder model instance, one per zoom level.
pub const K_BASE_INST_IDS: [u32; 5] = [0x2a0e_0000, 0x2a0d_0000, 0x2a0c_0000, 0x2a0b_0000, 0x2a0a_0000];
/// Occupant types accepted by the model filter, in the order the filter is built.
pub const MODEL_FILTER_TYPES: [u32; 11] = [
    0x2781_28a0,
    0x68fd_0c69,
    0x895d_1169,
    0x7475_8926,
    0xa823_821e,
    0x497f_6d9d,
    0xc772_bf98,
    0x2890_d4de,
    0x2a18_3167,
    0x8a13_918a,
    0x6a11_bd2b,
];
/// Occupant types accepted by the shadow filter.
pub const SHADOW_FILTER_TYPES: [u32; 5] = [0x68fd_0c69, 0x497f_6d9d, 0xc772_bf98, 0x2a18_3167, 0x8a13_918a];

/// The model property bit a flora occupant's models carry.
pub const FLORA_MODEL_PROPERTY: i32 = 0x80;

/// Exists only in Avenue, as the toggle behind the Retina `HiDPI` level-of-detail bump
/// [`port_retina_lod`];
/// it is off by default.
static PORT_RETINA_LOD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Exists only in Avenue, for the Retina `HiDPI` level-of-detail bump: turns the model LOD bump on
/// or off (the front end turns it on in live play when the backing scale is 2 or more). See
/// [`port_model_zoom`].
pub fn set_port_retina_lod(on: bool) {
    PORT_RETINA_LOD.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Exists only in Avenue, for the Retina `HiDPI` level-of-detail bump: whether building, prop and
/// flora models are taken one zoom level more detailed than the camera's. Always false in the
/// deterministic mode, so automated runs and the differential tests see the original's models.
pub fn port_retina_lod() -> bool {
    !framework::clock::deterministic() && PORT_RETINA_LOD.load(std::sync::atomic::Ordering::Relaxed)
}

/// Exists only in Avenue, for the Retina `HiDPI` level-of-detail bump: returns the zoom whose model IDs an
/// occupant uses at the camera's `zoom` (0..=4). When off, this is `zoom`. When on, it is `zoom + 1`
/// capped at 4: with a 2x backing scale each model is drawn with twice the pixels, the size of the next
/// zoom's textures. The models of every zoom share the same world-space bounds, so only mesh and texture
/// detail grow.
/// `zoom_mask` is the occupant's zoom mask. The bump only happens when the mask allows both zooms, so an
/// occupant hidden at `zoom` stays hidden, and one that is shown keeps a model. Only model IDs change;
/// placeable 'created for' masks stay those of the camera's zoom.
/// Unlike the original game, this raises the LOD by one rather than only lowering it, and this applies
/// to live play only. Zooms 4 and 5 share the same pitch (45 degrees). Zooms 1-3 (30/35/40) show the next
/// zoom's texture, baked at a pitch 5 degrees steeper, on the same 3D geometry.
pub fn port_retina_model_zoom(zoom: i32, on: bool, zoom_mask: Option<u32>) -> i32 {
    if !on || !(0..=4).contains(&zoom) {
        return zoom;
    }
    let bumped = (zoom + 1).min(4);
    if let Some(m) = zoom_mask
        && ((m >> zoom) & 1 == 0 || (m >> bumped) & 1 == 0)
    {
        return zoom;
    }
    bumped
}

/// Exists only in Avenue: applies [`port_retina_model_zoom`] to `occ` with [`port_retina_lod`]. Animated
/// model classes keep the camera's zoom (they receive it through the zoom-and-rotation setter), as does an
/// occupant without a property holder.
pub fn port_model_zoom(occ: &dyn OccupantInterface, zoom: i32) -> i32 {
    if !port_retina_lod() {
        return zoom;
    }
    let class = ::av_networks::model_maker_utility::get_occupant_model_class(occ);
    if class == 0xaa12_3bf9 || class == 0xea12_3be1 {
        return zoom;
    }
    let Some(h) = occ.as_property_holder() else { return zoom };
    let mut mask = 0u32;
    let m = av_iface::get_property_value(&*h, 0x0abf_c024, &mut mask).then_some(mask);
    port_retina_model_zoom(zoom, true, m)
}

/// The 25 messages that shutdown removes from the message service when its flag is on, in removal order.
pub const MODEL_MAKER_DRAG_MESSAGES: [u32; 25] = [
    <msg::OccupantInit as MessageId>::ID,
    <msg::OccupantShutdown as MessageId>::ID,
    <msg::OccupantChanged as MessageId>::ID,
    <msg::OccupantMoved as MessageId>::ID,
    <msg::LotConditionChanged as MessageId>::ID,
    <msg::OccupantHighlight as MessageId>::ID,
    <msg::RegionThumbnailBegin as MessageId>::ID,
    <msg::RegionThumbnailEnd as MessageId>::ID,
    <msg::PostViewZoom as MessageId>::ID,
    <msg::ViewChanged as MessageId>::ID,
    <msg::PostViewRotate as MessageId>::ID,
    <msg::PostViewScroll as MessageId>::ID,
    <msg::OccupantInserted as MessageId>::ID,
    <msg::OccupantRemoved as MessageId>::ID,
    <msg::Msg99ef1144 as MessageId>::ID,
    <msg::ViewFilterChanged as MessageId>::ID,
    <msg::BuildingCompletion as MessageId>::ID,
    <msg::OccupantLitChanged as MessageId>::ID,
    <msg::PropStateChanged as MessageId>::ID,
    <msg::DeferOccupantOperations as MessageId>::ID,
    <msg::LightingChanged as MessageId>::ID,
    <msg::AppIdle as MessageId>::ID,
    <msg::ScrollBegin as MessageId>::ID,
    <msg::ScrollEnd as MessageId>::ID,
    <msg::EffectsParsed as MessageId>::ID,
];

/// Shuts down the model background loader.
fn model_background_loader_shutdown(loader: &BackgroundLoader) {
    loader.borrow_mut().shutdown();
}

/// The model background loader, held in the `background_loader` field: the port's loader behind a
/// `RefCell`, shared with the model maker's helpers.
pub type BackgroundLoader = Rc<RefCell<ModelBackgroundLoader>>;

/// Generates, for each plain field of a state struct kept behind one `RefCell`, a getter named like the field and a
/// `set_<field>` setter on the shell. Every accessor takes and drops its own borrow, so no borrow outlives a call and
/// an accessor can be used freely inside another call's arguments.
macro_rules! state_accessors {
    ($shell:ident => $cell:ident, $state:ident { $($field:ident : $ty:ty => $setter:ident,)* }) => {
        impl $shell {
            $(
                #[doc = concat!("The `", stringify!($field), "` field of the plain-data state.")]
                #[inline]
                pub fn $field(&self) -> $ty {
                    self.$cell.borrow().$field
                }

                #[doc = concat!("Stores the `", stringify!($field), "` field of the plain-data state.")]
                #[inline]
                pub fn $setter(&self, value: $ty) {
                    self.$cell.borrow_mut().$field = value;
                }
            )*
        }
    };
}

/// A `u8` field readable and writable through `&self`, `Send + Sync` (an atomic, not a `Cell`).
#[derive(Debug, Default)]
pub struct AtomicU8Field(std::sync::atomic::AtomicU8);

impl AtomicU8Field {
    /// A field holding `v`.
    pub const fn new(v: u8) -> Self {
        Self(std::sync::atomic::AtomicU8::new(v))
    }

    /// The current value.
    pub fn get(&self) -> u8 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Stores `v`.
    pub fn set(&self, v: u8) {
        self.0.store(v, std::sync::atomic::Ordering::Relaxed);
    }
}

/// An `i32` field readable and writable through `&self`, `Send + Sync` (an atomic, not a `Cell`).
#[derive(Debug, Default)]
pub struct AtomicI32Field(std::sync::atomic::AtomicI32);

impl AtomicI32Field {
    /// A field holding `v`.
    pub const fn new(v: i32) -> Self {
        Self(std::sync::atomic::AtomicI32::new(v))
    }

    /// The current value.
    pub fn get(&self) -> i32 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Stores `v`.
    pub fn set(&self, v: i32) {
        self.0.store(v, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Deferred occupant operation: holds an owned reference to the occupant and the operation type.
pub struct DeferredOccupantOperation {
    pub occupant: Option<Rc<dyn OccupantInterface>>,
    pub op: u8,
    /// The previous and current highlight state. The highlight handler writes into the element
    /// already in the vector; the constructor does not touch them, and the port starts them at 0.
    pub old_highlight: u8,
    pub new_highlight: u8,
}

impl DeferredOccupantOperation {
    /// Creates the operation, keeping a clone of the occupant (if any) and the operation type.
    pub fn new(occupant: Option<&Rc<dyn OccupantInterface>>, op: u32) -> Self {
        Self { occupant: occupant.cloned(), op: op.trunc::<u8>(), old_highlight: 0, new_highlight: 0 }
    }
}

/// Exists only in Avenue (B0444): the most entries each map of [`PortOccupantModelCache`] holds
/// (parked model instances, shadow sources, pristine snapshots); past it the oldest entries go
/// first. 180000: at 48000 a dense 128x128 city filled it at zoom 2 and every zoom out to 1 or 0
/// evicted the models parked at zooms 2 and 3 (measured with `AVENUE_FRAME_LOG=1`).
pub const PORT_OCCUPANT_CACHE_MAX: usize = 180_000;

/// Exists only in Avenue (B0444): the state a model instance had when it was handed out, before `AddModel`
/// and its callers changed it: the properties, the draw attributes and every material (lot-state night
/// layers and resource flags). Restoring it makes a parked instance equal to a fresh one again. The meshes
/// are never written after the frame is built.
struct PortPristine {
    properties: i32,
    draw_attributes: [u32; 5],
    materials: Vec<::av_scene3d::material::Material>,
}

/// The live material `i` inside a mesh-and-material object; `None` for a null slot.
///
/// The object hands out interior pointers to its materials, so the returned reference is a writable view of data
/// the object owns; callers use it for one statement run and never keep two for the same `i` alive.
fn live_material(mm: &dyn MeshAndMaterialInterface, i: u32) -> Option<&mut ::av_scene3d::material::Material> {
    // SAFETY: `material_mut(i)` returns the Material alive inside `mm` (the object owns it for as long as `mm`
    // is borrowed, and its address does not change while no mesh is added), so a non-null pointer is valid and
    // aligned for the borrow's lifetime; `as_mut` maps a null slot to `None`. The callers are single-threaded
    // (the game thread) and take at most one such reference at a time.
    unsafe { mm.material_mut(i).as_mut() }
}

impl PortPristine {
    fn capture(inst: &dyn ModelInstanceInterface) -> Option<Self> {
        let mm = inst.as_mesh_and_material()?;
        let n = mm.mesh_count().cast_unsigned();
        let mut materials = Vec::with_capacity(n as usize);
        for i in 0..n {
            materials.push(live_material(&*mm, i)?.clone());
        }
        Some(Self { properties: inst.get_properties(), draw_attributes: inst.get_draw_attributes(), materials })
    }

    /// Writes the snapshot back; false (nothing usable) if the frame no longer matches.
    ///
    /// Only what differs is written: most parked instances (props, trees, unlit buildings) never
    /// had a material touched, and the deep clone of every material (texture binding `Rc`s
    /// included) on each reuse was most of the restore's cost. A field-by-field, bit-exact compare
    /// ([`material_bits_eq`]: bindings by identity, the float by its bits) decides; it catches a
    /// write from any site (this file, effects, networks) without tracking them, and an equal
    /// material left in place is the same state the clone would have written.
    fn restore(&self, inst: &Rc<dyn ModelInstanceInterface>) -> bool {
        let Some(mm) = inst.as_mesh_and_material() else { return false };
        if mm.mesh_count().cast_unsigned() as usize != self.materials.len() {
            return false;
        }
        for (i, m) in self.materials.iter().enumerate() {
            // Nothing else borrows the parked instance's materials.
            let Some(live) = live_material(&*mm, i.trunc::<u32>()) else { return false };
            if !material_bits_eq(live, m) {
                *live = m.clone();
            }
        }
        // `SetProperties` stores the low 16 bits and `GetProperties` reads them back, so an equal
        // value makes the write a no-op; the draw attributes are a plain 20-byte copy.
        if inst.get_properties() != self.properties {
            inst.set_properties(self.properties);
        }
        if inst.get_draw_attributes() != self.draw_attributes {
            let mut a = self.draw_attributes;
            inst.set_draw_attributes(&mut a);
        }
        true
    }
}

/// Exists only in Avenue (B0444): `a` and `b` hold the very same state: every field equal, the
/// texture bindings the same object (`TextureBindingRef`'s `PartialEq` is `Rc::ptr_eq`) and the
/// layer scale bit-identical (the derived `PartialEq` would take -0.0 for 0.0 and reject NaN ==
/// NaN).
fn material_bits_eq(a: &::av_scene3d::material::Material, b: &::av_scene3d::material::Material) -> bool {
    let layer_eq = |x: &::av_scene3d::material::MaterialLayer, y: &::av_scene3d::material::MaterialLayer| {
        x.texture_id == y.texture_id
            && x.binding == y.binding
            && x.bytes == y.bytes
            && x.b14 == y.b14
            && x.b15 == y.b15
            && x.b16 == y.b16
            && x.scale.to_bits() == y.scale.to_bits()
    };
    a.valid == b.valid
        && a.flags == b.flags
        && a.b6 == b.b6
        && a.b7 == b.b7
        && a.b8 == b.b8
        && a.b9 == b.b9
        && a.ba == b.ba
        && a.layer_count == b.layer_count
        && layer_eq(&a.layers[0], &b.layers[0])
        && layer_eq(&a.layers[1], &b.layers[1])
}

/// A fresh instance the cache knows the pristine state and the resource of.
struct PortFresh {
    inst: std::rc::Weak<dyn ModelInstanceInterface>,
    res: std::rc::Weak<dyn ResModelInterface>,
    key: (u32, u32, u32),
    pristine: Rc<PortPristine>,
}

/// An instance an occupant had for another zoom or rotation, detached and kept for its next use.
struct PortParked {
    occ: std::rc::Weak<dyn OccupantInterface>,
    res: std::rc::Weak<dyn ResModelInterface>,
    inst: Rc<dyn ModelInstanceInterface>,
    pristine: Rc<PortPristine>,
    stamp: u64,
}

/// What the shadow builder read from the model before its shadow calls: the model bounds and, for each mesh with a material and at least 3 vertices, the layer 0 texture and the extracted positions and UVs. `None` means the search found nothing and the build returned 0.
#[derive(Clone)]
pub(crate) struct PortShadowSource {
    pub(crate) bounds: BoundingBox,
    pub(crate) meshes: Rc<Vec<PortShadowMesh>>,
}

pub(crate) struct PortShadowMesh {
    pub(crate) tex: Option<TextureBindingRef>,
    pub(crate) n: u32,
    pub(crate) verts: Vec<Vector3>,
    pub(crate) uvs: Vec<Vector2>,
}

/// The inputs a shadow source depends on besides the occupant: zoom, rotation, orientation (`v11`),
/// night flag, render level, view scale and shadow minimum (bit patterns) and the first model id.
pub(crate) type PortShadowSig = (i32, i32, i32, bool, i32, u32, u32, u32, u32, u32);

struct PortShadowEntry {
    occ: std::rc::Weak<dyn OccupantInterface>,
    sig: PortShadowSig,
    source: Option<PortShadowSource>,
    stamp: u64,
    /// The shadow transform and transformed bounds [`ModelMaker::port_emit_shadow`] last built
    /// for this source, with the inputs they came from.
    xform: Option<PortShadowXform>,
}

/// Exists only in Avenue (B0444): what `port_emit_shadow` derives from the occupant's position before its
/// `AddShadow` calls: the model transform (with the 90-degree x rotation) and the model bounds after that
/// transform. Both depend only on the position bits, the orientation, the night flag and
/// [`ShadowEnv::port_transform_memo_key`] (the view yaw the transform reads without the flag). A
/// ground-following model (one whose property reads the terrain and networks) never gets a key and is
/// always rebuilt.
#[derive(Clone)]
pub(crate) struct PortShadowXform {
    pub(crate) pos: [u32; 3],
    pub(crate) flag: bool,
    pub(crate) v11: i32,
    pub(crate) extra: u32,
    pub(crate) t: Transform,
    pub(crate) tb: BoundingBox,
}

/// Key of a parked model: the occupant's address and its model id triple.
type PortParkedKey = (usize, (u32, u32, u32));
/// Key of a kept shadow: the occupant's address, zoom and rotation.
type PortShadowKey = (usize, i32, i32);

/// Exists only in Avenue (B0444), live play only: a per-occupant cache of models and shadows across zoom
/// and rotation changes. Rebuilding on a change is costly: every model instance of an occupant that changes
/// models is rebuilt (frame built, textures bound) and every shadow is re-extracted from its mesh. A zoom
/// commit on a dense screen spent 141-291 ms there, 65% of the tick (measured). Instead, instances dropped
/// on a zoom or rotation change are parked under (occupant, resource key) and handed back to the same
/// occupant when it asks for the same resource again, restored to their pristine state. The rest of
/// `AddModel` and `AddModels` (transform, owner, properties, lot state, highlight, visibility, placeable
/// masks) runs as for a fresh instance. A shadow's mesh-derived inputs are kept per (occupant, zoom,
/// rotation); its transform, boxes and shadow additions are redone.
/// A reuse is taken only when the occupant is the same live object (a weak reference, never a reused
/// address), the resource is the very object currently returned for it, nobody else holds the instance
/// (strong count 1), and its mesh count matches the snapshot. Anything else is a miss and a fresh build.
/// The cache is dropped on city close, the day/night flip, low-memory unload and a new city, and is
/// bounded by [`PORT_OCCUPANT_CACHE_MAX`]. It is off in deterministic mode and whenever the loader's
/// cross-zoom memo is off (the constructor's default, and the tests' default).
#[derive(Default)]
pub struct PortOccupantModelCache {
    fresh: PortMap<usize, PortFresh>,
    parked: PortMap<PortParkedKey, Vec<PortParked>>,
    parked_len: usize,
    parked_order: std::collections::VecDeque<(PortParkedKey, u64)>,
    shadows: PortMap<PortShadowKey, PortShadowEntry>,
    shadow_order: std::collections::VecDeque<(PortShadowKey, u64)>,
    stamp: u64,
    /// Instances given back and shadows replayed (diagnostics and tests).
    pub model_hits: u64,
    pub shadow_hits: u64,
}

/// Exists only in Avenue (B0444): the cache maps are keyed by object addresses and small integers
/// and are looked up 100k+ times per zoom; `SipHash`'s flood resistance buys nothing here. An
/// Fx-style multiply-rotate hasher (as rustc's `FxHasher`, written here to add no dependency).
/// Nothing iterates these maps in an order that matters (only `get`/`remove`/`retain`).
#[derive(Default, Clone, Copy)]
struct PortFxHasher(u64);

impl std::hash::Hasher for PortFxHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }
    fn write_u8(&mut self, i: u8) {
        self.write_u64(u64::from(i));
    }
    fn write_u32(&mut self, i: u32) {
        self.write_u64(u64::from(i));
    }
    fn write_i32(&mut self, i: i32) {
        self.write_u64(u64::from(i.cast_unsigned()));
    }
    fn write_usize(&mut self, i: usize) {
        self.write_u64(i as u64);
    }
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

type PortMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<PortFxHasher>>;

fn occ_addr(occ: &Rc<dyn OccupantInterface>) -> usize {
    Rc::as_ptr(occ).cast::<()>() as usize
}

fn inst_addr(inst: &Rc<dyn ModelInstanceInterface>) -> usize {
    Rc::as_ptr(inst).cast::<()>() as usize
}

fn weak_is<T: ?Sized>(w: &std::rc::Weak<T>, rc: &Rc<T>) -> bool {
    w.upgrade().is_some_and(|x| std::ptr::addr_eq(Rc::as_ptr(&x), Rc::as_ptr(rc)))
}

impl PortOccupantModelCache {
    /// Drops everything (the instances and texture bindings it held are released here).
    pub fn clear(&mut self) {
        *self = Self { model_hits: self.model_hits, shadow_hits: self.shadow_hits, ..Self::default() };
    }

    pub fn parked_len(&self) -> usize {
        self.parked_len
    }

    pub fn shadow_len(&self) -> usize {
        self.shadows.len()
    }

    fn next_stamp(&mut self) -> u64 {
        self.stamp += 1;
        self.stamp
    }

    /// Remembers a fresh instance of `res` (key `key`) right after `GetModelInstance`.
    pub(crate) fn note_fresh(
        &mut self,
        inst: &Rc<dyn ModelInstanceInterface>,
        res: &Rc<dyn ResModelInterface>,
        key: (u32, u32, u32),
    ) {
        let Some(p) = PortPristine::capture(&**inst) else { return };
        if self.fresh.len() >= PORT_OCCUPANT_CACHE_MAX {
            // order-free: retain by a per-entry predicate; which entries stay does not depend on the visit order.
            self.fresh.retain(|_, f| f.inst.strong_count() != 0);
            if self.fresh.len() >= PORT_OCCUPANT_CACHE_MAX {
                self.fresh.clear();
            }
        }
        let fresh = PortFresh { inst: Rc::downgrade(inst), res: Rc::downgrade(res), key, pristine: Rc::new(p) };
        self.fresh.insert(inst_addr(inst), fresh);
    }

    /// Parks the instances of `occ` the cache knows (before `RemoveAll` detaches them).
    pub(crate) fn park(&mut self, occ: &Rc<dyn OccupantInterface>, models: &[Option<Rc<dyn ModelInstanceInterface>>]) {
        for m in models.iter().flatten() {
            let Some(f) = self.fresh.remove(&inst_addr(m)) else { continue };
            if !weak_is(&f.inst, m) {
                continue;
            }
            let k = (occ_addr(occ), f.key);
            let stamp = self.next_stamp();
            let parked =
                PortParked { occ: Rc::downgrade(occ), res: f.res, inst: m.clone(), pristine: f.pristine, stamp };
            self.parked.entry(k).or_default().push(parked);
            self.parked_len += 1;
            self.parked_order.push_back((k, stamp));
        }
        while self.parked_len > PORT_OCCUPANT_CACHE_MAX {
            let Some((k, stamp)) = self.parked_order.pop_front() else { break };
            if let Some(v) = self.parked.get_mut(&k)
                && let Some(i) = v.iter().position(|p| p.stamp == stamp)
            {
                v.swap_remove(i);
                self.parked_len -= 1;
                if v.is_empty() {
                    self.parked.remove(&k);
                }
            }
        }
        if self.parked_order.len() > 2 * PORT_OCCUPANT_CACHE_MAX {
            let live = &self.parked;
            self.parked_order.retain(|(k, s)| live.get(k).is_some_and(|v| v.iter().any(|p| p.stamp == *s)));
        }
    }

    /// A parked instance of `occ` for `res` (key `key`), restored to its pristine state and known
    /// again as fresh; `None` = build a new one.
    pub(crate) fn take(
        &mut self,
        occ: &Rc<dyn OccupantInterface>,
        res: &Rc<dyn ResModelInterface>,
        key: (u32, u32, u32),
    ) -> Option<Rc<dyn ModelInstanceInterface>> {
        let k = (occ_addr(occ), key);
        let v = self.parked.get_mut(&k)?;
        let mut found = None;
        while let Some(p) = v.pop() {
            self.parked_len -= 1;
            let same_res = weak_is(&p.res, res)
                && p.inst.get_res_model().is_some_and(|r| std::ptr::addr_eq(Rc::as_ptr(&r), Rc::as_ptr(res)));
            if weak_is(&p.occ, occ) && same_res && Rc::strong_count(&p.inst) == 1 && p.pristine.restore(&p.inst) {
                found = Some(p);
                break;
            }
        }
        if v.is_empty() {
            self.parked.remove(&k);
        }
        let p = found?;
        self.model_hits += 1;
        let fresh = PortFresh { inst: Rc::downgrade(&p.inst), res: p.res, key, pristine: p.pristine };
        self.fresh.insert(inst_addr(&p.inst), fresh);
        Some(p.inst)
    }

    /// The shadow source kept for `occ` at `sig`'s zoom and rotation, if every input matches.
    // The outer `Option` is the hit/miss answer, the inner one is a recorded "no shadow" source.
    #[allow(clippy::option_option)]
    pub(crate) fn shadow(
        &mut self,
        occ: &Rc<dyn OccupantInterface>,
        sig: &PortShadowSig,
    ) -> Option<Option<PortShadowSource>> {
        let k = (occ_addr(occ), sig.0, sig.1);
        let e = self.shadows.get(&k)?;
        if !weak_is(&e.occ, occ) || e.sig != *sig {
            self.shadows.remove(&k);
            return None;
        }
        self.shadow_hits += 1;
        Some(e.source.clone())
    }

    pub(crate) fn put_shadow(
        &mut self,
        occ: &Rc<dyn OccupantInterface>,
        sig: PortShadowSig,
        source: Option<PortShadowSource>,
    ) {
        let k = (occ_addr(occ), sig.0, sig.1);
        let stamp = self.next_stamp();
        self.shadows.insert(k, PortShadowEntry { occ: Rc::downgrade(occ), sig, source, stamp, xform: None });
        self.shadow_order.push_back((k, stamp));
        while self.shadows.len() > PORT_OCCUPANT_CACHE_MAX {
            let Some((k, s)) = self.shadow_order.pop_front() else { break };
            if self.shadows.get(&k).is_some_and(|e| e.stamp == s) {
                self.shadows.remove(&k);
            }
        }
        if self.shadow_order.len() > 2 * PORT_OCCUPANT_CACHE_MAX {
            let live = &self.shadows;
            self.shadow_order.retain(|(k, s)| live.get(k).is_some_and(|e| e.stamp == *s));
        }
    }

    /// The transform memo of the shadow entry of `occ` at (`zoom`, `rotation`) if it was built
    /// from the same inputs (`pos` bits, `flag`, `v11`, `extra`).
    pub(crate) fn shadow_xform(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rotation: i32,
        pos: [u32; 3],
        is_stationary: bool,
        flag_value: i32,
        extra: u32,
    ) -> Option<(Transform, BoundingBox)> {
        let e = self.shadows.get(&(occ_addr(occ), zoom, rotation))?;
        let x = e.xform.as_ref()?;
        (weak_is(&e.occ, occ) && x.pos == pos && x.flag == is_stationary && x.v11 == flag_value && x.extra == extra)
            .then(|| (x.t.clone(), x.tb))
    }

    /// Keeps `x` on the shadow entry of `occ` at (`zoom`, `rotation`), if there is one.
    pub(crate) fn put_shadow_xform(
        &mut self,
        occ: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rotation: i32,
        x: PortShadowXform,
    ) {
        if let Some(e) = self.shadows.get_mut(&(occ_addr(occ), zoom, rotation))
            && weak_is(&e.occ, occ)
        {
            e.xform = Some(x);
        }
    }
}

state_accessors! { ModelMaker => st, ModelMakerState {
    initialized: u8 => set_initialized,
    registered_post_city_init: u8 => set_registered_post_city_init,
    read_flag: u8 => set_read_flag,
    rotation: i32 => set_rotation,
    terrain_width: i32 => set_terrain_width,
    terrain_height: i32 => set_terrain_height,
    rect48: GridRect<i32> => set_rect48,
    value_58: u32 => set_value_58,
    suppress_terrain_hiding: u8 => set_suppress_terrain_hiding,
    load_radius: [i32; 5] => set_load_radius,
    rect_cc: GridRect<i32> => set_rect_cc,
    focus_x: i32 => set_focus_x,
    focus_z: i32 => set_focus_z,
    loading_started: u8 => set_loading_started,
    last_focus: u64 => set_last_focus,
    zoom_mask: i32 => set_zoom_mask,
    rotation_mask: i32 => set_rotation_mask,
    use_background_loader: u8 => set_use_background_loader,
    ignore_missing_model_bugs: u8 => set_ignore_missing_model_bugs,
    scrolling: u8 => set_scrolling,
    tint: [f32; 3] => set_tint,
    defer_count: i32 => set_defer_count,
    camera_angle_a: f32 => set_camera_angle_a,
    view_yaw: f32 => set_view_yaw,
    camera_angle_b: f32 => set_camera_angle_b,
    camera_angle_c: f32 => set_camera_angle_c,
    old_zoom: i32 => set_old_zoom,
    old_rotation: i32 => set_old_rotation,
    new_rotation: i32 => set_new_rotation,
    port_night: Option<bool> => set_port_night,
} }

/// The model maker object, holding the state of the occupant models.
/// The plain-data core of [`ModelMaker`]: owned values only, no interior mutability, so it is `Send + Sync`.
#[derive(Clone, Debug)]
pub struct ModelMakerState {
    pub initialized: u8,
    pub registered_post_city_init: u8,
    /// Set to 1 by the read routine.
    pub read_flag: u8,
    pub rotation: i32,
    /// Terrain width in cells, set after city init.
    pub terrain_width: i32,
    /// Height of the terrain, in cells.
    pub terrain_height: i32,
    /// A rectangle of integers (`GridRect`<i32>), used when writing and reading the model maker and
    /// by the occupant lot condition query.
    pub rect48: GridRect<i32>,
    pub value_58: u32,
    pub suppress_terrain_hiding: u8,
    /// Load radius for each of the five zooms (256 in the constructor; set by the load-radius
    /// calculation around the visible area).
    pub load_radius: [i32; 5],
    /// An `GridRect<i32>` for the area of loaded models (`UnloadUnnecessaryModels`).
    pub rect_cc: GridRect<i32>,
    pub focus_x: i32,
    pub focus_z: i32,
    pub loading_started: u8,
    pub last_focus: u64,
    /// The zoom mask (0x1f in the ctor).
    pub zoom_mask: i32,
    /// The rotation mask (15 in the ctor).
    pub rotation_mask: i32,
    pub use_background_loader: u8,
    pub ignore_missing_model_bugs: u8,
    pub scrolling: u8,
    /// The tint color as three floats, used by `DoLightingChanged` and `RebuildDynamicTexture`.
    pub tint: [f32; 3],
    pub defer_count: i32,
    pub camera_angle_a: f32,
    pub view_yaw: f32,
    pub camera_angle_b: f32,
    pub camera_angle_c: f32,
    /// The earlier zoom (-1 when the constructor does not set it).
    pub old_zoom: i32,
    /// The earlier rotation (-1 when the constructor does not set it).
    pub old_rotation: i32,
    /// The later rotation (-1 when the constructor does not set it).
    pub new_rotation: i32,
    /// This exists only in Avenue: the day/night mode `DoLightingChanged` saw last while the memo
    /// is cross-zoom (`None` before the first change); a flip drops the memo.
    pub port_night: Option<bool>,
}

pub struct ModelMaker {
    /// Weak handle to this object's own `Rc`, passed to the background loader on init; set by [`ModelMaker::new_rc`].
    pub me: RefCell<std::rc::Weak<ModelMaker>>,
    /// The resource manager handle, held as the persist resource manager interface.
    pub rm: RefCell<Option<Rc<dyn persist::iface::PersistResourceManagerInterface>>>,
    /// The 3D renderer taken from the 3D view during init.
    pub renderer: RefCell<Option<Rc<dyn Render3DInterface>>>,
    /// The renderer's view utilities, fetched during init.
    pub view_utilities: RefCell<Option<Rc<dyn ViewUtilitiesInterface>>>,
    /// The animation tick manager, taken during init. Shutdown releases it right after the
    /// background loader.
    pub animation_tick_manager: RefCell<Option<Rc<dyn AnimationTickManagerInterface>>>,
    /// The animation coordinator. Shutdown shuts it down and releases it.
    pub animation_coordinator: RefCell<Option<Rc<crate::animation_coordinator::AnimationCoordinator>>>,
    pub zoom: AtomicI32Field,
    /// Flag read by message handling and view-filter changes. Only the constructor initialises it, to zero.
    pub flag_5c: AtomicU8Field,
    pub pending_zoom: AtomicI32Field,
    /// Written by the message handler when it receives message 0xa6b79601. The constructor zeroes
    /// it together with the next field.
    pub pending_rotation: AtomicI32Field,
    /// The view filter information of the 3D view, taken during init.
    pub view_filter_info: RefCell<Option<Rc<ViewFilterInformation>>>,
    /// The message target face that init registers with the message service: the port is not the
    /// COM object, so the owner here wires in the target that forwards to the message handler.
    pub target: RefCell<Option<TargetRef>>,
    /// The occupant manager.
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    /// Filter of the occupant types that have models, created when the occupant filters are set up.
    pub model_types_filter: RefCell<Option<Rc<OccupantTypesFilterHashed>>>,
    /// The second type filter.
    pub shadow_types_filter: RefCell<Option<Rc<OccupantTypesFilterHashed>>>,
    pub zoom_rotation_filter: RefCell<Option<Rc<ZoomRotationModelChangeOccupantFilter>>>,
    /// The lot manager.
    pub lot_manager: RefCell<Option<Rc<dyn LotManager>>>,
    /// The building development simulator's object (interface ID 0x4818e5d2 in the read routine).
    pub lot_developer: RefCell<Option<Rc<dyn Object>>>,
    /// The terrain.
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// The background model loader.
    pub background_loader: RefCell<Option<BackgroundLoader>>,
    pub tutorial_restart: AtomicU8Field,
    /// Five texture bindings, released back to front in the destructor.
    pub textures: RefCell<[Option<Rc<TextureBindingRef>>; 5]>,
    /// A list of deferred occupant operations.
    pub deferred: RefCell<Vec<DeferredOccupantOperation>>,
    /// The later zoom (-1 when the constructor does not set it).
    pub new_zoom: AtomicI32Field,
    /// This exists only in Avenue: the background loader's `GetResource` memo, which `AddModel` reads
    /// while the loader builds models (see [`crate::model_background_loader::PortResourceMemo`]). The
    /// loader's `Init` takes it and turns it on outside the deterministic mode.
    pub port_res_memo: Rc<crate::model_background_loader::PortResourceMemo>,
    /// This exists only in Avenue: the per-occupant model and shadow cache of zoom and rotation
    /// changes (see [`PortOccupantModelCache`]); empty and unused outside live play.
    pub port_occupant_cache: RefCell<PortOccupantModelCache>,
    pub needs_unload: AtomicU8Field,
    /// All plain data of the model maker behind one cell. It is only read and written through the generated accessors, so no borrow outlives one statement.
    st: RefCell<ModelMakerState>,
}

impl Default for ModelMaker {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ModelMaker {
    /// Drops the texture-binding vector, then releases each non-null texture binding, from the last one down to the first.
    fn drop(&mut self) {
        self.deferred.get_mut().clear();
        let t = self.textures.get_mut();
        for i in (0..5).rev() {
            t[i] = None;
        }
    }
}

impl ModelMaker {
    /// Creates a model maker with all fields zero, except: one 64-bit field starts at -1, one flag is 1, four trailing ints start at -1, the five radii are 256, a mask is 0x1f (bits 0 to 4 set), and a counter is 15.
    pub fn new() -> Self {
        let mut mask = 0i32;
        for i in 0..5 {
            mask |= 1 << i;
        }
        let zero = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        Self {
            rm: RefCell::new(None),
            renderer: RefCell::new(None),
            view_utilities: RefCell::new(None),
            animation_tick_manager: RefCell::new(None),
            animation_coordinator: RefCell::new(None),
            zoom: AtomicI32Field::new(-1),
            flag_5c: AtomicU8Field::new(0),
            pending_zoom: AtomicI32Field::new(0),
            pending_rotation: AtomicI32Field::new(0),
            view_filter_info: RefCell::new(None),
            target: RefCell::new(None),
            occupant_manager: RefCell::new(None),
            model_types_filter: RefCell::new(None),
            shadow_types_filter: RefCell::new(None),
            zoom_rotation_filter: RefCell::new(None),
            lot_manager: RefCell::new(None),
            lot_developer: RefCell::new(None),
            terrain: RefCell::new(None),
            background_loader: RefCell::new(None),
            tutorial_restart: AtomicU8Field::new(0),
            textures: RefCell::new([None, None, None, None, None]),
            deferred: RefCell::new(Vec::new()),
            new_zoom: AtomicI32Field::new(-1),
            me: RefCell::new(std::rc::Weak::new()),
            port_res_memo: Rc::default(),
            port_occupant_cache: RefCell::new(PortOccupantModelCache::default()),
            needs_unload: AtomicU8Field::new(0),
            st: RefCell::new(ModelMakerState {
                initialized: 0,
                registered_post_city_init: 0,
                read_flag: 0,
                rotation: -1,
                terrain_width: 0,
                terrain_height: 0,
                rect48: zero,
                value_58: 0,
                suppress_terrain_hiding: 0,
                load_radius: [256; 5],
                rect_cc: zero,
                focus_x: 0,
                focus_z: 0,
                loading_started: 0,
                last_focus: 0,
                zoom_mask: mask,
                rotation_mask: 15,
                use_background_loader: 1,
                ignore_missing_model_bugs: 0,
                scrolling: 0,
                tint: [0.0; 3],
                defer_count: 0,
                camera_angle_a: 0.0,
                view_yaw: 0.0,
                camera_angle_b: 0.0,
                camera_angle_c: 0.0,
                old_zoom: -1,
                old_rotation: -1,
                new_rotation: -1,
                port_night: None,
            }),
        }
    }

    /// This exists only in Avenue: the cross-zoom memo (see
    /// [`crate::model_background_loader::PortResourceMemo`]) starts over when day turns to night or
    /// back. Its resources are immutable and the night models have keys of their own, so this is
    /// only a safety margin: nothing built under the other lighting mode outlives the switch.
    pub fn port_note_lighting_mode(&self, night: bool) {
        let was = self.port_night();
        self.set_port_night(Some(night));
        if was.is_some_and(|was| was != night) {
            self.port_res_memo.clear();
            self.port_clear_occupant_cache();
            self.port_forget_built_cells();
        }
    }

    /// This exists only in Avenue: the background loader forgets the cells it built (see
    /// [`ModelBackgroundLoader::port_forget_built_cells`]), so the next load builds them again.
    fn port_forget_built_cells(&self) {
        if let Some(l) = self.background_loader.borrow().as_ref()
            && let Ok(mut l) = l.try_borrow_mut()
        {
            l.port_forget_built_cells();
        }
    }

    /// This exists only in Avenue: the per-occupant cache is on in live play only: never in the
    /// deterministic mode, and only while the loader's cross-zoom memo is (the loader's `Init` in
    /// the game).
    pub fn port_occupant_cache_on(&self) -> bool {
        !framework::clock::deterministic() && self.port_res_memo.persistent()
    }

    /// This exists only in Avenue: drops the per-occupant model and shadow cache (city close,
    /// `Shutdown`, day/night flip, low memory, a new city).
    pub fn port_clear_occupant_cache(&self) {
        // Taken out first: the instances are released with no borrow held.
        let old = std::mem::take(&mut *self.port_occupant_cache.borrow_mut());
        {
            let mut cache = self.port_occupant_cache.borrow_mut();
            cache.model_hits = old.model_hits;
            cache.shadow_hits = old.shadow_hits;
        }
        drop(old);
    }

    /// This exists only in Avenue: parks the models of `occ` the cache built (before a `RemoveAll`
    /// of a zoom or rotation change), so the occupant gets them back when it returns to that
    /// zoom/rotation.
    pub(crate) fn port_park_models(&self, occ: &Rc<dyn OccupantInterface>, po: &Rc<dyn PlaceableObject3DInterface>) {
        if !self.port_occupant_cache_on() {
            return;
        }
        let count = po.get_model_count().cast_unsigned();
        if count == 0 {
            return;
        }
        let mut models: Vec<Option<Rc<dyn ModelInstanceInterface>>> = vec![None; count as usize];
        let mut n = count;
        po.get_models(&mut models, &mut n);
        models.truncate(n as usize);
        self.port_occupant_cache.borrow_mut().park(occ, &models);
    }

    /// [`Self::new`] in an `Rc`, with `me` pointing to it. The message target face (found by an
    /// interface lookup) goes in `target`, weak so the model maker does not own itself.
    pub fn new_rc() -> Rc<Self> {
        let m = Rc::new(Self::new());
        *m.me.borrow_mut() = Rc::downgrade(&m);
        let t: framework::message2::TargetRef = Rc::new(ModelMakerTarget(Rc::downgrade(&m)));
        *m.target.borrow_mut() = Some(t);
        m
    }

    /// Returns the COM class ID of this type.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_MODEL_MAKER
    }

    /// Clears the state field after a zoom-level load completes. The zoom argument is not used.
    pub fn load_for_zoom_level_completed(&self, _zoom: i32) {
        self.set_loading_started(0);
    }

    /// Creates the occupant filters that are missing, each held by reference: the model filter with its eleven types, the shadow filter with its five types, and the zoom-and-rotation model-change filter.
    pub fn create_occupant_filters(&self) {
        if self.model_types_filter.borrow().is_none() {
            let f = OccupantTypesFilterHashed::default().into_rc();
            for t in MODEL_FILTER_TYPES {
                f.add_occupant_type(t);
            }
            *self.model_types_filter.borrow_mut() = Some(f);
        }
        if self.shadow_types_filter.borrow().is_none() {
            let f = OccupantTypesFilterHashed::default().into_rc();
            for t in SHADOW_FILTER_TYPES {
                f.add_occupant_type(t);
            }
            *self.shadow_types_filter.borrow_mut() = Some(f);
        }
        if self.zoom_rotation_filter.borrow().is_some() {
            return;
        }
        let f = ZoomRotationModelChangeOccupantFilter::new();
        *self.zoom_rotation_filter.borrow_mut() = Some(f);
    }

    /// The load radius around the visible area is derived from system memory. The framework has no memory query yet, so this stays `todo!`; [`determine_load_radius_with`] takes the memory value instead.
    pub fn determine_load_radius_around_visible_area(&self) {
        let mem = system_memory().map(|(total, _)| total);
        self.determine_load_radius_with(mem);
    }

    /// Body of `determine_load_radius_around_visible_area`. `memory` is the system memory in MB; `None` means the query failed and nothing changes. For each zoom, `r = increment[i] * MB` in single precision, rounded as follows: `t = r - 0.5 + 12582912`, where the bits of `t` minus `0x4b400000` give `n`; the result is `n + 1` when `(float)(n + 1) == r`, otherwise `n`. The radius is the larger of that and `min_load_radius[i]`.
    pub fn determine_load_radius_with(&self, memory: Option<u32>) {
        let Some(mb) = memory else { return };
        let mb_f = mb.to_f32_lossy();
        let mut radius = self.load_radius();
        for i in 0..5 {
            let scaled = K_RADIUS_INCREMENT_PER_MEGABYTE[i] * mb_f;
            let bits = ((scaled + -0.5f32) + 12_582_912.0f32).to_bits().cast_signed();
            let lower = bits.wrapping_sub(1_262_485_504);
            let upper = bits.wrapping_sub(1_262_485_503);
            let upper_f = upper.to_f32_lossy();
            let rounded = if scaled == upper_f { upper } else { lower };
            let min_radius = K_MIN_LOAD_RADIUS[i];
            radius[i] = if rounded < min_radius { min_radius } else { rounded };
        }
        self.set_load_radius(radius);
    }

    /// Writes the state to the stream: version 2 as a u16, the renderer, four ints, the rectangle, one more int, the four serializable sub-objects, four floats and four ints. Returns whether the stream has no error.
    pub fn write(&self, s: &dyn OStream) -> bool {
        let su = s;
        s.set_uint16(2);
        use ::av_lib::load_save::write_serializable_rc as ser;
        ser(su, self.renderer.borrow().as_ref());
        s.set_sint32(self.zoom.get());
        s.set_sint32(self.rotation());
        s.set_sint32(self.terrain_width());
        s.set_sint32(self.terrain_height());
        ::av_automata::operator::write_rect_i32(s, &self.rect48());
        s.set_uint32(self.value_58());
        ser(su, self.occupant_manager.borrow().as_ref());
        ser(su, self.lot_manager.borrow().as_ref());
        ser(su, self.lot_developer.borrow().as_ref());
        ser(su, self.terrain.borrow().as_ref());
        s.set_float32(self.camera_angle_a());
        s.set_float32(self.view_yaw());
        s.set_float32(self.camera_angle_b());
        s.set_float32(self.camera_angle_c());
        s.set_sint32(self.old_zoom());
        s.set_sint32(self.old_rotation());
        s.set_sint32(self.new_zoom.get());
        s.set_sint32(self.new_rotation());
        !s.get_error()
    }

    /// Reads the state from the stream. Sets a flag to 1 first, then returns false if the version is not 2. Otherwise it mirrors [`ModelMaker::write`]: it reads the serializable sub-objects by their five IIDs without taking extra references. Returns whether the stream has no error.
    pub fn read(&self, s: &dyn IStream) -> bool {
        use ::av_lib::load_save::{read_serializable, read_serializable_as};
        self.set_read_flag(1);
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version != 2 {
            return false;
        }
        *self.renderer.borrow_mut() = read_serializable(s, false).ok().flatten();
        let gi = |mut v: i32| {
            s.get_sint32(&mut v);
            v
        };
        self.zoom.set(gi(self.zoom.get()));
        self.set_rotation(gi(self.rotation()));
        self.set_terrain_width(gi(self.terrain_width()));
        self.set_terrain_height(gi(self.terrain_height()));
        let mut r = self.rect48();
        s.get_sint32(&mut r.x1);
        s.get_sint32(&mut r.y1);
        s.get_sint32(&mut r.x2);
        s.get_sint32(&mut r.y2);
        self.set_rect48(r);
        let mut v = self.value_58();
        s.get_uint32(&mut v);
        self.set_value_58(v);
        *self.occupant_manager.borrow_mut() = read_serializable(s, false).ok().flatten();
        *self.lot_manager.borrow_mut() = read_serializable(s, false).ok().flatten();
        // The lot developer is held untyped, so it is asked under its own id.
        *self.lot_developer.borrow_mut() = read_serializable_as(s, LOT_DEVELOPER_SERIAL_ID, false).ok().flatten();
        *self.terrain.borrow_mut() = read_serializable(s, false).ok().flatten();
        let gf = |mut v: f32| {
            s.get_float32(&mut v);
            v
        };
        self.set_camera_angle_a(gf(self.camera_angle_a()));
        self.set_view_yaw(gf(self.view_yaw()));
        self.set_camera_angle_b(gf(self.camera_angle_b()));
        self.set_camera_angle_c(gf(self.camera_angle_c()));
        self.set_old_zoom(gi(self.old_zoom()));
        self.set_old_rotation(gi(self.old_rotation()));
        self.new_zoom.set(gi(self.new_zoom.get()));
        self.set_new_rotation(gi(self.new_rotation()));
        !s.get_error()
    }

    /// Updates the display for a building's completion. Without a placeable object, nothing happens. Overlays are visible when the percentage is at least 1. For each model, when the percentage is below 1, the transform moves it down by the unbuilt part: `y = (max.y - min.y) * (1 - pct) * -1.05 + y`. Bit 1 of the properties is set when the percentage is below 1 and cleared otherwise; when cleared, an inserted model gets `ChangeModel(m, 5)`. Inserted models are then moved with `MoveModel`.
    pub fn do_building_completion_changed(&self, building: &dyn BuildingOccupantInterface) {
        let occ = building.as_occupant();
        let Some(po) = occ.get_placeable_object() else { return };
        let count = po.get_model_count().cast_unsigned();
        let mut n = count;
        let pct = building.get_completion_percent().0;
        po.set_overlays_visible(pct >= 1.0);
        if n == 0 {
            return;
        }
        let mut models: Vec<Option<Rc<dyn ModelInstanceInterface>>> = vec![None; count as usize];
        po.get_models(&mut models, &mut n);
        let mut pos = [0.0f32; 3];
        occ.get_position(&mut pos);
        if n == 0 {
            return;
        }
        let unbuilt = 1.0f32 - pct;
        let renderer = self.renderer.borrow().clone();
        let mut i = 0usize;
        loop {
            if let Some(m) = models.get(i).cloned().flatten() {
                let mut bb =
                    BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } };
                m.get_world_bounds(&mut bb);
                let y = if pct < 1.0 { (bb.max.y - bb.min.y) * unbuilt * -1.05f32 + pos[1] } else { pos[1] };
                let mut t = identity_transform();
                m.get_transform(&mut t);
                t.trans_scale[0] = pos[0];
                t.trans_scale[1] = y;
                t.trans_scale[2] = pos[2];
                t.flags |= 1;
                t.generation = t.generation.wrapping_add(1);
                m.set_transform(&t);
                let props = m.get_properties();
                let toggle = if pct < 1.0 { props & 1 == 0 } else { props & 1 != 0 };
                if toggle {
                    m.set_properties(if pct < 1.0 { props | 1 } else { props & !1 });
                    if let Some(r) = renderer.as_ref()
                        && r.is_model_inserted(Some(&m))
                    {
                        r.change_model(Some(&m), 5);
                    }
                }
                if let Some(r) = renderer.as_ref()
                    && r.is_model_inserted(Some(&m))
                {
                    r.move_model(Some(&m));
                }
            }
            i += 1;
            if n <= i.trunc::<u32>() {
                break;
            }
        }
    }

    /// Unloads models that are no longer needed. This needs a system memory query the framework does not have, so it stays `todo!`; the work is in [`unload_unnecessary_models_with`].
    pub fn unload_unnecessary_models(&self) {
        let mem = if self.needs_unload.get() == 0 { None } else { system_memory().map(|(_, free)| free) };
        self.unload_unnecessary_models_with(mem, || {
            let rm = self.rm.borrow().clone().expect("+0x18 spRM");
            ::av_res::exemplar_cache::rm_slots(rm).force_garbage_collection();
        });
    }

    /// Body of `unload_unnecessary_models`. `memory` is the system memory in MB; `None` means the query failed and nothing changes.
    /// Only runs when the unload flag is on. With more than 32 MB the flag is cleared and nothing else happens. Otherwise the flag is cleared and the four strips of the map outside the stored area (above, below, left, right) are swept, calling `RemoveAll` on whatever was created for another zoom or rotation. At the end, if there is a resource manager, `rm_purge` runs (its garbage collection).
    pub fn unload_unnecessary_models_with(&self, memory: Option<u32>, rm_purge: impl FnOnce()) {
        if self.needs_unload.get() == 0 {
            return;
        }
        if matches!(memory, Some(m) if m > 32) {
            self.needs_unload.set(0);
            return;
        }
        self.needs_unload.set(0);
        // This exists only in Avenue: low on memory, the cross-zoom memo lets go of its models so
        // the manager's purge below can free them (empty, so a no-op, in the deterministic mode).
        self.port_res_memo.clear();
        self.port_clear_occupant_cache();
        self.port_forget_built_cells();
        let cc = self.rect_cc();
        let w = self.terrain_width().wrapping_sub(1);
        let regions = [
            (0, 0, w, cc.y1.wrapping_sub(1)),
            (0, cc.y2.wrapping_add(1), w, self.terrain_height().wrapping_sub(1)),
            (0, cc.y1, cc.x1.wrapping_sub(1), cc.y2),
            (cc.x2.wrapping_add(1), cc.y1, w, cc.y2),
        ];
        let filter: Option<Rc<dyn OccupantFilterInterface>> =
            self.model_types_filter.borrow().clone().map(|f| f as Rc<dyn OccupantFilterInterface>);
        let om = self.occupant_manager.borrow().clone();
        for (x1, y1, x2, y2) in regions {
            if x1 <= x2 && y1 <= y2 {
                let a = [x1, y1];
                let b = [x2, y2];
                let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
                if let Some(om) = om.as_ref() {
                    om.get_occupants_by_standard_city_cells_filter(
                        &mut list,
                        Some(&a),
                        Some(&b),
                        filter.as_ref(),
                        u32::MAX,
                    );
                }
                for occ in &list {
                    if let Some(po) = occ.get_placeable_object()
                        && po.get_model_count() != 0
                    {
                        if po.get_zoom_levels_created_for() == self.zoom_mask() {
                            if po.get_rotations_created_for() != self.rotation_mask() {
                                po.remove_all();
                            }
                        } else {
                            po.remove_all();
                        }
                    }
                }
            }
        }
        if self.rm.borrow().is_some() {
            rm_purge();
        }
    }

    /// Changes the models of an occupant. With `flags` 0 it still calls `GetType`, ignoring the result. Without a placeable object it returns false. Otherwise it calls `ChangeModel` with `kind` or 3 on each inserted model in the renderer, and returns true.
    pub fn change_models(&self, occ: &Rc<dyn OccupantInterface>, flags: u32, kind: i32) -> bool {
        if flags == 0 {
            let _ = occ.get_type();
        }
        let Some(po) = occ.get_placeable_object() else { return false };
        let count = po.get_model_count().cast_unsigned();
        let mut n = count;
        if count != 0 {
            let mut models: Vec<Option<Rc<dyn ModelInstanceInterface>>> = vec![None; count as usize];
            po.get_models(&mut models, &mut n);
            if n != 0 {
                let r = self.renderer.borrow().clone();
                let mut i = 0usize;
                loop {
                    let m = models.get(i).and_then(|m| m.as_ref());
                    if let Some(r) = r.as_ref()
                        && r.is_model_inserted(m)
                    {
                        r.change_model(m, if kind != 0 { kind } else { 3 });
                    }
                    i += 1;
                    if n <= i.trunc::<u32>() {
                        break;
                    }
                }
            }
        }
        true
    }

    /// Removes models that do not fit the current rotation. It takes all occupants in the model filter (all cells, no mask). Any occupant that has models but was not created for this rotation (its rotation bit is not set) has all its models removed.
    pub fn remove_models_inappropriate_for_rotation(&self, rotation: i32) {
        let bit = 1i32.wrapping_shl(rotation.cast_unsigned());
        let filter: Option<Rc<dyn OccupantFilterInterface>> =
            self.model_types_filter.borrow().clone().map(|f| f as Rc<dyn OccupantFilterInterface>);
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if let Some(om) = self.occupant_manager.borrow().clone() {
            om.get_occupants_by_occupant_manager_cells_filter(&mut list, None, None, filter.as_ref(), u32::MAX);
        }
        for occ in &list {
            if let Some(po) = occ.get_placeable_object()
                && po.get_model_count() != 0
                && po.get_rotations_created_for() & bit == 0
            {
                // This exists only in Avenue: live play keeps them for the next visit (no-op
                // otherwise).
                self.port_park_models(occ, &po);
                po.remove_all();
            }
        }
    }

    /// Finds the lot condition at an occupant's position. It takes the cell for the position's x and z. If the cell is inside the valid area and has a lot, it writes the lot's condition and returns true. Otherwise it writes 0 and returns false.
    pub fn get_occupant_lot_condition(&self, occ: &dyn OccupantInterface, out: &mut u32) -> bool {
        let mut p = [0.0f32; 3];
        occ.get_position(&mut p);
        let (mut x, mut z) = (0i32, 0i32);
        if let Some(city) = ctx().try_city() {
            city.position_to_cell(p[0], p[2], &mut x, &mut z);
        }
        let r = self.rect48();
        let (v, ok) = if r.x1 <= x && r.y1 <= z && r.x2 >= x && r.y2 >= z {
            match self.lot_manager.borrow().as_ref().and_then(|lm| lm.get_lot(x, z, false)) {
                None => (0, false),
                Some(lot) => (lot.get_condition().0, true),
            }
        } else {
            (0, false)
        };
        *out = v;
        ok
    }

    /// Queries the occupant for the lot base texture interface and loads its models without the flag. Returns true.
    pub fn load_lot_base_texture_models(
        &self,
        occ: &dyn OccupantInterface,
        _zoom: i32,
        _rotation: i32,
        _flags: u32,
    ) -> bool {
        if let Some(t) = occ.as_lot_base_texture_occupant() {
            t.load_models(false);
        }
        true
    }

    /// Creates a placeholder model instance via [`Self::create_place_holder_model_instance_with`], looking up the model resource of type 0x9ad0e7e3 in the resource manager. If found, the instance is taken from instance 0 without checking the return value, and the model is released.
    pub fn create_place_holder_model_instance(
        &self,
        occ: &dyn OccupantInterface,
        zoom: i32,
        rotation: i32,
        base_rotation: i32,
        use_rotation_only: bool,
    ) -> Option<Rc<dyn ModelInstanceInterface>> {
        self.create_place_holder_model_instance_with(occ, zoom, rotation, base_rotation, use_rotation_only, |key| {
            let rm = self.rm.borrow().clone().expect("+0x18 SL::spRM (Init)");
            let rm = ::av_res::exemplar_cache::rm_slots(rm);
            let model = rm.get_resource(key, IID_IS3_D_RES_MODEL)?.role::<dyn ResModelInterface>()?;
            let mut inst: Option<Rc<dyn ModelInstanceInterface>> = None;
            model.get_model_instance(0, &mut inst);
            inst
        })
    }

    /// Body of the placeholder creation: the larger side of the occupant's bounding cells selects the base instance (below 2: 0x2a0e0000; 2 to 4: `kBaseInstIDs[n]`; above 4: 0x2a0a0000). The model property instance is taken for that base, the zoom, and the rotation `(rot * 3 + (flag ? 0 : a5)) % 4`, with the key {0x5ad0e817, 0xbadb57f1, instance}. `get_instance` looks up the model of type 0x9ad0e7e3 by that key, takes instance 0 and releases the model.
    pub fn create_place_holder_model_instance_with(
        &self,
        occ: &dyn OccupantInterface,
        zoom: i32,
        rotation: i32,
        base_rotation: i32,
        use_rotation_only: bool,
        get_instance: impl FnOnce(&PersistResourceKey) -> Option<Rc<dyn ModelInstanceInterface>>,
    ) -> Option<Rc<dyn ModelInstanceInterface>> {
        let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        occ.get_bounding_city_cells(&mut r);
        let width = r.x2.wrapping_sub(r.x1);
        let height = r.y2.wrapping_sub(r.y1);
        let size = if width < height { height } else { width };
        let base = if size >= 2 {
            if size <= 4 { K_BASE_INST_IDS[size.wrap::<usize>()] } else { 0x2a0a_0000 }
        } else {
            0x2a0e_0000
        };
        let sel = (rotation.cast_unsigned())
            .wrapping_mul(3)
            .wrapping_add(if use_rotation_only { 0 } else { base_rotation.cast_unsigned() })
            .cast_signed();
        let inst = ::av_networks::model_maker_utility::get_model_property1_instance(base, zoom, sel.wrapping_rem(4));
        let key = PersistResourceKey { type_id: 0x5ad0_e817, group_id: 0xbadb_57f1, instance_id: inst };
        get_instance(&key)
    }
}

// ---------------------------------------------------------------------------------------------
// R8-O0-21: Init, DoOccupantMoved, DoOccupantHilighted, UpdateModelLoadRect, DoLightingChanged,
// DoTerrainHidingForOccupantCells, UpdateFocusOfBackgroundLoad, FindModelTransform.
// ---------------------------------------------------------------------------------------------

fn view3d() -> Option<Rc<dyn View3DWinInterface>> {
    ctx().try_view3d()
}
fn lighting_manager() -> Option<Rc<dyn LightingManagerInterface>> {
    ctx().try_lighting_manager()
}

/// `SL::spMS2` as MessageServer2Interface.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Returns the shared 3D renderer interface.
fn renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

use av_iface::get_property_value as prop_bool;

/// Computes sine and cosine with the x86 libm single-precision routine, matching its results bit for bit.
fn sincosf(a: f32) -> (f32, f32) {
    framework::x86_libm::sincosf(a)
}

/// `sqrtss`: the root of a negative gives x86's default NaN (0xffc00000).
fn sqrtss(x: f32) -> f32 {
    let r = x.sqrt();
    if r.is_nan() && !x.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
}

/// Rounds by the magic-number method: t = (bias + s) + 12582912.0f, r = bits(t) - 0x4b400000, a = bits(t) + adj. `a` is kept if `(float)a == s` (ordered comparison), otherwise `r`. With bias -0.5 and adj 0xb4c00001 this floors; with bias 0.5 and adj 0xb4bfffff it ceils.
fn magic_round(s: f32, bias: f32, adj: u32) -> i32 {
    let bits = ((bias + s) + 12_582_912.0f32).to_bits().cast_signed();
    let r = bits.wrapping_add(0xb4c0_0000u32.cast_signed());
    let a = bits.wrapping_add(adj.cast_signed());
    if a.to_f32_lossy() == s { a } else { r }
}

/// The origin for transforms: all zeros.
const F_ORIGIN: [f32; 3] = [0.0, 0.0, 0.0];

/// The view utilities as the model maker reads them: the [`ModelLoadView`] and the rotation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ModelMakerViewUtilities {
    pub load: ModelLoadView,
    /// The view's current rotation.
    pub rotation: i32,
}

/// Returns (total, free) system memory in MB from the framework's version query; `None` if the query failed.
pub(crate) fn system_memory() -> Option<(u32, u32)> {
    let (ok, total, free) = framework::version::get_system_memory();
    ok.then_some((total, free))
}

/// Reads the value of the named command-line switch; `None` when the switch is not present.
fn command_line_value(name: &str) -> Option<String> {
    let args = ctx().try_fw().map_or_default(|f| f.command_line());
    let cmd = framework::cmdline::CmdLine::new(args);
    let mut value = String::new();
    cmd.is_switch_present_value(name, &mut value, true).then_some(value)
}

/// The shared view utilities as the model maker reads them (`None` if absent): zoom, rotation, the point and the rectangle.
fn model_maker_view_utilities() -> Option<ModelMakerViewUtilities> {
    let vu = ctx().try_view_utilities()?;
    crate::view_utilities::with_view_utilities(&vu, |vu| {
        Some(ModelMakerViewUtilities {
            load: ModelLoadView {
                zoom: vu.zoom,
                focus_x: vu.visible_terrain_metrics[0],
                focus_z: vu.visible_terrain_metrics[2],
                rect: [
                    vu.visible_terrain_metrics[4],
                    vu.visible_terrain_metrics[5],
                    vu.visible_terrain_max_x,
                    vu.visible_terrain_max_z,
                ],
            },
            rotation: vu.rotation,
        })
    })
}

/// What `UpdateModelLoadRect` reads from the view utilities: the port of `ViewUtilities`
/// (`view_utilities.rs`) does not have the focus point or visible rectangle fields yet.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ModelLoadView {
    /// The zoom, as an index into the radii table.
    pub zoom: i32,
    /// The focus point (x, z).
    pub focus_x: f32,
    pub focus_z: f32,
    /// The visible rectangle in meters (x1, z1, x2, z2).
    pub rect: [f32; 4],
}

/// The `FindModelTransform` queries outside the model maker (injection: the port's
/// `ViewUtilities` does not have the view yaw yet, and the test swaps the services for fakes). The
/// order of the calls is the original's.
pub trait ModelTransformQueries {
    /// The view's angle (a float), read from the view utilities.
    fn view_yaw(&self) -> f32;
    /// Finds the network occupant at pos with types 0x1f4f and flag true, on the traffic network
    /// map: se achou.
    fn find_network_occupant(&self, pos: &[f32; 3], types: u32, is_active: bool) -> bool;
    /// The normal at (x, z) of the found occupant.
    fn network_normal(&self, x: f32, z: f32) -> Vector3;
    /// Whether the point (x, z) is hidden, according to the `terrain`.
    fn is_point_hidden(&self, x: f32, z: f32) -> bool;
    /// The face normal at (x, z), written to `out`, according to the `terrain`.
    fn face_normal(&self, x: f32, z: f32, out: &mut Vector3);
}

/// The real queries of `FindModelTransform`.
struct LiveTransformQueries<'a> {
    mm: &'a ModelMaker,
    net: RefCell<Option<Rc<dyn NetworkOccupantInterface>>>,
}

impl ModelTransformQueries for LiveTransformQueries<'_> {
    /// Returns the view's yaw, read from the view utilities held by this struct.
    fn view_yaw(&self) -> f32 {
        let vu = self.mm.view_utilities.borrow().clone().expect("+0x28 SC4ViewUtilities");
        crate::view_utilities::with_view_utilities(&vu, |vu| vu.rotation_angle)
    }
    fn find_network_occupant(&self, pos: &[f32; 3], types: u32, is_active: bool) -> bool {
        let map = ctx().traffic_network_map();
        let p = Vector3 { x: pos[0], y: pos[1], z: pos[2] };
        let n = map.find_network_occupant_by_position_of_type(Some(&p), types, is_active);
        let found = n.is_some();
        *self.net.borrow_mut() = n;
        found
    }
    fn network_normal(&self, x: f32, z: f32) -> Vector3 {
        self.net.borrow().as_ref().expect("ocupante de rede").get_normal(x, z)
    }
    fn is_point_hidden(&self, x: f32, z: f32) -> bool {
        self.mm.terrain.borrow().as_ref().expect("+0xa8 cISTETerrain").is_point_hidden(x, z)
    }
    fn face_normal(&self, x: f32, z: f32, out: &mut Vector3) {
        self.mm.terrain.borrow().as_ref().expect("+0xa8 cISTETerrain").get_face_normal(x, z, out);
    }
}

/// Resource type ID shared by the dynamic textures.
pub const DYNAMIC_TEXTURE_TYPE: u32 = 0x7ab5_0e44;

/// What rebuilding a dynamic texture needs from the framework.
pub trait DynamicTextureEnv {
    /// SysServPtr<TextureBindingFactoryInterface, 0xfac0e219, 0x1ac0e11a> (nulo = None).
    fn texture_binding_factory(&self) -> Option<Rc<dyn TextureBindingFactoryInterface>>;
    /// The persistent resource manager's `GetResource` lookup for `key`: the texture (`None` = it
    /// returned false). The original gets the resource manager before the factory; getting the
    /// system service has no visible effect, and the order of the calls that do have one (getting
    /// the resource group before the resource) is the same.
    fn texture_resource(&self, key: &PersistResourceKey) -> Option<Rc<dyn ResTexture>>;
}

/// The game's [`DynamicTextureEnv`].
pub struct LiveDynamicTextureEnv;

impl DynamicTextureEnv for LiveDynamicTextureEnv {
    fn texture_binding_factory(&self) -> Option<Rc<dyn TextureBindingFactoryInterface>> {
        av_iface::prelude::ctx().try_texture_binding_factory_service()
    }
    /// Looks up a texture resource of type 0x1ab50c3f by key in the persistent resource manager. The service interface here has no direct `GetResource`, so the lookup goes through the `SpRm` in `::av_res::exemplar_cache`, which is the same resource manager the service wraps.
    fn texture_resource(&self, key: &PersistResourceKey) -> Option<Rc<dyn ResTexture>> {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("cIGZPersistResourceManager (SL::spRM SpRm)");
        let res = rm.get_resource(key, IID_IS3_D_RES_TEXTURE)?;
        res.role::<dyn ResTexture>()
    }
}

/// The bytes a tint pass reads for one mip level: `level` itself when it holds `need` bytes, else a zero-padded copy.
fn tint_source(level: &[u8], need: usize) -> std::borrow::Cow<'_, [u8]> {
    if level.len() >= need {
        return level.into();
    }
    let mut padded = level.to_vec();
    padded.resize(need, 0);
    padded.into()
}

/// Tint routine chosen for a pixel format (see `graphic::blt::image_util`).
type TintFn = unsafe fn(*mut u8, isize, *const u8, isize, u32, u32, u32);

impl ModelMaker {
    /// Rebuilds the dynamic texture at `index`, using the live framework ([`LiveDynamicTextureEnv`]).
    pub fn rebuild_dynamic_texture(&self, index: i32) {
        self.rebuild_dynamic_texture_with(index, &LiveDynamicTextureEnv);
    }

    /// Rebuilds one dynamic texture: it is looked up with type 0x7ab50e44 in the factory's resource group,
    /// by the id `sTextureIDs[index] + new_zoom`. If found, each mip level (first frame only) is painted
    /// with the colour at `tint` through the format's tint routine (7/8 DXT1; 9/10 DXT2 to 5; 2 with type 1
    /// RGB888; 3 with type 13/1/10 ARGB4444/8888/1555; other formats are left unchanged) into a new buffer.
    /// The texture at index `index` is then created or replaced with new image data. The factory and
    /// resource are used without null checks.
    pub fn rebuild_dynamic_texture_with(&self, index: i32, env: &dyn DynamicTextureEnv) {
        use ::av_scene3d::texture_binding::TextureBufferInfo as BufInfo;
        use ::graphic::blt::image_util as iu;
        let factory = env
            .texture_binding_factory()
            .expect("cRZSysServPtr<cIS3DTextureBindingFactory> (the original does not test)");
        let group = factory.get_res_group();
        let instance = TEXTURE_IDS[index.wrap::<usize>()].wrapping_add(self.new_zoom.get().cast_unsigned());
        let key = PersistResourceKey { type_id: DYNAMIC_TEXTURE_TYPE, group_id: group, instance_id: instance };
        let Some(res) = env.texture_resource(&key) else { return };
        // SAFETY: the buffer info is embedded in the resource, and stays alive while `res` lives; `as_ref` maps a
        // null pointer to `None`.
        let Some(info) = (unsafe { res.get_buf_info().as_ref() }) else { return };
        let levels = info.levels;
        let (mut w, mut h) = (info.width.cast_signed(), info.height.cast_signed());
        // Formats 2 to 10 are handled; bits per pixel and block side are set per format.
        let (bpp, block, tint): (i32, i32, TintFn) = match (info.format, info.data_type) {
            (9 | 10, _) => (8, 4, iu::tint_texture_dxt2345),
            (7 | 8, _) => (4, 4, iu::tint_texture_dxt1),
            (2, 1) => (24, 1, iu::tint_texture_rgb888),
            (3, 13) => (16, 1, iu::tint_texture_argb4444),
            (3, 1) => (32, 1, iu::tint_texture_argb8888),
            (3, 10) => (16, 1, iu::tint_texture_argb1555),
            _ => return,
        };
        // Pixels of each level (side limited to the block, signed comparison) and the total.
        let mut sizes: Vec<u32> = vec![0; levels as usize];
        let mut total: i32 = 0;
        for size in &mut sizes {
            let a = if w < block { block } else { w };
            let b = if h < block { block } else { h };
            let n = a.wrapping_mul(b);
            *size = n.cast_unsigned();
            total = total.wrapping_add(n);
            w = ((a.cast_unsigned()) >> 1).cast_signed();
            h = ((b.cast_unsigned()) >> 1).cast_signed();
        }
        let bytes = total.wrapping_mul(bpp) >> 3;
        let mut buf: Vec<u8> = vec![0; bytes.wrap::<usize>()];
        // A cor: f2i(c + 49152.0f) - 0x47400000 = round(c * 256), e `n - (n >> 8)`.
        let t = self.tint();
        let ch = |c: f32| -> u32 {
            let n = (c + 49152.0f32).to_bits().wrapping_sub(0x4740_0000);
            n.wrapping_sub(n >> 8)
        };
        let (r, g, b) = (ch(t[0]), ch(t[1]), ch(t[2]));
        let color = u32::from(b.trunc::<u8>()) | (u32::from((g << 8).trunc::<u16>()) | (r << 16)) | 0xff00_0000;
        let mut offsets: Vec<usize> = Vec::with_capacity(levels as usize);
        let mut done: i32 = 0;
        for (i, &n) in sizes.iter().enumerate() {
            let off = (done.wrapping_mul(bpp) >> 3).wrap::<usize>();
            offsets.push(off);
            // A truncated resource has fewer bytes than the level: the missing ones are zero.
            let need = (u64::from(n) * u64::from(bpp.cast_unsigned()) >> 3).wrap::<usize>();
            let src = tint_source(info.level_data.get(i).copied().unwrap_or(&[]), need);
            // The destination must leave room for the level's `need` bytes (the levels sum to the buffer); a
            // buffer that does not is left untinted instead of overrun.
            let Some(dst) = buf.get_mut(off..).filter(|d| d.len() >= need) else { return };
            // SAFETY: `dst` is a live mutable slice of at least the level's `need` bytes, and `src` (padded by
            // `tint_source`) holds at least `need` bytes; the routine reads and writes only that many.
            unsafe {
                tint(
                    dst.as_mut_ptr(),
                    0,
                    src.as_ptr(),
                    0,
                    n / block.cast_unsigned(),
                    u32::from(block.trunc::<u8>()),
                    color,
                );
            };
            done = done.wrapping_add(n.cast_signed());
        }
        let level_data: Vec<&[u8]> = offsets.iter().map(|&o| &buf[o..]).collect();
        let out = BufInfo {
            frames: info.frames,
            levels: info.levels,
            width: info.width,
            height: info.height,
            format: info.format,
            data_type: info.data_type,
            level_data,
        };
        let out = &out;
        let cur = self.textures.borrow()[index.wrap::<usize>()].clone();
        match cur {
            None => {
                let mut b: Option<Rc<av_iface::TextureBindingRef>> = None;
                factory.get_binding_by_buffer_info(out, &mut b);
                self.textures.borrow_mut()[index.wrap::<usize>()] = b;
            }
            Some(t) => {
                factory.set_binding_image_data(&t, out);
            }
        }
    }

    /// Hides or shows terrain under a rectangle of cells. With `flag`, the low 3 bits of each terrain cell's flags in the rectangle are set to 3, writing only cells that change. Otherwise the flags without those bits are copied to a grid (row = x, column = z). Each occupant in the rectangle's cells contributes by type: 0x2a183167 and 0x8a13918a give 3; 0x68fd0c69 (a foundation with usage 2) gives 3 if the lot at (x1, z1) has flag 1 and one of 6; 0xc772bf98 uses its network flag and hidden triangles; 0x497f6d9d sets bit 4 where the cell is covered (relative indices). Occupant cells inside the rectangle become `(g & mask) | bits`. Finally the cells that differ from the terrain are written back, and the function returns whether any changed.
    pub fn do_terrain_hiding_for_cells(&self, rect: &GridRect<i32>, hide_terrain: bool) -> bool {
        let terrain = self.terrain.borrow().clone().expect("+0xa8 cISTETerrain");
        if hide_terrain {
            // The two loops run as do-while loops that reread the limit on each pass.
            if rect.x1 <= rect.x2 {
                for x in rect.x1..=rect.x2 {
                    if rect.y1 <= rect.y2 {
                        for z in rect.y1..=rect.y2 {
                            let f = terrain.get_terrain_cell_flags(x.cast_unsigned(), z.cast_unsigned());
                            let v = f & 0xffff_fff8 | 3;
                            if v != f {
                                terrain.set_terrain_cell_flags(x.cast_unsigned(), z.cast_unsigned(), v);
                            }
                        }
                    }
                }
            }
        }
        // Differences are computed in 64 bits; the counts are kept in 32.
        let dx = i64::from(rect.x2) - i64::from(rect.x1);
        let cols_count = (dx.trunc::<i32>()).wrapping_add(1);
        let dz = i64::from(rect.y2) - i64::from(rect.y1);
        let rows_count = (dz.trunc::<i32>()).wrapping_add(1);
        let n = i64::from(rows_count.wrapping_mul(cols_count)).wrap::<usize>();
        let mut grid: Vec<u32> = vec![0; n];
        let stride = i64::from(rows_count);
        if dx.trunc::<i32>() >= 0 {
            let mut r: i64 = 0;
            loop {
                if dz.trunc::<i32>() >= 0 {
                    let mut c: i64 = 0;
                    loop {
                        let x = rect.x1.wrapping_add(r.trunc::<i32>());
                        let z = rect.y1.wrapping_add(c.trunc::<i32>());
                        let f = terrain.get_terrain_cell_flags(x.cast_unsigned(), z.cast_unsigned());
                        grid[(r * stride + c).wrap::<usize>()] = f & 0xffff_fff8;
                        let go = c < dz;
                        c += 1;
                        if !go {
                            break;
                        }
                    }
                }
                let go = r < dx;
                r += 1;
                if !go {
                    break;
                }
            }
        }
        let lo = [rect.x1, rect.y1];
        let hi = [rect.x2, rect.y2];
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let filter = self.view_filter_as_occupant_filter();
        let om = self.occupant_manager.borrow().clone().expect("+0x70 spOccupantManager");
        om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&lo), Some(&hi), filter.as_ref(), u32::MAX);
        drop(om);
        for occ in &list {
            let kind = occ.get_type();
            let mut cells = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
            occ.get_bounding_city_cells(&mut cells);
            let mut mask: u32 = 0xffff_ffff;
            let mut bits: u32 = 0;
            match kind {
                0x2a18_3167 | 0x8a13_918a => bits = 3,
                0x68fd_0c69 => {
                    // A foundation occupant with usage 2 on a lot with flag 1 and one of 6.
                    if let Some(f) = occ.as_foundation_occupant()
                        && f.get_usage() == 2
                    {
                        let lm = self.lot_manager.borrow().clone().expect("+0x98 spLotManager");
                        if let Some(lot) = lm.get_lot(cells.x1, cells.y1, false) {
                            let fl = lot.get_flags().cast_unsigned();
                            bits = (fl & 1).wrapping_neg() & (u32::from((fl & 6) != 0) * 3);
                        }
                    }
                }
                0xc772_bf98 => {
                    if let Some(net) = occ.as_network_occupant()
                        && !net.has_network_flag(0x4000)
                    {
                        let b1 = net.has_network_flag(0x0100_0000);
                        let b2 = net.has_network_flag(0x0800_0000);
                        bits = u32::from(b1) << 3;
                        mask = 0xffff_fff7;
                        if !b2 {
                            let b3 = net.has_network_flag(0x0200_0000);
                            let b4 = net.has_network_flag(0x0400_0000);
                            bits |= u32::from(b3 ^ true);
                            if !b4 {
                                bits |= 2;
                            }
                        }
                    }
                    // This second query runs whether or not the first one succeeded.
                    if let Some(u) = occ.as_underground_occupant() {
                        let (mut a, mut b, mut c) = (false, false, false);
                        u.get_hidden_triangles(&mut a, &mut b, &mut c);
                        bits |= u32::from(b);
                        if c {
                            bits |= 2;
                        }
                    }
                }
                0x497f_6d9d => {
                    // Checks whether the cell is covered, using indices relative to the rectangle.
                    if let Some(t) = occ.as_lot_base_texture_occupant() {
                        let r0 = cells.x1.wrapping_sub(rect.x1).max(0);
                        let c0 = cells.y1.wrapping_sub(rect.y1).max(0);
                        let r1 = cells.x2.wrapping_sub(rect.x1).wrapping_add(1).min(cols_count);
                        let c1 = cells.y2.wrapping_sub(rect.y1).wrapping_add(1).min(rows_count);
                        let mut r = r0;
                        while r < r1 {
                            let base = stride.wrap::<usize>() * r.wrap::<usize>();
                            if c0 < c1 {
                                for c in c0..c1 {
                                    let mut covered = false;
                                    let ok = t.is_cell_covered(r, c, Some(&mut covered));
                                    if covered && ok {
                                        grid[base + c.wrap::<usize>()] |= 4;
                                    }
                                }
                            }
                            r += 1;
                        }
                    }
                }
                _ => {}
            }
            if bits != 0 || mask != 0xffff_ffff {
                let r0 = cells.x1.wrapping_sub(rect.x1).max(0);
                let c0 = cells.y1.wrapping_sub(rect.y1).max(0);
                let r1 = cells.x2.wrapping_sub(rect.x1).wrapping_add(1).min(cols_count);
                let c1 = cells.y2.wrapping_sub(rect.y1).wrapping_add(1).min(rows_count);
                let mut r = r0;
                while r < r1 {
                    let base = stride.wrap::<usize>() * r.wrap::<usize>();
                    let mut c = c0;
                    while c < c1 {
                        let g = &mut grid[base + c.wrap::<usize>()];
                        *g = *g & mask | bits;
                        c += 1;
                    }
                    r += 1;
                }
            }
        }
        drop(list);
        // Tracks whether any cell changed while writing back only the cells that differ.
        let mut changed = false;
        let rows = dx.trunc::<i32>();
        if rows >= 0 {
            let cols = dz.trunc::<i32>();
            for r in 0..=rows {
                if cols >= 0 {
                    for c in 0..=cols {
                        let x = rect.x1.wrapping_add(r);
                        let z = rect.y1.wrapping_add(c);
                        let f = terrain.get_terrain_cell_flags(x.cast_unsigned(), z.cast_unsigned());
                        let g = grid[(i64::from(r) * stride + i64::from(c)).wrap::<usize>()];
                        if g != f {
                            changed = true;
                            terrain.set_terrain_cell_flags(x.cast_unsigned(), z.cast_unsigned(), g);
                        }
                    }
                }
            }
        }
        changed
    }

    /// The view's filter as an occupant filter (null if none). The view filter info has no methods of its own: it is the realistic occupant filter created by the 3D view, stored as `Rc<dyn OccupantFilterInterface>` inside the `Rc<dyn Any>`.
    fn view_filter_as_occupant_filter(&self) -> Option<Rc<dyn OccupantFilterInterface>> {
        let info = self.view_filter_info.borrow().clone()?;
        Some(view_filter_occupant_filter(&info))
    }

    /// Initializes the model maker. If already started, returns true. Otherwise: the view filter is fetched from the 3D view if not yet set, and the filters are created; if the message service is present, messages 0x26d31ec1, 0x26c63343 and 0x26c63345 are registered; the resource manager is stored if missing; the renderer is taken from the 3D view if missing, and then the view utilities from the view. With a renderer already set, only the view utilities are taken. The paint colour is zeroed, the LOD offset is render property 22 limited to 0..2, the load radius is determined around the visible area, and the started flag is set. The 3D view and render properties are not null-checked.
    pub fn init(&self) -> bool {
        if self.initialized() != 0 {
            return true;
        }
        if self.view_filter_info.borrow().is_none() {
            let info = view3d().expect("SL::spView3D").get_current_view_filter_info();
            if info.is_some() {
                *self.view_filter_info.borrow_mut() = info;
            }
        }
        self.create_occupant_filters();
        if let Some(ms2) = ms2() {
            let t = self.target.borrow().clone().expect("+0x0 cIGZMessageTarget2 (o dono liga)");
            ms2.add_notification(&t, <msg::CityPostInit as MessageId>::ID);
            ms2.add_notification(&t, <msg::TutorialRestart as MessageId>::ID);
            ms2.add_notification(&t, <msg::SaveCityEnd as MessageId>::ID);
        }
        if self.rm.borrow().is_none() {
            *self.rm.borrow_mut() = ctx().try_rm();
        }
        let current = self.renderer.borrow().clone();
        match current {
            None => {
                let r = view3d().expect("SL::spView3D").get_renderer();
                *self.renderer.borrow_mut() = r.clone();
                if let Some(r) = r {
                    *self.view_utilities.borrow_mut() = r.get_view_utilities();
                }
            }
            Some(r) => *self.view_utilities.borrow_mut() = r.get_view_utilities(),
        }
        self.set_tint([0.0; 3]);
        let lod = ctx().render_properties().int_value(22);
        let lod_clamped = if lod < 3 { lod } else { 2 };
        ::av_networks::model_maker_utility::N_MODEL_LOD_OFFSET
            .store(if lod <= 0 { 0 } else { lod_clamped }, std::sync::atomic::Ordering::Relaxed);
        self.determine_load_radius_around_visible_area();
        self.set_initialized(1);
        true
    }

    /// Shuts down using the real tick manager, which is not yet implemented here (`todo!`): see [`Self::shutdown_with`].
    pub fn shutdown(&self) -> bool {
        self.shutdown_with(&::av_effects::dynamic_particle_effect::sl_atm)
    }

    /// Shuts down with the tick manager injected. If not started, returns true. Otherwise: the coordinator and the background loader are shut down and released; the remaining services are released; the object at the second slot is zeroed and released only if present, then the first slot is released; the five textures are cleared from front to back. If the flag is set, it is cleared, the object is removed from the tick manager, and the 25 messages of [`MODEL_MAKER_DRAG_MESSAGES`] are unregistered from the message service; if the message service is present, the three messages from Init are always unregistered. Then the remaining services are released, the occupants are dropped from last to first, and the started flag is cleared.
    pub fn shutdown_with(&self, atm: ::av_effects::dynamic_particle_effect::AtmSource) -> bool {
        // This exists only in Avenue: the city closes; no parked model or shadow outlives it.
        self.port_clear_occupant_cache();
        if self.initialized() == 0 {
            return true;
        }
        let coord = self.animation_coordinator.borrow_mut().take();
        if let Some(c) = coord {
            c.shutdown();
            drop(c);
        }
        let loader = self.background_loader.borrow_mut().take();
        if let Some(l) = loader {
            model_background_loader_shutdown(&l);
            drop(l);
        }
        drop(self.animation_tick_manager.borrow_mut().take());
        drop(self.terrain.borrow_mut().take());
        drop(self.lot_developer.borrow_mut().take());
        drop(self.lot_manager.borrow_mut().take());
        drop(self.occupant_manager.borrow_mut().take());
        if self.renderer.borrow().is_some() {
            drop(self.view_utilities.borrow_mut().take());
            drop(self.renderer.borrow_mut().take());
        }
        drop(self.rm.borrow_mut().take());
        for i in 0..5 {
            let t = self.textures.borrow_mut()[i].take();
            drop(t);
        }
        let ms2 = ms2();
        if self.registered_post_city_init() != 0 {
            self.set_registered_post_city_init(0);
            if let Some(a) = atm() {
                let t = self.target.borrow().clone();
                a.remove_tickable_object(t.as_ref(), 0xc0);
            }
            if let Some(ms2) = &ms2 {
                let t = self.target.borrow().clone().expect("+0x0 cIGZMessageTarget2 (o dono liga)");
                for m in MODEL_MAKER_DRAG_MESSAGES {
                    ms2.remove_notification(&t, m);
                }
            }
        }
        if let Some(ms2) = &ms2 {
            let t = self.target.borrow().clone().expect("+0x0 cIGZMessageTarget2 (o dono liga)");
            ms2.remove_notification(&t, <msg::CityPostInit as MessageId>::ID);
            ms2.remove_notification(&t, <msg::TutorialRestart as MessageId>::ID);
            ms2.remove_notification(&t, <msg::SaveCityEnd as MessageId>::ID);
        }
        drop(self.view_filter_info.borrow_mut().take());
        drop(self.zoom_rotation_filter.borrow_mut().take());
        drop(self.shadow_types_filter.borrow_mut().take());
        drop(self.model_types_filter.borrow_mut().take());
        loop {
            let last = self.deferred.borrow_mut().pop();
            match last {
                Some(op) => drop(op),
                None => break,
            }
        }
        self.set_initialized(0);
        true
    }

    /// Handles an occupant moving, only for messages 0xa823821e and 0x74758926. When not deferred, it sets the occupant's position into the translation of each model of its placeable object (flag bit 0 set, counter incremented, transform written back) and moves the models the renderer has. When deferred, it queues a type-5 operation.
    pub fn do_occupant_moved(&self, occ: &Rc<dyn OccupantInterface>, _flag: bool, msg: u32) {
        if msg != 0xa823_821e && msg != 0x7475_8926 {
            return;
        }
        if self.defer_count() != 0 {
            self.deferred.borrow_mut().push(DeferredOccupantOperation::new(Some(occ), 5));
            return;
        }
        let mut pos = [0.0f32; 3];
        occ.get_position(&mut pos);
        let Some(po) = occ.get_placeable_object() else { return };
        let count = po.get_model_count().cast_unsigned();
        let mut n = count;
        if count == 0 {
            return;
        }
        let mut models: Vec<Option<Rc<dyn ModelInstanceInterface>>> = vec![None; count as usize];
        po.get_models(&mut models, &mut n);
        if n == 0 {
            return;
        }
        let renderer = self.renderer.borrow().clone();
        let mut i = 0usize;
        loop {
            if let Some(m) = models.get(i).cloned().flatten() {
                let mut t = identity_transform();
                m.get_transform(&mut t);
                t.trans_scale[0] = pos[0];
                t.trans_scale[1] = pos[1];
                t.trans_scale[2] = pos[2];
                t.flags |= 1;
                t.generation = t.generation.wrapping_add(1);
                m.set_transform(&t);
                if let Some(r) = renderer.as_ref()
                    && r.is_model_inserted(Some(&m))
                {
                    r.move_model(Some(&m));
                }
            }
            i += 1;
            if n <= i.trunc::<u32>() {
                break;
            }
        }
    }

    /// If the highlight is unchanged, nothing happens. When not deferred, on each model: bit 0 of byte 0 of the draw attributes is set to (new != 0), and byte 1 is set to new; the draw attributes are set and the model is marked changed on the inserted ones. When deferred, it queues a type-6 operation and stores old and new in the element.
    pub fn do_occupant_hilighted(&self, occ: &Rc<dyn OccupantInterface>, old: i32, new: i32) {
        if old == new {
            return;
        }
        if self.defer_count() != 0 {
            let mut d = self.deferred.borrow_mut();
            d.push(DeferredOccupantOperation::new(Some(occ), 6));
            let last = d.last_mut().expect("acabou de entrar");
            last.old_highlight = old.trunc::<u8>();
            last.new_highlight = new.trunc::<u8>();
            return;
        }
        let Some(po) = occ.get_placeable_object() else { return };
        let on = u32::from(new != 0);
        let count = po.get_model_count().cast_unsigned();
        let mut n = count;
        if count == 0 {
            return;
        }
        let mut models: Vec<Option<Rc<dyn ModelInstanceInterface>>> = vec![None; count as usize];
        po.get_models(&mut models, &mut n);
        if n == 0 {
            return;
        }
        let renderer = self.renderer.borrow().clone();
        let mut i = 0usize;
        loop {
            if let Some(m) = models.get(i).cloned().flatten() {
                let mut a = m.get_draw_attributes();
                let b0 = on | (a[0] & 0xfe);
                a[0] = (a[0] & 0xffff_0000) | (u32::from(new.trunc::<u8>()) << 8) | b0;
                m.set_draw_attributes(&mut a);
                if let Some(r) = renderer.as_ref()
                    && r.is_model_inserted(Some(&m))
                {
                    r.change_model(Some(&m), 1);
                }
            }
            i += 1;
            if n <= i.trunc::<u32>() {
                break;
            }
        }
    }

    /// Updates the model load rectangle using the shared view utilities and the shared renderer.
    pub fn update_model_load_rect(&self) {
        let view = model_maker_view_utilities().map(|v| v.load);
        let renderer = ctx().try_renderer();
        self.update_model_load_rect_with(view.as_ref(), renderer.as_ref());
    }

    /// Body of the update, with the view utilities and renderer passed in. If either is missing, nothing happens.
    pub fn update_model_load_rect_with(
        &self,
        view: Option<&ModelLoadView>,
        renderer: Option<&Rc<dyn Render3DInterface>>,
    ) {
        let Some(v) = view else { return };
        let Some(r) = renderer else { return };
        self.update_model_load_rect_core(v, || {
            let _ = r.get_camera_control();
        });
    }

    /// Computes the visible rectangle in cells (metres divided by 16, floored and ceilinged), calls the renderer's camera-control accessor (result ignored), and records the focus in cells (floored). If the flag is set and a background loader exists, the rectangle is expanded through the loader for the zoom; otherwise it grows by the zoom's radius. It is then clamped to the grid bounds.
    pub fn update_model_load_rect_core(&self, v: &ModelLoadView, renderer_slot16: impl FnOnce()) {
        let zoom = v.zoom;
        let s = [v.rect[0] * 0.0625f32, v.rect[1] * 0.0625f32, v.rect[2] * 0.0625f32, v.rect[3] * 0.0625f32];
        self.set_rect_cc(GridRect {
            x1: magic_round(s[0], -0.5, 0xb4c0_0001),
            y1: magic_round(s[1], -0.5, 0xb4c0_0001),
            x2: magic_round(s[2], 0.5, 0xb4bf_ffff),
            y2: magic_round(s[3], 0.5, 0xb4bf_ffff),
        });
        let fx = v.focus_x + 0.0f32;
        let fz = 0.0f32 + v.focus_z;
        renderer_slot16();
        self.set_focus_x(magic_round(fx * 0.0625f32, -0.5, 0xb4c0_0001));
        self.set_focus_z(magic_round(fz * 0.0625f32, -0.5, 0xb4c0_0001));
        let loader = if self.use_background_loader() != 0 { self.background_loader.borrow().clone() } else { None };
        let mut rc = self.rect_cc();
        if let Some(l) = loader {
            l.borrow().expand_load_rect(&mut rc, zoom);
        } else {
            let d = self.load_radius()[zoom.wrap::<usize>()];
            rc.x1 = rc.x1.wrapping_sub(d);
            rc.y1 = rc.y1.wrapping_sub(d);
            rc.x2 = rc.x2.wrapping_add(d);
            rc.y2 = rc.y2.wrapping_add(d);
        }
        if rc.x1 < 0 {
            rc.x1 = 0;
        }
        if rc.y1 < 0 {
            rc.y1 = 0;
        }
        if rc.x2 >= self.terrain_width() {
            rc.x2 = self.terrain_width().wrapping_sub(1);
        }
        if rc.y2 >= self.terrain_height() {
            rc.y2 = self.terrain_height().wrapping_sub(1);
        }
        self.set_rect_cc(rc);
    }

    /// Reads the global light. If its three components are within 0.0001 of the stored colour, nothing happens. Otherwise it stores the light, rebuilds dynamic textures 0 to 4, and, if the occupant manager exists, walks the occupants of type 0x278128a0 and asks each for its placeable object (the loop only acquires and releases references).
    pub fn do_lighting_changed(&self) {
        let lm = lighting_manager().expect("SL::spLightingManager (the original does not test)");
        let mut l = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        lm.get_global_light(&mut l);
        let t = self.tint();
        let near = |d: f32| (if d < 0.0 { -d } else { d }) < 0.0001f32;
        if near(l.x - t[0]) && near(l.y - t[1]) && near(l.z - t[2]) {
            return;
        }
        self.set_tint([l.x, l.y, l.z]);
        // This exists only in Avenue: only with the game's cross-zoom memo (no extra call in the
        // deterministic mode).
        if self.port_res_memo.persistent() {
            self.port_note_lighting_mode(lm.is_night());
        }
        for i in 0..5 {
            self.rebuild_dynamic_texture(i);
        }
        let Some(om) = self.occupant_manager.borrow().clone() else { return };
        let filter = Rc::new(::av_lib::occupant_filter::OccupantTypesFilter::default());
        filter.types.borrow_mut().push(0x2781_28a0);
        let f: Rc<dyn OccupantFilterInterface> = filter;
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        om.get_occupants_by_occupant_manager_cells_filter(&mut list, None, None, Some(&f), u32::MAX);
        for occ in list.drain(..) {
            let _po = occ.get_placeable_object();
        }
    }

    /// Hides terrain under an occupant's bounding cells. An empty rectangle, or one outside the grid, returns false. The flag for the cell routine is set when the type is 0x68fd0c69, the flag is set and the occupant is a foundation with usage 2. If the cell routine returns false, so does this; otherwise the terrain is redisplayed for the cells, with the far edges extended by one, and true is returned.
    pub fn do_terrain_hiding_for_occupant_cells(
        &self,
        occ: &dyn OccupantInterface,
        kind: u32,
        check_foundation: bool,
    ) -> bool {
        let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        occ.get_bounding_city_cells(&mut r);
        if r.x1 > r.x2 || r.y1 > r.y2 {
            return false;
        }
        let a = r;
        if !r.intersect_rect(&a, &self.rect48()) {
            return false;
        }
        let is_foundation_usage2 = if kind == 0x68fd_0c69 && check_foundation {
            match occ.as_foundation_occupant() {
                Some(f) => f.get_usage() == 2,
                None => false,
            }
        } else {
            false
        };
        if !self.do_terrain_hiding_for_cells(&r, is_foundation_usage2) {
            return false;
        }
        r.x2 = r.x2.wrapping_add(1);
        r.y2 = r.y2.wrapping_add(1);
        self.terrain.borrow().as_ref().expect("+0xa8 cISTETerrain").redisplay_terrain_rect(false, false, &r, 0);
        true
    }

    /// If the loader exists and the focus has moved 5 cells or more (sum of absolute x and y differences) since the last recorded focus, the loader is refocused to the new view location and the recorded focus is updated. The loader itself is not checked for presence here.
    pub fn update_focus_of_background_load(&self) {
        if self.use_background_loader() == 0 {
            return;
        }
        let fe8 = self.last_focus();
        let dx = self.focus_x().wrapping_sub((fe8.trunc::<u32>()).cast_signed());
        let abs_dx = if dx > 0 { dx } else { dx.wrapping_neg() };
        let dz = self.focus_z().wrapping_sub(((fe8 >> 32) as u32).cast_signed());
        let abs_dz = if dz > 0 { dz } else { dz.wrapping_neg() };
        if (abs_dz.wrapping_add(abs_dx).cast_unsigned()) < 5 {
            return;
        }
        let l = self
            .background_loader
            .borrow()
            .clone()
            .expect("+0x100 cSC4ModelBackgroundLoader (the original does not test)");
        let focus = GridPoint { x: self.focus_x(), y: self.focus_z() };
        l.borrow_mut().refocus_load_to_new_view_location(&self.rect_cc(), &focus);
        self.set_last_focus(
            u64::from(self.focus_x().cast_unsigned()) | (u64::from(self.focus_z().cast_unsigned()) << 32),
        );
    }

    /// Finds the model transform for a placeable: reads the `follow` property (0x69f14d33, bool) and continues with the real queries (see `find_model_transform_with`).
    pub fn find_model_transform(
        &self,
        holder: &dyn PropertyHolderInterface,
        use_rotation: bool,
        rotation: i32,
        pos: &[f32; 3],
        offset: Option<&[f32; 3]>,
        out: &mut Transform,
    ) {
        let mut follow = false;
        prop_bool(holder, 0x69f1_4d33, &mut follow);
        let q = LiveTransformQueries { mm: self, net: RefCell::new(None) };
        Self::find_model_transform_with(&q, follow, use_rotation, rotation, pos, offset, out);
    }

    /// Computes the model transform with the `follow` property already read. The angle is the object's Y rotation when `use_rotation` is set, otherwise the negated view yaw. The translation is `pos` plus `offset`; without `use_rotation`, the offset's x and z are rotated by the object's Y rotation around the y axis. The rotation is the Y rotation by the angle. With `follow`, the model tilts to match the ground normal (the found network's normal, normalized, or the terrain face's if the point is not hidden), limited to about 30 degrees (0.866) and built as an orthonormal basis with the z axis rotated. Each block written sets its flag bit (bit 2 for rotation, bit 0 for translation) and increments the counter.
    pub fn find_model_transform_with(
        q: &dyn ModelTransformQueries,
        follow: bool,
        use_rotation: bool,
        rotation: i32,
        pos: &[f32; 3],
        offset: Option<&[f32; 3]>,
        out: &mut Transform,
    ) {
        use crate::view_utilities::ViewUtilities as VU;
        use ::av_lib::geometry_utilities::GeometryUtilities as GU;
        let mut l80 = [0.0f32; 3];
        let angle: f32;
        if use_rotation {
            angle = VU::get_object_y_rotation_angle(rotation);
            match offset {
                None => l80 = *pos,
                Some(off) => l80 = [pos[0] + off[0], pos[1] + off[1], pos[2] + off[2]],
            }
        } else {
            angle = -q.view_yaw();
            match offset {
                None => l80 = *pos,
                Some(off) => {
                    let obj_angle = VU::get_object_y_rotation_angle(rotation);
                    GU::rotate_point(&F_ORIGIN, off, -obj_angle, 1, &mut l80);
                    l80[0] += pos[0];
                    l80[1] = pos[1] + off[1];
                    l80[2] += pos[2];
                }
            }
        }
        let (s, c) = sincosf(angle);
        let sx = s * 0.0f32;
        let neg_cy = -(c * 0.0f32);
        let zx = sx + 0.0f32;
        out.rot.rows[0] = Vector3 { x: c, y: neg_cy, z: s };
        out.rot.rows[1] = Vector3 { x: zx, y: 1.0f32 - sx * 0.0f32, z: neg_cy };
        out.rot.rows[2] = Vector3 { x: 0.0f32 - s, y: zx, z: c };
        out.flags |= 4;
        out.generation = out.generation.wrapping_add(1);
        if follow {
            let found = q.find_network_occupant(pos, 0x1f4f, true);
            let hidden = !found && q.is_point_hidden(pos[0], pos[2]);
            if !hidden {
                let (mut x, mut y, mut z);
                if found {
                    let g = q.network_normal(pos[0], pos[2]);
                    let inv = 1.0f32 / sqrtss((g.x * g.x + g.y * g.y) + g.z * g.z);
                    x = g.x * inv;
                    y = g.y * inv;
                    z = inv * g.z;
                } else {
                    let mut g = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
                    q.face_normal(pos[0], pos[2], &mut g);
                    x = g.x;
                    y = g.y;
                    z = g.z;
                }
                if y != 1.0f32 {
                    if 0.866f32 > y && x > 0.5f32 {
                        let a = y * y + 0.25f32;
                        let inv = 1.0f32 / sqrtss(z * z + a);
                        x = 0.5f32 * inv;
                        y *= inv;
                        z *= inv;
                    }
                    if 0.866f32 > y && z > 0.5f32 {
                        let inv = 1.0f32 / sqrtss((x * x + y * y) + 0.25f32);
                        x *= inv;
                        y *= inv;
                        z = inv * 0.5f32;
                    }
                    let mut r = [0.0f32, 0.0, 1.0];
                    let rin = r;
                    GU::rotate_point(&F_ORIGIN, &rin, -angle, 1, &mut r);
                    let cx = y * r[2] - z * r[1];
                    let cy = z * r[0] - r[2] * x;
                    let cz = r[1] * x - r[0] * y;
                    let inv = 1.0f32 / sqrtss((cx * cx + cy * cy) + cz * cz);
                    let (cx, cy, cz) = (cx * inv, cy * inv, inv * cz);
                    out.rot.rows[0] = Vector3 { x: cx, y: x, z: z * cy - y * cz };
                    out.rot.rows[1] = Vector3 { x: cy, y, z: x * cz - z * cx };
                    out.rot.rows[2] = Vector3 { x: cz, y: z, z: y * cx - x * cy };
                    out.flags |= 4;
                    out.generation = out.generation.wrapping_add(1);
                }
            }
        }
        out.trans_scale[0] = l80[0];
        out.trans_scale[1] = l80[1];
        out.trans_scale[2] = l80[2];
        out.flags |= 1;
        out.generation = out.generation.wrapping_add(1);
    }
}

/// Identity transform: flags 0, identity rotation, zero translation and scale 1.0.
fn identity_transform() -> Transform {
    Transform {
        generation: 0,
        flags: 0,
        rot: Matrix3 {
            rows: [
                Vector3 { x: 1.0, y: 0.0, z: 0.0 },
                Vector3 { x: 0.0, y: 1.0, z: 0.0 },
                Vector3 { x: 0.0, y: 0.0, z: 1.0 },
            ],
        },
        trans_scale: [0.0, 0.0, 0.0, 1.0],
    }
}

/// This exists only in Avenue: builds the shadow transform for a kept source. It finds the model
/// transform from identity, applies a 90-degree x rotation (cos = 4.371139e-8f), then transforms the
/// model bounds. The operations and their order match [`ModelMaker::create_occupant_shadow_with`].
fn port_shadow_transform(
    env: &dyn ShadowEnv,
    holder: &dyn PropertyHolderInterface,
    is_stationary: bool,
    orientation: i32,
    pos: &[f32; 3],
    bounds: &BoundingBox,
) -> (Transform, BoundingBox) {
    let mut t = identity_transform();
    env.find_model_transform(holder, is_stationary, orientation, pos, None, &mut t);
    const C6: f32 = 4.371139e-8;
    const C9: f32 = -4.371139e-8;
    let r = &mut t.rot.rows;
    let (t4, t10, t1c, tc, t18, t24) = (r[0].x, r[1].x, r[2].x, r[0].z, r[1].z, r[2].z);
    r[0].x = tc - t4 * C6;
    r[1].x = t18 - t10 * C6;
    r[2].x = t24 - t1c * C6;
    r[0].z = tc * C9 - t4;
    r[1].z = t18 * C9 - t10;
    r[2].z = t24 * C9 - t1c;
    t.flags |= 4;
    t.generation = t.generation.wrapping_add(1);
    let mut tb = *bounds;
    env.transform_bounding_box(&t, &mut tb);
    (t, tb)
}

/// The window manager that the auto-flush queue asks for on each call: `av_win::services::wm()` at that moment. A null result means no flush, only the restart.
struct LiveWinMgr;

impl ::av_lib::utility::WinMgrUtil for LiveWinMgr {
    fn flush_input_message_queue(&self) {
        if let Some(wm) = av_win::services::wm() {
            wm.flush_input_message_queue();
        }
    }
    fn is_modal(&self) -> bool {
        av_win::services::wm().is_some_and(|wm| wm.is_modal())
    }
}

static LIVE_WIN_MGR: LiveWinMgr = LiveWinMgr;

/// The timer, in ms (unit 4), that drives the auto-flush of the input message queue.
struct FlushTimer(crate::timer::Timer);

impl ::av_lib::utility::TimerOps for FlushTimer {
    fn start(&mut self) {
        self.0.start();
    }
    fn get_elapsed_time(&self) -> u32 {
        self.0.get_elapsed_time()
    }
    /// Restarts the timer, stores the current tick count and returns it.
    fn restart(&mut self) -> u32 {
        self.0.restart();
        self.0.start.trunc::<u32>()
    }
}

/// Creates the auto-flush guard for the given interval, using a timer and the live window manager. Dropping the guard performs the final flush.
fn auto_flush_input_message_queue(interval: u32) -> ::av_lib::utility::AutoFlushInputMessageQueue<'static> {
    ::av_lib::utility::AutoFlushInputMessageQueue::new(
        interval,
        Box::new(FlushTimer(crate::timer::Timer::new(4))),
        Some(&LIVE_WIN_MGR),
    )
}

/// `AutoCursor` (1 byte: whether the cursor push succeeded).
struct AutoCursor(bool);

/// Constructs an auto-cursor. Without a window manager or cursor manager, the stored id is 0. Otherwise the id is the one returned by pushing this cursor onto the cursor manager's stack.
fn auto_cursor(id: u32) -> AutoCursor {
    let Some(wm) = av_win::services::wm() else { return AutoCursor(false) };
    let Some(cm) = wm.get_cursor_manager() else { return AutoCursor(false) };
    AutoCursor(cm.push_auto_cursor(id))
}

impl Drop for AutoCursor {
    /// Drop: if the stored id is set and the window manager and cursor manager both exist, pops that cursor from the manager's stack.
    fn drop(&mut self) {
        if !self.0 {
            return;
        }
        let Some(wm) = av_win::services::wm() else { return };
        if let Some(cm) = wm.get_cursor_manager() {
            cm.pop_auto_cursor();
        }
    }
}

/// Flushes the input message queue of the window manager, if one exists.
pub fn flush_input_message_queue() {
    if let Some(wm) = av_win::services::wm() {
        wm.flush_input_message_queue();
    }
}

use av_iface::get_property_value as prop_u8;

/// Hook for the model-instance query at slot 42, which the underground-connection model loader calls without a cast. The `OccupantInterface` trait only has 39 slots, so whoever builds the concrete occupant installs this hook.
pub type UndergroundConnectionModelsHook =
    Rc<dyn Fn(&Rc<dyn OccupantInterface>, i32, i32, &mut [Option<Rc<dyn ModelInstanceInterface>>], i32, &mut i32)>;

thread_local! {
    static UNDERGROUND_CONNECTION_MODELS: RefCell<Option<UndergroundConnectionModelsHook>> = const { RefCell::new(None) };
}

/// Slot-42 model-instance query shared by underground connection occupants (types 0x2a183167/0x8a13918a). It reports one instance: the object's own model-instance subobject, with an added reference. The port's `OccupantInterface` has no slot 42, so the subobject is obtained by interface query instead, which resolves to the same subobject.
fn underground_connection_get_model_instances(
    occ: &Rc<dyn OccupantInterface>,
    out: &mut [Option<Rc<dyn ModelInstanceInterface>>],
    count: &mut i32,
) {
    *count = 1;
    out[0] = Some(
        framework::object::role::<dyn ModelInstanceInterface, _>(occ)
            .expect("underground connection occupant without the cIS3DModelInstance subobject"),
    );
}

pub fn set_underground_connection_models_hook(h: Option<UndergroundConnectionModelsHook>) {
    UNDERGROUND_CONNECTION_MODELS.with(|c| *c.borrow_mut() = h);
}

/// What `add_model` takes from outside its own object: the occupant's model class, the animated model for a resource key, the resource manager, the view utilities' member, the render-model threshold float from the render properties, placeholder model creation and transform lookup. [`ModelMaker::add_model`] wires up the real ones; tests inject them.
pub trait AddModelEnv {
    /// Returns the model class of an occupant.
    fn model_class(&self, occ: &Rc<dyn OccupantInterface>) -> u32;
    /// Returns the animated model for the key, or None if there is none.
    fn animated_model(&self, key: &PersistResourceKey) -> Option<Rc<dyn ModelInstanceAnimatedInterface>>;
    /// Gets the model resource for `key` through `rm`, the resource manager, using the
    /// `ResModelInterface` interface id 0x9ad0e7e3.
    fn res_model(&self, key: &PersistResourceKey) -> Option<Rc<dyn ResModelInterface>>;
    fn view_scale(&self) -> f32;
    fn min_model_size(&self) -> f32;
    /// Creates a placeholder model instance.
    fn place_holder(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rotation: i32,
        base_rotation: i32,
        use_rotation_only: bool,
    ) -> Option<Rc<dyn ModelInstanceInterface>>;
    /// Finds the model transform for an occupant.
    fn find_model_transform(
        &self,
        holder: &dyn PropertyHolderInterface,
        use_rotation: bool,
        rotation: i32,
        pos: &[f32; 3],
        offset: Option<&[f32; 3]>,
        out: &mut Transform,
    );
    /// Whether an occupant may take back a model instance it had before for the same resource (live play keeps
    /// them); a neighbouring tile's occupants always get fresh instances.
    fn use_occupant_cache(&self) -> bool {
        true
    }
}

/// Looks up an animated model by resource key. 3D mesh-animation resources (type 0x5AD0E817) are read through the resource manager's resource and yield the mesh animation. Any other type returns None without touching the resource manager. Sprite resources (0x29A5D1EC) are read through the game sprite services and yield the animated-model face of the sprite model instance. Returns None when nothing matches.
pub fn animated_model_from_resource_key(key: &PersistResourceKey) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
    let get_res_model = |k: &::persist::dbpf::TGI, iid: u32| -> Option<Rc<dyn ResModelInterface>> {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM (the original does not test it)");
        rm.get_resource(k, iid)?.role::<dyn ResModelInterface>()
    };
    let mut out = None;
    if !::av_scene3d::animated_model::get_animated_model_from_resource_key(
        &::av_scene3d::res_com::GameSpriteServices,
        &get_res_model,
        key,
        &mut out,
    ) {
        return None;
    }
    match out? {
        ::av_scene3d::animated_model::AnimatedModel::Mesh(m) => Some(m),
        ::av_scene3d::animated_model::AnimatedModel::Sprite(sp) => {
            Some(::av_scene3d::res_com::ModelInstanceAnimatedSpriteCom::wrap(sp))
        }
    }
}

struct LiveAddModelEnv<'a> {
    mm: &'a ModelMaker,
}

impl AddModelEnv for LiveAddModelEnv<'_> {
    fn model_class(&self, occ: &Rc<dyn OccupantInterface>) -> u32 {
        ::av_networks::model_maker_utility::get_occupant_model_class(&**occ)
    }
    /// Looks up an animated model by resource key. 3D mesh-animation resources (type 0x5AD0E817) are read through the resource manager's `GetResource`. Other types return None without touching it. Sprite resources (0x29A5D1EC) are read through the game sprite services and yield the animated-model face of the sprite model instance.
    fn animated_model(&self, key: &PersistResourceKey) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
        animated_model_from_resource_key(key)
    }
    fn res_model(&self, key: &PersistResourceKey) -> Option<Rc<dyn ResModelInterface>> {
        // This exists only in Avenue: the lookup goes through the loader's memo while it builds
        // models (off in the deterministic mode and elsewhere: then the plain resource lookup).
        self.mm.port_res_memo.res_model(key, || {
            let rm = ::av_res::exemplar_cache::sp_rm_slots()?;
            rm.get_resource(key, IID_IS3_D_RES_MODEL)?.role::<dyn ResModelInterface>()
        })
    }
    fn view_scale(&self) -> f32 {
        let vu = self.mm.view_utilities.borrow().clone().expect("+0x28 SC4ViewUtilities");
        crate::view_utilities::with_view_utilities(&vu, |vu| vu.view_scale)
    }
    fn min_model_size(&self) -> f32 {
        // The render-model threshold: the float at index 9 of the render properties' record vector, where the value is stored in each record.
        ctx().render_properties().float_value((0x2c0 - 0x38) / 72)
    }
    fn place_holder(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rotation: i32,
        base_rotation: i32,
        use_rotation_only: bool,
    ) -> Option<Rc<dyn ModelInstanceInterface>> {
        self.mm.create_place_holder_model_instance(&**occ, zoom, rotation, base_rotation, use_rotation_only)
    }
    fn find_model_transform(
        &self,
        holder: &dyn PropertyHolderInterface,
        use_rotation: bool,
        rotation: i32,
        pos: &[f32; 3],
        offset: Option<&[f32; 3]>,
        out: &mut Transform,
    ) {
        self.mm.find_model_transform(holder, use_rotation, rotation, pos, offset, out);
    }
}

/// The `TextureBindingRef` of av_scene3d (the layers of the material and the dynamic textures).
use ::av_scene3d::texture_binding::TextureBindingRef;
use framework::cast::*;

/// Type of FSH textures (TextureBindingFactory keys).
const NIGHT_TEXTURE_TYPE: u32 = 0x7ab5_0e44;
/// Texture group that night-texture lookups always use: the base-game group.
const NIGHT_TEXTURE_DEFAULT_GROUP: u32 = 0x1abe_787d;

/// Whether a night texture is looked up in its model's group first: the `night_texture_lookup` rule asks for it. The rule values are readable from a loader thread.
/// Public (and hidden) only so the mod host's tests read the rule where the night texture lookup reads it.
#[doc(hidden)]
pub fn night_lookup_in_model_group() -> bool {
    framework::extension::rules::with_current(|r| {
        r.night_texture_lookup == framework::extension::rules::NightLookup::ModelGroupThenId
    })
}

/// Night texture lookup for the lit state. The id-only lookup always uses the key {0x7ab50e44, 0x1abe787d, id}.
/// With the `night_texture_lookup` rule set to look in the model's group first, a day texture that the model resolved under the model's own group (custom BAT models keep their FSH there) has its night texture looked up first in that same group, then by the id-only lookup. Day textures in 0x1abe787d (every base-game building) and unkeyed ones (group 0) take only the id-only lookup, so their behaviour is unchanged. With the default rule every lookup is the id-only one, as in the original.
fn night_texture_binding(
    fac: &dyn TextureBindingFactoryInterface,
    day: &TextureBindingInfo,
    id: u32,
) -> Option<Rc<TextureBindingRef>> {
    if day.group != 0 && day.group != NIGHT_TEXTURE_DEFAULT_GROUP && night_lookup_in_model_group() {
        let key = PersistResourceKey { type_id: NIGHT_TEXTURE_TYPE, group_id: day.group, instance_id: id };
        if let Some(b) = fac.get_binding_by_key(&key) {
            return Some(b);
        }
    }
    fac.get_binding_by_id(id)
}

/// What the lot-state effect calls outside the occupants: `ChangeModels` and `RebuildDynamicTexture` of this model maker, the framework's texture binding factory, and a u32 field of the render properties' vector. The real one is [`LiveLotStateEnv`].
pub trait LotStateEnv {
    fn change_models(&self, occ: &Rc<dyn OccupantInterface>, kind: u32, mode: i32);
    fn rebuild_dynamic_texture(&self, index: i32);
    /// GetFramework()->GetSystemService(0x1ac0e11a, 0xfac0e219) (SysServPtr; nulo = None).
    fn texture_binding_factory(&self) -> Option<Rc<dyn TextureBindingFactoryInterface>>;
    /// The dynamic texture strength, read through the render properties and copied as a u32
    /// to the material.
    fn dynamic_texture_strength(&self) -> u32;
}

struct LiveLotStateEnv<'a> {
    mm: &'a ModelMaker,
}

impl LotStateEnv for LiveLotStateEnv<'_> {
    fn change_models(&self, occ: &Rc<dyn OccupantInterface>, kind: u32, mode: i32) {
        self.mm.change_models(occ, kind, mode);
    }
    fn rebuild_dynamic_texture(&self, index: i32) {
        self.mm.rebuild_dynamic_texture(index);
    }
    fn texture_binding_factory(&self) -> Option<Rc<dyn TextureBindingFactoryInterface>> {
        av_iface::prelude::ctx().try_texture_binding_factory_service()
    }
    // The offset difference divided by the slot size is the constant slot index; kept in that form.
    #[allow(clippy::eq_op)]
    fn dynamic_texture_strength(&self) -> u32 {
        ctx().render_properties().float_value((0x80 - 0x38) / 72).to_bits()
    }
}

/// Shared loop for the lot-state effect's branches. It gets the placeable's models (allocated for `count`). For each model that exposes the mesh-and-material interface, it visits the material of every mesh. The interface is released at the end.
fn for_each_material(
    po: &Rc<dyn PlaceableObject3DInterface>,
    count: u32,
    mut f: impl FnMut(&mut ::av_scene3d::material::Material),
) {
    let mut models: Vec<Option<Rc<dyn ModelInstanceInterface>>> = vec![None; count as usize];
    let mut n = count;
    po.get_models(&mut models, &mut n);
    let mut i = 0u32;
    while i < n {
        let inst = models[i as usize].clone().expect("GetModels (the original does not test)");
        if let Some(mm) = inst.as_mesh_and_material() {
            let k = mm.mesh_count().cast_unsigned();
            let mut j = 0u32;
            while j < k {
                if let Some(m) = live_material(&*mm, j) {
                    f(m);
                }
                j += 1;
            }
        }
        i += 1;
    }
}

/// What the occupant shadow builder fetches from outside the occupants. The real one is [`LiveShadowEnv`].
pub trait ShadowEnv {
    /// Gets the model instance ID for an occupant at the given zoom, rotation, orientation and flag, returning its type and group.
    #[allow(clippy::too_many_arguments)]
    fn model_instance_id(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rot: i32,
        orient: i32,
        is_active: bool,
        ty: &mut u32,
        group: &mut u32,
    ) -> u32;
    /// Gets the model resource for `key` through `rm`, the resource manager, using the
    /// `ResModelInterface` interface id 0x9ad0e7e3.
    fn res_model(&self, key: &PersistResourceKey) -> Option<Rc<dyn ResModelInterface>>;
    fn view_scale(&self) -> f32;
    /// The render level of detail, read through the render properties.
    fn render_level(&self) -> i32;
    fn shadow_min_size(&self) -> f32;
    /// Finds the model transform for an occupant.
    fn find_model_transform(
        &self,
        holder: &dyn PropertyHolderInterface,
        use_rotation: bool,
        rotation: i32,
        pos: &[f32; 3],
        offset: Option<&[f32; 3]>,
        out: &mut Transform,
    );
    /// Transforms a bounding box in place by the given transform.
    fn transform_bounding_box(&self, t: &Transform, b: &mut BoundingBox);
    /// The vertex count: a u16 in the mesh's vertex buffer, reached through the mesh
    ///     pointer.
    fn mesh_vertex_count(&self, mesh: *mut ModelMesh) -> u32;
    /// Extracts the first n vertices' elements from a mesh's vertex data into the output: positions (element 0) and texture coordinates (element 7), using the vertex format.
    fn extract_elements(&self, mesh: *mut ModelMesh, n: u32, verts: &mut [Vector3], uvs: &mut [Vector2]);
    /// (+`0xa8)->GetView()` (slot 66) and GetOverlayManager(0) (slot 18) not null.
    fn has_shadow_target(&self) -> bool;
    /// Adds a shadow via the overlay manager (slot 11).
    fn add_shadow(
        &self,
        tex: Option<&TextureBindingRef>,
        n: i32,
        verts: &[Vector3],
        uvs: &[Vector2],
        bbox: &BoundingBox,
        t: &Transform,
    ) -> i32;
    /// This exists only in Avenue: what `find_model_transform(holder, use_rotation, ..)` reads
    /// besides its arguments, as a memo key for [`ModelMaker::port_emit_shadow`]: `None` = not
    /// memoizable (the default; the live env answers `None` for a ground-following model).
    fn port_transform_memo_key(&self, _holder: &dyn PropertyHolderInterface, _use_rotation: bool) -> Option<u32> {
        None
    }
    /// Whether the shadow may come from, and go to, the per-occupant cache (live play keeps one per occupant); a
    /// neighbouring tile's occupants always make theirs afresh.
    fn use_occupant_cache(&self) -> bool {
        true
    }
}

struct LiveShadowEnv<'a> {
    mm: &'a ModelMaker,
}

impl LiveShadowEnv<'_> {
    fn overlay_manager(&self) -> Option<Rc<dyn OverlayManagerInterface>> {
        let t = self.mm.terrain.borrow().clone().expect("+0xa8 spTerrain");
        t.get_view()?.get_overlay_manager(TerrainViewOverlayManagerType(0))
    }
}

/// The vertex count of a shadow mesh, read from the mesh's vertex array. The port previously read a raw field of its own vertex array struct, whose layout differs and always gave 0, so no shadow was ever added (B0349). The array is now reached through its `Arc` (`res_mesh_of`). A mesh without a vertex array has 0 vertices.
pub fn shadow_mesh_vertex_count(mesh: *mut ModelMesh) -> u32 {
    ::av_scene3d::draw_context::res_mesh_of(mesh).vertices.map_or(0, |va| u32::from(va.count))
}

/// Positions (element 0) and texture coordinates (element 7) of the first n vertices of the mesh's vertex array.
pub fn shadow_mesh_elements(mesh: *mut ModelMesh, n: u32, verts: &mut [Vector3], uvs: &mut [Vector2]) {
    use graphic::simgl_help::vertex_format::extract_elements;
    let va = ::av_scene3d::draw_context::res_mesh_of(mesh).vertices.expect("cS3DMesh without vertex array (+0x00)");
    let f = |b: &[u8], i: usize| f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().expect("4 bytes"));
    let mut dv = vec![0u8; n as usize * 12];
    extract_elements(n, &va.data, &mut dv, va.format, 0, 0);
    for (i, v) in verts.iter_mut().take(n as usize).enumerate() {
        *v = Vector3 { x: f(&dv, i * 3), y: f(&dv, i * 3 + 1), z: f(&dv, i * 3 + 2) };
    }
    let mut du = vec![0u8; n as usize * 8];
    extract_elements(n, &va.data, &mut du, va.format, 7, 0);
    for (i, t) in uvs.iter_mut().take(n as usize).enumerate() {
        *t = Vector2 { x: f(&du, i * 2), y: f(&du, i * 2 + 1) };
    }
}

impl ShadowEnv for LiveShadowEnv<'_> {
    fn model_instance_id(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rot: i32,
        orient: i32,
        is_active: bool,
        ty: &mut u32,
        group: &mut u32,
    ) -> u32 {
        ::av_networks::model_maker_utility::get_model_instance_id_occupant(
            &**occ,
            zoom,
            rot,
            orient,
            is_active,
            Some(ty),
            Some(group),
        )
    }
    fn res_model(&self, key: &PersistResourceKey) -> Option<Rc<dyn ResModelInterface>> {
        LiveAddModelEnv { mm: self.mm }.res_model(key)
    }
    fn view_scale(&self) -> f32 {
        LiveAddModelEnv { mm: self.mm }.view_scale()
    }
    fn render_level(&self) -> i32 {
        ctx().render_properties().int_value((0x398 - 0x38) / 72)
    }
    fn shadow_min_size(&self) -> f32 {
        ctx().render_properties().float_value((0x230 - 0x38) / 72)
    }
    fn find_model_transform(
        &self,
        holder: &dyn PropertyHolderInterface,
        use_rotation: bool,
        rotation: i32,
        pos: &[f32; 3],
        offset: Option<&[f32; 3]>,
        out: &mut Transform,
    ) {
        self.mm.find_model_transform(holder, use_rotation, rotation, pos, offset, out);
    }
    fn transform_bounding_box(&self, t: &Transform, b: &mut BoundingBox) {
        av_iface::services::ctx().view_utility_statics().transform_bounding_box(t, b);
    }
    fn mesh_vertex_count(&self, mesh: *mut ModelMesh) -> u32 {
        shadow_mesh_vertex_count(mesh)
    }
    fn extract_elements(&self, mesh: *mut ModelMesh, n: u32, verts: &mut [Vector3], uvs: &mut [Vector2]) {
        shadow_mesh_elements(mesh, n, verts, uvs);
    }
    fn has_shadow_target(&self) -> bool {
        self.overlay_manager().is_some()
    }
    fn add_shadow(
        &self,
        tex: Option<&TextureBindingRef>,
        n: i32,
        verts: &[Vector3],
        uvs: &[Vector2],
        bbox: &BoundingBox,
        t: &Transform,
    ) -> i32 {
        let om = self.overlay_manager().expect("GetOverlayManager(0)");
        // The overlay manager as the struct: its shadow entry takes the binding as an Option,
        // which the interface method does not.
        let om = ::av_terrain::overlay_manager::OverlayManager::concrete(&om).expect("cSTEOverlayManager");
        let b = tex.map(|b| Rc::new(b.add_ref()));
        om.add_shadow_impl(b, n, verts, uvs, bbox, t).cast_signed()
    }
    /// Memo key for the model transform. The follow-ground property (terrain and network normals) is never memoized. Without `use_rotation`, the view yaw's bits form the key. With `use_rotation`, nothing else is used and the key is 0.
    fn port_transform_memo_key(&self, holder: &dyn PropertyHolderInterface, use_rotation: bool) -> Option<u32> {
        let mut follow = false;
        prop_bool(holder, 0x69f1_4d33, &mut follow);
        if follow {
            return None;
        }
        if use_rotation {
            return Some(0);
        }
        Some(LiveTransformQueries { mm: self.mm, net: RefCell::new(None) }.view_yaw().to_bits())
    }
}

impl ModelMaker {
    /// Removes an occupant's models. When the internal flag is clear and the occupant's type passes the filter, terrain hiding is cleared for its cells. Then, for a placeable object, all its models are removed. Always returns true.
    pub fn remove_models(&self, occ: &Rc<dyn OccupantInterface>, kind: u32) -> bool {
        // The filter is only read here: borrowed for the check, no `Rc` clone per occupant, and the
        // borrow ends before the terrain hiding runs.
        if self.suppress_terrain_hiding() == 0 {
            let included = {
                let f = self.shadow_types_filter.borrow();
                let f = f.as_ref().expect("+0x88 filtro (CreateOccupantFilters)");
                OccupantFilterInterface::is_occupant_type_included(&**f, kind)
            };
            if included {
                self.do_terrain_hiding_for_occupant_cells(&**occ, kind, false);
            }
        }
        let Some(po) = occ.get_placeable_object() else { return true };
        po.remove_all();
        true
    }

    /// Occupant destroyed: types outside the filter do nothing. Otherwise, without the deferral flag, models are removed now. With it, the occupant is queued as a deferred operation of kind 2.
    pub fn do_occupant_destroyed(&self, occ: &Rc<dyn OccupantInterface>, _flag: bool, kind: u32) {
        let f = self.model_types_filter.borrow().clone().expect("+0x80 filtro (CreateOccupantFilters)");
        if !OccupantFilterInterface::is_occupant_type_included(&*f, kind) {
            return;
        }
        if self.defer_count() == 0 {
            self.remove_models(occ, kind);
        } else {
            self.deferred.borrow_mut().push(DeferredOccupantOperation::new(Some(occ), 2));
        }
    }

    /// Applies a lot state to the occupant using the live environment; see [`Self::apply_lot_state_effect_with`]. `_kind` is unused.
    pub fn apply_lot_state_effect(&self, occ: &Rc<dyn OccupantInterface>, _kind: u32, state: u32) -> bool {
        self.apply_lot_state_effect_with(&LiveLotStateEnv { mm: self }, occ, state)
    }

    /// Applies a lot state to an occupant's placeable object. Does nothing if the placeable's property 0x9f00e59 is non-zero. Otherwise, by state:
    /// - 2..=6: ensures the dynamic texture for the state exists, rebuilding it with index 0/1/4/2/3 if missing. If it is still missing, falls through to erase. With models, on each material: 2 layers, layer 1 set to the texture, field values 2 and 1, the render property's u32 value, bytes 0x01010303. Always calls ChangeModels(occ, 0x278128a0, 2).
    /// - 0: lit check via `IsLit` of the building, the network, or for a prop (property 0x4a9f188b) the lot's building at the center of the cells. If lit and the texture binding factory is available: for each material with a texture on layer 0 (1 layer), releases layer 1, looks up the night binding for layer 0 and, if the instance is nonzero, the instance-keyed lookup. A found binding gives 2 layers, id and texture of layer 1, u16 values 2 and 0, float 1.0, bytes 0x202. Any finding calls ChangeModels(occ, 0x278128a0, 2) and ends. Otherwise, falls through to erase.
    /// - erase: on each material with 2+ layers, drops to 1 layer and releases the texture of layer 1. If anything changed, calls ChangeModels(occ, 0x278128a0, 2).
    ///   Always returns true.
    pub fn apply_lot_state_effect_with(
        &self,
        env: &dyn LotStateEnv,
        occ: &Rc<dyn OccupantInterface>,
        state: u32,
    ) -> bool {
        let placeable = occ.get_placeable_object();
        let mut l153 = 0u8;
        let holder = occ.as_property_holder().expect("AsPropertyHolder (the original does not test)");
        prop_u8(&*holder, 0x09f0_0e59, &mut l153);
        if l153 != 0 {
            return true;
        }
        let po = || placeable.clone().expect("GetPlaceableObject (the original does not test)");
        let clear = match state {
            0 => !self.apply_lit_state(env, occ, &po()),
            2..=6 => {
                // Maps each state to its dynamic texture field and rebuild index.
                let (field, rebuild) = match state {
                    2 => (0usize, 0),
                    3 => (1, 1),
                    4 => (4, 4),
                    5 => (2, 2),
                    _ => (3, 3),
                };
                let mut tex = self.textures.borrow()[field].clone();
                if tex.is_none() {
                    env.rebuild_dynamic_texture(rebuild);
                    tex = self.textures.borrow()[field].clone();
                }
                match tex {
                    None => true,
                    Some(t) => {
                        let t = t.clone();
                        let p = po();
                        let count = p.get_model_count().cast_unsigned();
                        if count != 0 {
                            let strength = env.dynamic_texture_strength();
                            for_each_material(&p, count, |m| {
                                m.layer_count = 2;
                                m.layers[1].binding = Some((*t).clone());
                                m.layers[1].b14 = 2;
                                m.layers[1].b16 = 1;
                                m.layers[1].scale = f32::from_bits(strength);
                                m.layers[1].bytes = 0x0101_0303u32.to_le_bytes();
                            });
                        }
                        env.change_models(occ, 0x2781_28a0, 2);
                        false
                    }
                }
            }
            _ => true,
        };
        if clear {
            let p = po();
            let count = p.get_model_count().cast_unsigned();
            if count != 0 {
                let mut changed = false;
                for_each_material(&p, count, |m| {
                    if m.layer_count >= 2 {
                        m.layer_count = 1;
                        changed = true;
                        m.layers[1].binding = None;
                    }
                });
                if changed {
                    env.change_models(occ, 0x2781_28a0, 2);
                }
            }
        }
        drop(placeable);
        true
    }

    /// Lit-state handler for state 0. Returns true if models were changed, false if the caller should fall through to erase.
    pub fn apply_lit_state(
        &self,
        env: &dyn LotStateEnv,
        occ: &Rc<dyn OccupantInterface>,
        po: &Rc<dyn PlaceableObject3DInterface>,
    ) -> bool {
        let lit = if let Some(b) = occ.as_building_occupant() {
            b.is_lit()
        } else if let Some(n) = occ.as_network_occupant() {
            n.is_lit()
        } else if let Some(p) = occ.as_prop_occupant() {
            let h = occ.as_property_holder().expect("AsPropertyHolder (the original does not test)");
            let Some(prop) = h.get_property(0x4a9f_188b) else { return false };
            // The property value is read through the mutable accessor, because the
            //             original getter is not const.
            let v = prop.get_property_value_mut();
            // SAFETY: AsBool (slot 65) returns the address of the bool inside the live variant; `as_ref` maps a
            // null address to `None`, which reads as false.
            if !unsafe { v.as_bool().as_ref() }.copied().unwrap_or(false) {
                return false;
            }
            let po_occ = p.as_occupant().expect("AsOccupant (the original does not test)");
            let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
            po_occ.get_bounding_city_cells(&mut r);
            let lm = self.lot_manager.borrow().clone().expect("+0x98 spLotManager");
            let x = r.x2.wrapping_add(r.x1) >> 1;
            let z = r.y2.wrapping_add(r.y1) >> 1;
            let Some(lot) = lm.get_lot(x, z, false) else { return false };
            let Some(b) = lot.get_building() else { return false };
            b.is_lit()
        } else {
            return false;
        };
        if !lit {
            return false;
        }
        Self::apply_night_textures(env, occ, po)
    }

    /// Gives every material of the placeable object's models its night texture (the day texture's instance +
    /// 0x8000) as a second layer, and tells the models of a building they changed. Returns whether any material
    /// found a night texture. This is the texture half of [`Self::apply_lit_state`], for an occupant already known
    /// to be lit.
    pub fn apply_night_textures(
        env: &dyn LotStateEnv,
        occ: &Rc<dyn OccupantInterface>,
        po: &Rc<dyn PlaceableObject3DInterface>,
    ) -> bool {
        let Some(fac) = env.texture_binding_factory() else { return false };
        let count = po.get_model_count().cast_unsigned();
        if count == 0 {
            return false;
        }
        let mut any = false;
        for_each_material(po, count, |m| {
            if m.layer_count == 0 || m.layers[0].binding.is_none() {
                return;
            }
            m.layer_count = 1;
            m.layers[1].binding = None;
            let mut info = TextureBindingInfo::default();
            fac.get_binding_info(m.layers[0].binding.as_ref().unwrap(), &mut info);
            if info.instance == 0 {
                return;
            }
            let id = info.instance.wrapping_add(0x8000);
            let out = night_texture_binding(&*fac, &info, id);
            let ok = out.is_some();
            if ok {
                m.layer_count = 2;
                m.layers[1].texture_id = id;
                m.layers[1].binding = out.as_ref().map(|b| (**b).clone());
                m.layers[1].b14 = 2;
                m.layers[1].b15 = 0;
                m.layers[1].b16 = 0;
                m.layers[1].scale = 1.0;
                m.layers[1].bytes = 0x0202u32.to_le_bytes();
            }
            drop(out);
            any |= ok;
        });
        drop(fac);
        if !any {
            return false;
        }
        env.change_models(occ, 0x2781_28a0, 2);
        true
    }

    /// Routes a state change to the lot-state effect. Occupant types 0x8a13918a, 0xa823821e, 0xc772bf98, 0x278128a0 and 0x2a183167 pass their type along. Type 0x68fd0c69 is only handled if the foundation occupant's usage is 1, with no null check on the foundation query. Always returns true.
    pub fn apply_state_effect_to_models(&self, occ: &Rc<dyn OccupantInterface>, kind: u32, state: u32) -> bool {
        match kind {
            0x8a13_918a | 0xa823_821e | 0xc772_bf98 | 0x2781_28a0 | 0x2a18_3167 => {
                self.apply_lot_state_effect(occ, kind, state);
            }
            0x68fd_0c69 => {
                let f =
                    occ.as_foundation_occupant().expect("cISC4FoundationOccupant (the original does not test the QI)");
                if f.get_usage() == 1 {
                    self.apply_lot_state_effect(occ, kind, state);
                }
            }
            _ => {}
        }
        true
    }

    /// Applies a lot state change. Gets the lot's bounding rectangle and the unfiltered occupants in those cells from the occupant manager. For each occupant with a placeable object, applies the state effect to its models using its type.
    pub fn do_lot_state_changed(&self, lot: &dyn LotInterface, _a3: u32, state: u32) {
        let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut r);
        let p1 = [r.x1, r.y1];
        let p2 = [r.x2, r.y2];
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let om = self.occupant_manager.borrow().clone().expect("+0x70 spOccupantManager");
        om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&p1), Some(&p2), None, u32::MAX);
        for occ in &list {
            if occ.get_placeable_object().is_some() {
                let t = occ.get_type();
                self.apply_state_effect_to_models(occ, t, state);
            }
        }
    }

    /// Loads the network models of an occupant for a zoom and rotation. A power pole (type 0x2890d4de) is cast to the power-pole occupant and uses its own `GetModelInstances`, found through the class's QI constant `IID_SC4_POWER_POLE_OCCUPANT`. See [`Self::load_network_models_by`].
    pub fn load_network_models(&self, occ: &Rc<dyn OccupantInterface>, zoom: i32, rotation: i32) -> bool {
        use ::av_networks::power_line_occupant::PowerPoleOccupant;
        Self::load_network_models_by(&**occ, zoom, rotation, |out, n| {
            let p = PowerPoleOccupant::concrete(occ).expect("type 0x2890d4de is cSC4PowerPoleOccupant");
            p.get_model_instances(zoom, rotation, out, 10, n);
        })
    }

    /// Body of network model loading, with the pole's `GetModelInstances` injected (`pole(out, &count)`). Otherwise it queries the network occupant interface (0xa821ef94) and calls GetModelInstances(zoom, rot, out, 10, count). Each instance is passed to the placeable object (`AddModel`, with no null check on the placeable inside the loop) and then released. Returns count > 0.
    pub fn load_network_models_by(
        occ: &dyn OccupantInterface,
        zoom: i32,
        rotation: i32,
        pole: impl FnOnce(&mut [Option<Rc<dyn ModelInstanceInterface>>], &mut i32),
    ) -> bool {
        let mut out: [Option<Rc<dyn ModelInstanceInterface>>; 10] = Default::default();
        let mut n = 0i32;
        if occ.get_type() == 0x2890_d4de {
            pole(&mut out, &mut n);
        } else if let Some(net) = occ.as_network_occupant() {
            net.get_model_instances(zoom, rotation, &mut out, 10, &mut n);
        }
        Self::add_instances_to_placeable(occ, &mut out, n)
    }

    /// Common tail of network and underground-connection model loading: gets the placeable object (`AddRef`), calls `AddModel` and Release for each of the `n` instances, releases the placeable. Returns n > 0.
    fn add_instances_to_placeable(
        occ: &dyn OccupantInterface,
        out: &mut [Option<Rc<dyn ModelInstanceInterface>>],
        n: i32,
    ) -> bool {
        let po = occ.get_placeable_object();
        let mut i = 0i32;
        while i < n {
            let m = out[i.wrap::<usize>()].take();
            po.as_ref().expect("placeable object (the original does not test it in the loop)").add_model(m.as_ref());
            drop(m);
            i += 1;
        }
        drop(po);
        n > 0
    }

    /// Loads underground connection models. Types 0x2a183167 and 0x8a13918a (`GetType` is called up to twice) call the occupant's GetModelInstances(zoom, rot, out, 10, count) through the hook [`set_underground_connection_models_hook`], then run the common tail.
    pub fn load_underground_connection_models(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rotation: i32,
    ) -> bool {
        let mut out: [Option<Rc<dyn ModelInstanceInterface>>; 10] = Default::default();
        let mut n = 0i32;
        if occ.get_type() == 0x2a18_3167 || occ.get_type() == 0x8a13_918a {
            let h = UNDERGROUND_CONNECTION_MODELS.with(|c| c.borrow().clone());
            match h {
                Some(h) => h(occ, zoom, rotation, &mut out, 10, &mut n),
                None => underground_connection_get_model_instances(occ, &mut out, &mut n),
            }
        }
        Self::add_instances_to_placeable(&**occ, &mut out, n)
    }

    /// Creates the occupant shadow using the real environment; see [`Self::create_occupant_shadow_with`].
    pub fn create_occupant_shadow(&self, occ: &Rc<dyn OccupantInterface>, zoom: i32, rotation: i32) -> i32 {
        let _perf = crate::port_zoom_perf::span(crate::port_zoom_perf::Bucket::Shadow);
        self.create_occupant_shadow_with(&LiveShadowEnv { mm: self }, occ, zoom, rotation)
    }

    /// Body of occupant shadow creation. Returns 0 without `AsPropertyHolder`, or when the bool property 0x029244db is true.
    /// Orientation (`v11`): building (QI 0x87dda3a9) uses `GetOrientation`, or 0 when property 0xea3209f9 is true. A prop (QI 0xe9793a65) only counts with a render level >= 3 and property 0x8a5e5db8 true (`GetOrientation`), otherwise 0. Flora (QI 0xc83dd057) uses `GetOrientation`. Any other occupant counts only if it is a pole (`GetType` 0x2890d4de, orientation 0).
    /// With HasProperty(0xe83a081d) as `flag`, going from `zoom` downwards: GetModelInstanceID(occ, zoom, (rot + 1) % 4, v11, flag) on the key {0x5ad0e817, 0xbadb57f1}. With an id, it loads the 3D model resource (`GetResource` 0x9ad0e7e3) and GetMeshAndMaterial(0). With meshes (level > 3 or only one mesh) it calls `GetModelBounds`: if (max.y - min.y) times the view scale is below the render properties' minimum, there is no shadow (0); otherwise there is one. Without an id, model or mesh, it tries the lower zoom.
    /// The shadow: identity transform, `GetPosition`, FindModelTransform(flag, v11, pos), a 90-degree turn about x (constants 4.371139e-8f / -4.371139e-8f), flags +0 += 1 and +1 |= 4, and the model's box through `TransformBoundingBox`. Per mesh with a material and 3+ vertices, it takes positions (element 0) and UVs (element 7) from `ExtractElements`, the texture of layer 0, and calls `AddShadow` on overlay manager 0 of the terrain view with the transformed box (level >= 5) or the occupant's `GetBoundingBox`. An id != -1 goes to the placeable's `AddOverlay`. Returns 1 when a shadow was made.
    pub fn create_occupant_shadow_with(
        &self,
        env: &dyn ShadowEnv,
        occ: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rotation: i32,
    ) -> i32 {
        let Some(holder) = occ.as_property_holder() else { return 0 };
        let mut b = false;
        let found = prop_bool(&*holder, 0x0292_44db, &mut b);
        if b && found {
            return 0;
        }
        let building = occ.as_building_occupant();
        let orientation: i32;
        if let Some(bo) = &building {
            orientation = bo.get_orientation();
            let mut b2 = false;
            let found = prop_bool(&*holder, 0xea32_09f9, &mut b2);
            if b2 && found {
                return 0;
            }
        } else if let Some(p) = occ.as_prop_occupant() {
            if env.render_level() < 3 {
                return 0;
            }
            let mut b3 = false;
            let found = prop_bool(&*holder, 0x8a5e_5db8, &mut b3);
            if !(b3 && found) {
                return 0;
            }
            orientation = p.get_orientation().cast_signed();
            drop(p);
        } else if let Some(f) = occ.as_flora_occupant() {
            orientation = f.get_orientation();
        } else {
            if occ.get_type() != 0x2890_d4de {
                return 0;
            }
            orientation = 0;
        }
        let flag = holder.has_property(0xe83a_081d);
        let level = env.render_level();
        let mut bounds =
            BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } };
        let mut mm: Option<Rc<dyn MeshAndMaterialInterface>> = None;
        if zoom < 0 {
            return 0;
        }
        let rot = rotation.wrapping_add(1) % 4;
        // This exists only in Avenue, for Retina HiDPI level of detail: the shadow reads
        //         the same
        // model the occupant shows (`port_model_zoom`, the camera's zoom when off); same
        //         world-space
        // bounds at every zoom.
        let model_zoom = port_model_zoom(&**occ, zoom);
        // This exists only in Avenue: live play reuses what this occupant's shadow read
        //         from its model
        // at this zoom and rotation (see `PortOccupantModelCache`) when every input still
        //         matches; the
        // deterministic mode never gets here.
        let mut sig: Option<PortShadowSig> = None;
        if env.use_occupant_cache() && self.port_occupant_cache_on() {
            let (mut t, mut g) = (0x5ad0_e817u32, 0xbadb_57f1u32);
            let id0 = env.model_instance_id(occ, model_zoom, rot, orientation, flag, &mut t, &mut g);
            let s = (
                zoom,
                rotation,
                orientation,
                flag,
                level,
                env.view_scale().to_bits(),
                env.shadow_min_size().to_bits(),
                id0,
                t,
                g,
            );
            let hit = self.port_occupant_cache.borrow_mut().shadow(occ, &s);
            if let Some(src) = hit {
                return match src {
                    None => 0,
                    Some(src) => self.port_emit_shadow(env, occ, &*holder, flag, orientation, (zoom, rotation), &src),
                };
            }
            sig = Some(s);
        }
        let mut z = model_zoom;
        let mut res_kind;
        loop {
            let mut key = PersistResourceKey { type_id: 0x5ad0_e817, group_id: 0xbadb_57f1, instance_id: 0 };
            let (mut t, mut g) = (key.type_id, key.group_id);
            key.instance_id = env.model_instance_id(occ, z, rot, orientation, flag, &mut t, &mut g);
            key.type_id = t;
            key.group_id = g;
            res_kind = 4u8;
            if key.instance_id != 0 {
                if let Some(res) = env.res_model(&key) {
                    mm = None;
                    res.get_mesh_and_material(0, &mut mm);
                    if let Some(m) = &mm
                        && m.mesh_count() != 0
                        && (level > 3 || m.mesh_count() == 1)
                    {
                        res.get_model_bounds(&mut bounds);
                        let size = (bounds.max.y - bounds.min.y) * env.view_scale();
                        res_kind = if env.shadow_min_size() > size { 1 } else { 2 };
                    }
                }
                if res_kind != 4 {
                    break;
                }
            }
            let more = z > 0;
            z = z.wrapping_sub(1);
            if !more {
                if let Some(s) = sig {
                    self.port_occupant_cache.borrow_mut().put_shadow(occ, s, None);
                }
                return 0;
            }
        }
        if res_kind != 2 {
            if let Some(s) = sig {
                self.port_occupant_cache.borrow_mut().put_shadow(occ, s, None);
            }
            return 0;
        }
        let mut recorded: Vec<PortShadowMesh> = Vec::new();
        let mm = mm.expect("GetMeshAndMaterial");
        let mut t = identity_transform();
        let mut pos = [0.0f32; 3];
        occ.get_position(&mut pos);
        env.find_model_transform(&*holder, flag, orientation, &pos, None, &mut t);
        // 90-degree rotation about x (cos = 4.371139e-8f), with the operations in this exact order.
        const C6: f32 = 4.371139e-8;
        const C9: f32 = -4.371139e-8;
        let r = &mut t.rot.rows;
        let (t4, t10, t1c, tc, t18, t24) = (r[0].x, r[1].x, r[2].x, r[0].z, r[1].z, r[2].z);
        r[0].x = tc - t4 * C6;
        r[1].x = t18 - t10 * C6;
        r[2].x = t24 - t1c * C6;
        r[0].z = tc * C9 - t4;
        r[1].z = t18 * C9 - t10;
        r[2].z = t24 * C9 - t1c;
        t.flags |= 4;
        t.generation = t.generation.wrapping_add(1);
        let mut tb = bounds;
        env.transform_bounding_box(&t, &mut tb);
        let mut i = 0u32;
        while i < mm.mesh_count().cast_unsigned() {
            let mesh = mm.mesh_mut(i);
            let Some(mat) = live_material(&*mm, i) else {
                i += 1;
                continue;
            };
            if mat.layer_count != 0 {
                let n = env.mesh_vertex_count(mesh);
                if n >= 3 {
                    let mut verts = vec![Vector3 { x: 0.0, y: 0.0, z: 0.0 }; n as usize];
                    let mut uvs = vec![Vector2 { x: 0.0, y: 0.0 }; n as usize];
                    env.extract_elements(mesh, n, &mut verts, &mut uvs);
                    let tex = mat.layers[0].binding.clone();
                    if sig.is_some() {
                        recorded.push(PortShadowMesh { tex: tex.clone(), n, verts: verts.clone(), uvs: uvs.clone() });
                    }
                    if env.has_shadow_target() {
                        let mut ob = BoundingBox {
                            min: Vector3 { x: 1.0, y: 1.0, z: 1.0 },
                            max: Vector3 { x: 0.0, y: 0.0, z: 0.0 },
                        };
                        let (mut mn, mut mx) = ([0.0f32; 3], [0.0f32; 3]);
                        occ.get_bounding_box(&mut mn, &mut mx);
                        ob.min = Vector3 { x: mn[0], y: mn[1], z: mn[2] };
                        ob.max = Vector3 { x: mx[0], y: mx[1], z: mx[2] };
                        let bb = if env.render_level() >= 5 { &tb } else { &ob };
                        let id = env.add_shadow(tex.as_ref(), n.cast_signed(), &verts, &uvs, bb, &t);
                        if id != -1 {
                            let po =
                                occ.get_placeable_object().expect("GetPlaceableObject (the original does not test)");
                            po.add_overlay(id.cast_unsigned());
                        }
                    }
                    drop(tex);
                }
            }
            i += 1;
        }
        if let Some(s) = sig {
            let src = PortShadowSource { bounds, meshes: Rc::new(recorded) };
            self.port_occupant_cache.borrow_mut().put_shadow(occ, s, Some(src));
        }
        1
    }

    /// Second half of shadow creation (from `GetPosition` onwards) on a kept [`PortShadowSource`]: the same transform, boxes, `AddShadow` and `AddOverlay` calls per mesh as [`Self::create_occupant_shadow_with`], without asking the model again. Returns 1 when a shadow was made.
    /// The per-mesh reads (`has_shadow_target`, `render_level`, the occupant's bounding box, `GetPlaceableObject`) are done once: none of them is changed by `AddShadow` / `AddOverlay`, so every mesh sees the same values. Without a shadow target (or meshes) nothing observable happens, so the transform is not built either. The transform and transformed bounds are memoized on the cache entry (see [`PortShadowXform`]) for a stationary occupant.
    #[allow(clippy::too_many_arguments)]
    fn port_emit_shadow(
        &self,
        env: &dyn ShadowEnv,
        occ: &Rc<dyn OccupantInterface>,
        holder: &dyn PropertyHolderInterface,
        is_stationary: bool,
        orientation: i32,
        (zoom, rotation): (i32, i32),
        src: &PortShadowSource,
    ) -> i32 {
        if src.meshes.is_empty() || !env.has_shadow_target() {
            return 1;
        }
        let mut pos = [0.0f32; 3];
        occ.get_position(&mut pos);
        let pos_bits = pos.map(f32::to_bits);
        let extra = env.port_transform_memo_key(holder, is_stationary);
        let memo = extra.and_then(|x| {
            self.port_occupant_cache.borrow().shadow_xform(occ, zoom, rotation, pos_bits, is_stationary, orientation, x)
        });
        let (t, tb) = memo.unwrap_or_else(|| {
            let (t, tb) = port_shadow_transform(env, holder, is_stationary, orientation, &pos, &src.bounds);
            if let Some(x) = extra {
                let memo = PortShadowXform {
                    pos: pos_bits,
                    flag: is_stationary,
                    v11: orientation,
                    extra: x,
                    t: t.clone(),
                    tb,
                };
                self.port_occupant_cache.borrow_mut().put_shadow_xform(occ, zoom, rotation, memo);
            }
            (t, tb)
        });
        let ob;
        let bb = if env.render_level() >= 5 {
            &tb
        } else {
            let (mut mn, mut mx) = ([0.0f32; 3], [0.0f32; 3]);
            occ.get_bounding_box(&mut mn, &mut mx);
            ob = BoundingBox {
                min: Vector3 { x: mn[0], y: mn[1], z: mn[2] },
                max: Vector3 { x: mx[0], y: mx[1], z: mx[2] },
            };
            &ob
        };
        let mut po = None;
        for m in src.meshes.iter() {
            let id = env.add_shadow(m.tex.as_ref(), m.n.cast_signed(), &m.verts, &m.uvs, bb, &t);
            if id != -1 {
                po.get_or_insert_with(|| {
                    occ.get_placeable_object().expect("GetPlaceableObject (the original does not test)")
                })
                .add_overlay(id.cast_unsigned());
            }
        }
        1
    }

    /// Adds a model for an occupant using the real environment; see [`Self::add_model_with`].
    pub fn add_model(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        key: &PersistResourceKey,
        zoom: i32,
        rotation: i32,
        is_night: bool,
        pos: &[f32; 3],
        offset: Option<&[f32; 3]>,
    ) -> Option<Rc<dyn ModelInstanceInterface>> {
        self.add_model_with(&LiveAddModelEnv { mm: self }, occ, key, zoom, rotation, is_night, pos, offset)
    }

    /// Body of `AddModel`. Model class (0 = 0xea123c65) 0xaa123bf9 or 0xea123be1 is an animated model (`AsModelInstance`, `SetZoomAndRotation`, SetAutoFrameRate(0.01f) and, with property 0x6a9edd07, `SetPlayMode` of the u8). 0xaa123bf9 also turns on `flag`. Without an instance, the key becomes {0x5ad0e817, 0xbadb57f1, instance}.
    /// Otherwise it loads the 3D model resource of the key (retrying with the 3D key if that failed and wasn't already the 3D key). With a model, the largest side of the box (dx, dy, dz, compared with strict `>`) times the view scale is checked against the render properties' minimum: below it, the resource is released and the result is `None`; otherwise GetModelInstance(0).
    /// Without an instance: if the ignore-missing-data option is on and property 0x6a871b82 is absent, nothing is added (`None`); otherwise CreatePlaceHolderModelInstance(zoom, rotation, rot, flag) is used.
    /// With an instance: identity transform, FindModelTransform(flag, rot, pos, offset), `SetTransform`; if the occupant has flag 0x10, SetProperties(GetProperties & 1); then SetOwner(occ) and `AddModel` on `GetOrCreatePlaceableObject` (no null check). The `zoom` argument (p4) is unused.
    #[allow(clippy::too_many_arguments)]
    pub fn add_model_with(
        &self,
        env: &dyn AddModelEnv,
        occ: &Rc<dyn OccupantInterface>,
        key: &PersistResourceKey,
        _zoom: i32,
        rotation: i32,
        is_flag_on: bool,
        pos: &[f32; 3],
        offset: Option<&[f32; 3]>,
    ) -> Option<Rc<dyn ModelInstanceInterface>> {
        // A NaN, infinite or absurdly distant position cannot be placed in the world; nothing is added.
        if !position_is_placeable(pos) || offset.is_some_and(|o| !position_is_placeable(o)) {
            return None;
        }
        let mut flag = is_flag_on;
        let mut l56: Option<Rc<dyn ModelInstanceInterface>> = None;
        let model_class = env.model_class(occ);
        let prop_holder = occ.as_property_holder();
        let mut l64: Option<Rc<dyn ResModelInterface>> = None;
        let mut l80 = *key;
        let class_id = if model_class != 0 { model_class } else { 0xea12_3c65 };
        let mut have = false;
        if class_id == 0xaa12_3bf9 || class_id == 0xea12_3be1 {
            if let Some(anim) = env.animated_model(&l80) {
                l56 = anim.as_model_instance();
                anim.set_zoom_and_rotation(self.new_zoom.get(), self.new_rotation());
                anim.set_auto_frame_rate(0.01);
                let h = prop_holder.as_ref().expect("AsPropertyHolder (the original does not test)");
                if h.has_property(0x6a9e_dd07) {
                    let mut m = 0u8;
                    prop_u8(&**h, 0x6a9e_dd07, &mut m);
                    anim.set_play_mode(i32::from(m));
                }
            }
            flag |= class_id == 0xaa12_3bf9;
            if l56.is_some() {
                have = true;
            } else {
                l80.type_id = 0x5ad0_e817;
                l80.group_id = 0xbadb_57f1;
            }
        }
        if !have {
            l64 = env.res_model(&l80);
            if l64.is_none() && (l80.type_id != 0x5ad0_e817 || l80.group_id != 0xbadb_57f1) {
                l80.type_id = 0x5ad0_e817;
                l80.group_id = 0xbadb_57f1;
                l64 = env.res_model(&l80);
            }
            if let Some(res) = l64.as_ref() {
                // The box starts as (1, 1, 1, 0), with the last field set to 0.
                let mut b =
                    BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } };
                res.get_model_bounds(&mut b);
                let d = [b.max.x - b.min.x, b.max.y - b.min.y, b.max.z - b.min.z];
                let mut m = if d[1] > d[0] { d[1] } else { d[0] };
                if d[2] > m {
                    m = d[2];
                }
                let size = m * env.view_scale();
                let min = env.min_model_size();
                if min > size {
                    drop(l64.take());
                    return None;
                }
                // This exists only in Avenue: live play gives the occupant back
                //                 the instance it had for
                // this resource (restored to pristine); otherwise, and always in
                //                 the deterministic mode,
                // the original's model instance 0.
                let cache_on = env.use_occupant_cache() && self.port_occupant_cache_on();
                let key3 = (l80.type_id, l80.group_id, l80.instance_id);
                l56 = if cache_on { self.port_occupant_cache.borrow_mut().take(occ, res, key3) } else { None };
                if l56.is_none() {
                    res.get_model_instance(0, &mut l56);
                    if cache_on && let Some(m) = &l56 {
                        self.port_occupant_cache.borrow_mut().note_fresh(m, res, key3);
                    }
                }
            }
            if l56.is_none() {
                let skip = self.ignore_missing_model_bugs() != 0
                    && !prop_holder
                        .as_ref()
                        .expect("AsPropertyHolder (the original does not test)")
                        .has_property(0x6a87_1b82);
                if !skip {
                    l56 = env.place_holder(occ, self.new_zoom.get(), self.new_rotation(), rotation, flag);
                }
                if l56.is_none() {
                    drop(l64.take());
                    return None;
                }
            }
        }
        let m = l56.clone().expect("instance");
        let mut t = identity_transform();
        let h = prop_holder.as_ref().expect("AsPropertyHolder (the original does not test)");
        env.find_model_transform(&**h, flag, rotation, pos, offset, &mut t);
        m.set_transform(&t);
        if occ.is_flag_set(0x10) {
            let p = m.get_properties();
            m.set_properties(p & 1);
        }
        let owner = av_iface::occupant_handle(occ.clone());
        m.set_owner(Some(&owner));
        let po = occ.get_or_create_placeable_object().expect("GetOrCreatePlaceableObject (the original does not test)");
        po.add_model(Some(&m));
        drop(po);
        drop(l64);
        l56
    }
}

/// The largest coordinate magnitude, in meters, a model may be placed at. A city is a few kilometers
/// across and props, effects, bridges, clouds and planes sit within a small multiple of that, so this
/// only rejects corrupt values.
const MAX_MODEL_COORDINATE: f32 = 1.0e6;

/// Whether every component is finite and within [`MAX_MODEL_COORDINATE`].
fn position_is_placeable(p: &[f32; 3]) -> bool {
    p.iter().all(|c| c.is_finite() && c.abs() <= MAX_MODEL_COORDINATE)
}

/// The `background_loader` field as the `RefCell<ModelBackgroundLoader>` that the
/// post-city-init step holds.
fn background_loader(loader: &BackgroundLoader) -> &RefCell<ModelBackgroundLoader> {
    loader
}

/// Initialises the background loader for this model maker (see `model_background_loader.rs`).
fn model_background_loader_init(loader: &BackgroundLoader, mm: &ModelMaker) {
    let me = mm.me.borrow().upgrade().expect("cSC4ModelMaker num Rc (SC4ModelMaker::new_rc)");
    background_loader(loader).borrow_mut().init(&me);
    // This exists only in Avenue: during live play, the renderer's city-load prebuild drives
    //     this loader.
    if !framework::clock::deterministic() {
        crate::model_background_loader::set_port_live_loader(Some(loader));
    }
}

/// Starts background loading for a zoom, rotation, rectangle and point (see `model_background_loader.rs`).
fn model_background_loader_start(
    loader: &BackgroundLoader,
    zoom: i32,
    rotation: i32,
    rect: GridRect<i32>,
    focus: GridPoint<i32>,
) {
    background_loader(loader).borrow_mut().start_loading_for_zoom_and_rotation(zoom, rotation, &rect, &focus);
}

/// Cancels all pending load tasks of the background loader (see `model_background_loader.rs`).
fn model_background_loader_cancel_all(loader: &BackgroundLoader) {
    background_loader(loader).borrow_mut().cancel_all_load_tasks();
}

/// The view filter information doubles as the occupant filter. It has no methods of its own; the object is the filter itself (the realistic occupant filter), which is stored as `Rc<dyn OccupantFilterInterface>` inside the `Rc<dyn Any>`.
fn view_filter_occupant_filter(info: &Rc<ViewFilterInformation>) -> Rc<dyn OccupantFilterInterface> {
    info.clone()
}

/// Checks whether an occupant is included by the view filter information (`view_filter_info`).
fn view_filter_includes(info: &Rc<ViewFilterInformation>, occ: &Rc<dyn OccupantInterface>) -> bool {
    view_filter_occupant_filter(info).is_occupant_included(Some(occ))
}

/// What the post-city-init step reads outside `this` with no accessor in the port: the named-value
/// lookup of the framework's command line, the zoom and rotation of the view utilities, and what
/// the model load rect update reads from it.
pub struct PostCityInitEnv<'a> {
    /// GetNamedValue(nome, &valor, true): `None` = false.
    pub named_value: &'a dyn Fn(&str) -> Option<String>,
    /// The view utilities' zoom and rotation; `None` = null.
    pub view_zoom_rotation: Option<(i32, i32)>,
    /// What [`ModelMaker::update_model_load_rect_with`] receives.
    pub load_view: Option<&'a ModelLoadView>,
    /// `SL::ATM()`.
    pub atm: ::av_effects::dynamic_particle_effect::AtmSource<'a>,
}

impl ModelMaker {
    fn filter80_includes(&self, kind: u32) -> bool {
        let f = self.model_types_filter.borrow().clone().expect("+0x80 filtro (CreateOccupantFilters)");
        OccupantFilterInterface::is_occupant_type_included(&*f, kind)
    }

    fn filter88_includes(&self, kind: u32) -> bool {
        let f = self.shadow_types_filter.borrow().clone().expect("+0x88 filtro (CreateOccupantFilters)");
        OccupantFilterInterface::is_occupant_type_included(&*f, kind)
    }

    fn view_filter(&self) -> Rc<ViewFilterInformation> {
        self.view_filter_info.borrow().clone().expect("+0x78 cSC4ViewFilterInformation (the original does not test)")
    }

    /// Queues a `DeferredOccupantOperation`, as the `DoOccupant*` methods do while deferral is active.
    fn defer(&self, occ: &Rc<dyn OccupantInterface>, op: u32) {
        self.deferred.borrow_mut().push(DeferredOccupantOperation::new(Some(occ), op));
    }

    /// The occupants of `occupant_manager`, looked up by occupant manager cells, with the filter
    /// and the mask -1.
    fn occupants_in(
        &self,
        a: Option<&[i32; 2]>,
        b: Option<&[i32; 2]>,
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> Vec<Rc<dyn OccupantInterface>> {
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let om = self.occupant_manager.borrow().clone().expect("+0x70 spOccupantManager");
        om.get_occupants_by_occupant_manager_cells_filter(&mut list, a, b, filter, u32::MAX);
        list
    }

    /// The common tail of the zoom-and-rotation change and the view-filter change: terrain hiding
    /// for cells on the whole map ({0, 0, `terrain_width` - 1, `terrain_height` - 1}, false) and a
    /// terrain redisplay (false, false, `rect48`, 0) on `terrain`.
    fn rehide_whole_map(&self) {
        let r = GridRect {
            x1: 0,
            y1: 0,
            x2: self.terrain_width().wrapping_sub(1),
            y2: self.terrain_height().wrapping_sub(1),
        };
        self.do_terrain_hiding_for_cells(&r, false);
        self.terrain.borrow().as_ref().expect("+0xa8 cISTETerrain").redisplay_terrain_rect(
            false,
            false,
            &self.rect48(),
            0,
        );
    }

    /// Loads the models of an occupant for a zoom and rotation. Night flag = HasProperty(0xe83a081d). The position is the occupant's (+0.2f in y for foundations 0x68fd0c69). `GetOccupantOrientationAndState` and `GetAllModelInstanceIDs` give the ids plus 3 offset floats per model, with type/group of the key. Each non-null id becomes an `AddModel` (null offset if all three are 0.0). The result is whether the FIRST model got in.
    /// With a model: a building (0x278128a0), only for the first model, queries QI 0x87dda3a9 and, if there is no foundation at positions 2 and 1 of the lot developer, calls `AddBuildingFoundation` when `IsLotObjectFoundationRequired`; properties |= 0x40. Flora (0x74758926): |= 0x80. Prop (0xa823821e): |= 0x20, or (& ~0x23) | 0x22 with HasProperty(0x4a70d491). If the u8 property 0xe9f0fa86 is non-null, bit 2 of byte 0 of the draw attributes is turned on.
    pub fn load_models_common(&self, occ: &Rc<dyn OccupantInterface>, zoom: i32, rotation: i32, kind: u32) -> bool {
        self.load_models_into(occ, zoom, rotation, kind, &self.live_world(), &mut |_| {})
    }

    /// The world the open city's occupants are placed in: the game's own model environment and lot developer.
    #[must_use]
    pub fn live_world(&self) -> LiveWorld<'_> {
        LiveWorld { env: LiveAddModelEnv { mm: self } }
    }

    /// The body of [`Self::load_models_common`] for any [`PlacementWorld`]: the same model ids, the same calls in
    /// the same order, with the models made through the world's environment. Every model that gets in is also
    /// handed to `sink` once its properties are set; the open city's path hands it to nothing.
    pub fn load_models_into(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rotation: i32,
        kind: u32,
        world: &dyn PlacementWorld,
        sink: &mut dyn FnMut(&Rc<dyn ModelInstanceInterface>),
    ) -> bool {
        let env = world.add_model_env();
        let holder = occ.as_property_holder().expect("AsPropertyHolder (the original does not test)");
        let night = holder.has_property(0xe83a_081d);
        let mut pos = [0.0f32; 3];
        occ.get_position(&mut pos);
        if kind == 0x68fd_0c69 {
            pos[1] += 0.2f32;
        }
        let mut state = 0u32;
        let mut orientation = 0i32;
        ::av_networks::model_maker_utility::get_occupant_orientation_and_state(&**occ, &mut state, &mut orientation);
        let mut ids: Vec<u32> = vec![0; 4];
        let mut offsets: Vec<f32> = vec![0.0; 12];
        let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        let (mut t, mut g) = (0u32, 0u32);
        // This exists only in Avenue, for Retina HiDPI level of detail: the model ids of
        // `port_model_zoom` (the camera's zoom when off).
        ::av_networks::model_maker_utility::get_all_model_instance_ids_occupant(
            &mut ids,
            Some(&mut offsets),
            &**occ,
            port_model_zoom(&**occ, zoom),
            rotation,
            orientation,
            night,
            state,
            Some(&mut t),
            Some(&mut g),
        );
        key.type_id = t;
        key.group_id = g;
        let n = ids.len().trunc::<i32>();
        if n <= 0 {
            return false;
        }
        let mut result = false;
        for i in 1..=n {
            let id = ids[(i - 1).wrap::<usize>()];
            key.instance_id = id;
            if id == 0 {
                if i == 1 {
                    result = false;
                }
            } else {
                let b = (3 * (i - 1)).wrap::<usize>();
                let off = [offsets[b], offsets[b + 1], offsets[b + 2]];
                let m = if off[2] == 0.0 && off[0] == 0.0 && off[1] == 0.0 {
                    self.add_model_with(env, occ, &key, zoom, orientation, night, &pos, None)
                } else {
                    self.add_model_with(env, occ, &key, zoom, orientation, night, &pos, Some(&off))
                };
                let added = if i == 1 { m.is_some() } else { result };
                result = added;
                if let Some(m) = m {
                    if kind == 0x2781_28a0 && i == 1 {
                        if world.foundation_rule() == FoundationRule::LotDeveloper
                            && let Some(b) = occ.as_building_occupant()
                        {
                            let fa0 = self.lot_developer.borrow().clone().expect("+0xa0 lot developer");
                            let ld = framework::object::role::<dyn LotDeveloperInterface, _>(&fa0)
                                .expect("+0xa0 cISC4LotDeveloper");
                            if ld.get_foundation_by_position(2, pos[0], pos[2]).is_none()
                                && ld.get_foundation_by_position(1, pos[0], pos[2]).is_none()
                                && ld.is_lot_object_foundation_required_occupant(Some(occ))
                            {
                                ld.add_building_foundation(Some(&b), 0);
                            }
                        }
                        let p = m.get_properties();
                        m.set_properties(p | 0x40);
                    } else if kind == 0x7475_8926 {
                        let p = m.get_properties();
                        m.set_properties(p | FLORA_MODEL_PROPERTY);
                    } else if kind == 0xa823_821e {
                        let p = m.get_properties();
                        let v = if holder.has_property(0x4a70_d491) {
                            (p & 0xffff_ffdcu32.cast_signed()) | 0x22
                        } else {
                            p | 0x20
                        };
                        m.set_properties(v);
                    }
                    let mut f67 = 0u8;
                    let h2 = occ.as_property_holder().expect("AsPropertyHolder (the original does not test)");
                    prop_u8(&*h2, 0xe9f0_fa86, &mut f67);
                    if f67 != 0 {
                        let mut a = m.get_draw_attributes();
                        a[0] |= 4;
                        m.set_draw_attributes(&mut a);
                    }
                    sink(&m);
                }
            }
        }
        result
    }

    /// Loads building models: `LoadModelsCommon` and, if it loaded, `CreateOccupantShadow`. Returns true.
    pub fn load_building_models(&self, occ: &Rc<dyn OccupantInterface>, zoom: i32, rotation: i32, kind: u32) -> bool {
        if !self.load_models_common(occ, zoom, rotation, kind) {
            return false;
        }
        self.create_occupant_shadow(occ, zoom, rotation);
        true
    }

    /// Loads flora models: `LoadModelsCommon` and, if it loaded, `CreateOccupantShadow`. Returns true. Same logic as `load_building_models`.
    pub fn load_flora_models(&self, occ: &Rc<dyn OccupantInterface>, zoom: i32, rotation: i32, kind: u32) -> bool {
        if !self.load_models_common(occ, zoom, rotation, kind) {
            return false;
        }
        self.create_occupant_shadow(occ, zoom, rotation);
        true
    }

    /// Loads prop models, only with `OccupantUsesBuildingStyleModels`: `LoadModelsCommon` and, if it loaded something, `CreateOccupantShadow`. Always returns true.
    pub fn load_prop_models(&self, occ: &Rc<dyn OccupantInterface>, zoom: i32, rotation: i32, kind: u32) -> bool {
        if !::av_networks::model_maker_utility::occupant_uses_building_style_models(&**occ) {
            return true;
        }
        if !self.load_models_common(occ, zoom, rotation, kind) {
            return true;
        }
        self.create_occupant_shadow(occ, zoom, rotation);
        true
    }

    /// Loads foundation models. With `FoundationOccupantUsesBuildingStyleModels` it is just
    /// `LoadModelsCommon`. Otherwise it creates a foundation model with texture ids from properties
    /// 0x68fcff37 and 0x68fcff38 (the value of each, null without the property) and sizes from
    /// properties 0xc911eda0 and 0xc911eda1 (16.0 without them); property 0x88fcc3e3 is read and
    /// discarded. Then it sets the model's world bounds from the occupant's bounding box with
    /// max.y + 0.2, adjusts the height to the terrain, sets the owner to occ, adds the model to the
    /// placeable object, and releases its reference. Always returns true.
    /// For safety, unlike the original game, the texture id setter reads 5 ids from the value; with
    /// fewer than 5 values the rest is 0 here, instead of reading past the variant's vector.
    pub fn load_foundation_models(&self, occ: &Rc<dyn OccupantInterface>, zoom: i32, rotation: i32, kind: u32) -> bool {
        if ::av_networks::model_maker_utility::foundation_occupant_uses_building_style_models(&**occ) {
            return self.load_models_common(occ, zoom, rotation, kind);
        }
        let ph = occ.as_property_holder().expect("AsPropertyHolder (the original does not test)");
        let ids = |id: u32| -> Option<[u32; 5]> {
            let v = ph.get_property(id)?.get_property_value_mut();
            if v.ref_uint32().is_null() {
                return None;
            }
            let values = v.uint32_values();
            let n = values.len().min(5);
            let mut out = [0u32; 5];
            out[..n].copy_from_slice(&values[..n]);
            Some(out)
        };
        let (mut w0, mut w1, mut l60) = (16.0f32, 16.0f32, 0f32);
        let t0 = ids(0x68fc_ff37);
        ::av_lib::property::PropertyHelp::get_property_value_float32(&*ph, 0xc911_eda0, &mut w0);
        let t1 = ids(0x68fc_ff38);
        ::av_lib::property::PropertyHelp::get_property_value_float32(&*ph, 0xc911_eda1, &mut w1);
        ::av_lib::property::PropertyHelp::get_property_value_float32(&*ph, 0x88fc_c3e3, &mut l60);
        let fm = ::av_lib::foundation_model::FoundationModelCom::new();
        fm.model.set_texture_ids(t0.as_ref(), t1.as_ref());
        fm.model.set_texture_world_size(w0, w1);
        let (mut mn, mut mx) = ([1.0f32, 1.0, 1.0], [0.0f32, 0.0, 0.0]);
        occ.get_bounding_box(&mut mn, &mut mx);
        mx[1] += 0.2;
        fm.model.set_world_bounds(&BoundingBox {
            min: Vector3 { x: mn[0], y: mn[1], z: mn[2] },
            max: Vector3 { x: mx[0], y: mx[1], z: mx[2] },
        });
        fm.model.adjust_height_to_terrain(true);
        let owner = av_iface::occupant_handle(occ.clone());
        fm.set_owner(Some(&owner));
        let po = occ.get_placeable_object().expect("GetPlaceableObject (the original does not test)");
        let m: Rc<dyn ModelInstanceInterface> = fm;
        po.add_model(Some(&m));
        true
    }

    /// Adds the models of an occupant. If its cells are outside the loaded rectangle, returns 0. Zoom/rotation masks are 1 << zoom / 1 << rot (or the all-zoom/all-rotation masks for the types that apply to all). It gets `GetOrCreatePlaceableObject` and the loader by type. With `flag`, the occupant's flag 4 and the view filter decide terrain hiding (when hiding is not disabled and the type is in the hiding set), then SetVisibility(true) and `SetOccupantAnimation`. A non-null highlight calls DoOccupantHilighted(occ, 0, highlight). At the end the masks are written on the placeable.
    pub fn add_models(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rotation: i32,
        kind: u32,
        with_hiding: bool,
    ) -> bool {
        let mut zoom_mask = 1i32.wrapping_shl(zoom.cast_unsigned());
        let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        occ.get_bounding_city_cells(&mut r);
        let cc = self.rect_cc();
        if r.x2 < cc.x1 || r.x1 > cc.x2 || r.y2 < cc.y1 || r.y1 > cc.y2 {
            return false;
        }
        let mut rot_mask = 1i32.wrapping_shl(rotation.cast_unsigned());
        let po = occ.get_or_create_placeable_object();
        let handled = match kind {
            0x497f_6d9d => {
                self.load_lot_base_texture_models(&**occ, zoom, rotation, kind);
                zoom_mask = self.zoom_mask();
                rot_mask = self.rotation_mask();
                true
            }
            0x2781_28a0 => {
                if self.load_building_models(occ, zoom, rotation, 0x2781_28a0) {
                    if let Some(b) = occ.as_building_occupant() {
                        self.do_building_completion_changed(&*b);
                    }
                    let mut c = 0u32;
                    if self.get_occupant_lot_condition(&**occ, &mut c) {
                        self.apply_lot_state_effect(occ, 0, c);
                    }
                    true
                } else {
                    false
                }
            }
            0x7475_8926 => self.load_flora_models(occ, zoom, rotation, 0x7475_8926),
            0x2a18_3167 | 0x8a13_918a => {
                let v = self.load_underground_connection_models(occ, zoom, rotation);
                self.apply_lot_state_effect(occ, 0, 0);
                v
            }
            0x895d_1169 => {
                let v = ::av_lib::lot_retaining_wall_occupant::LotRetainingWallOccupant::add_retaining_wall_models(
                    occ, true, false,
                );
                zoom_mask = self.zoom_mask();
                rot_mask = self.rotation_mask();
                v
            }
            0xc772_bf98 => {
                let v = self.load_network_models(occ, zoom, rotation);
                self.apply_lot_state_effect(occ, 0, 0);
                if let Some(n) = occ.as_network_occupant()
                    && !n.has_view_dependent_model()
                {
                    zoom_mask = self.zoom_mask();
                    rot_mask = self.rotation_mask();
                }
                v
            }
            0x6a11_bd2b => self.load_models_common(occ, zoom, rotation, 0x6a11_bd2b),
            0xa823_821e => {
                self.load_prop_models(occ, zoom, rotation, 0xa823_821e);
                if let Some(p) = occ.as_prop_occupant()
                    && p.get_prop_usage().trunc::<u8>() == 2
                {
                    let mut c = 0u32;
                    if self.get_occupant_lot_condition(&**occ, &mut c) {
                        self.apply_lot_state_effect(occ, 0, c);
                    }
                }
                if !::av_networks::model_maker_utility::occupant_uses_building_style_models(&**occ) {
                    zoom_mask = self.zoom_mask();
                    rot_mask = self.rotation_mask();
                }
                true
            }
            0x2890_d4de => {
                let v = self.load_network_models(occ, zoom, rotation);
                self.create_occupant_shadow(occ, zoom, rotation);
                self.apply_lot_state_effect(occ, 0, 0);
                v
            }
            0x68fd_0c69 if self.load_foundation_models(occ, zoom, rotation, 0x68fd_0c69) => {
                let mut c = 0u32;
                if self.get_occupant_lot_condition(&**occ, &mut c) {
                    self.apply_state_effect_to_models(occ, 0x68fd_0c69, c);
                }
                if !::av_networks::model_maker_utility::foundation_occupant_uses_building_style_models(&**occ) {
                    zoom_mask = self.zoom_mask();
                    rot_mask = self.rotation_mask();
                }
                true
            }
            _ => false,
        };
        let po = po.expect("GetOrCreatePlaceableObject (the original does not test)");
        if with_hiding && occ.is_flag_set(4) && view_filter_includes(&self.view_filter(), occ) {
            if self.suppress_terrain_hiding() == 0 && self.filter88_includes(kind) {
                self.do_terrain_hiding_for_occupant_cells(&**occ, kind, true);
            }
            po.set_visibility(true);
            self.animation_coordinator
                .borrow()
                .clone()
                .expect("+0xb0 cSC4AnimationCoordinator")
                .set_occupant_animation(occ, true);
        }
        if occ.get_highlight() != 0 {
            let h = occ.get_highlight();
            self.do_occupant_hilighted(occ, 0, h);
        }
        po.set_zoom_levels_created_for(zoom_mask.cast_unsigned());
        po.set_rotations_created_for(rot_mask.cast_unsigned());
        handled
    }

    /// Handles an occupant being created. A type outside the handled set does nothing. Without deferral active: `GetOrCreatePlaceableObject`, then the current zoom is stored, and if the placeable already has models nothing more happens; otherwise AddModels(zoom, rotation, type, false). With deferral active, the operation is deferred (type 1).
    pub fn do_occupant_created(&self, occ: &Rc<dyn OccupantInterface>, _flag: bool, kind: u32) {
        if !self.filter80_includes(kind) {
            return;
        }
        if self.defer_count() != 0 {
            self.defer(occ, 1);
            return;
        }
        let _ = occ.get_or_create_placeable_object();
        self.new_zoom.set(self.zoom.get());
        if let Some(po) = occ.get_placeable_object()
            && po.get_model_count() != 0
        {
            return;
        }
        self.add_models(occ, self.zoom.get(), self.rotation(), kind, false);
    }

    /// Handles an occupant change. A type outside the handled set does nothing. With deferral active, defers (type 4). Without the occupant's flag 1, nothing happens. With `flag` false: SetVisibility(false) on the placeable. Otherwise `RemoveModels` and, if the view filter includes the occupant, AddModels(zoom, rotation, `GetType`, true).
    pub fn do_occupant_changed(&self, occ: &Rc<dyn OccupantInterface>, is_visible: bool, kind: u32) {
        if !self.filter80_includes(kind) {
            return;
        }
        if self.defer_count() != 0 {
            self.defer(occ, 4);
            return;
        }
        if !occ.is_flag_set(1) {
            return;
        }
        if !is_visible {
            if let Some(po) = occ.get_placeable_object() {
                po.set_visibility(false);
            }
            return;
        }
        let t = occ.get_type();
        self.remove_models(occ, t);
        if !view_filter_includes(&self.view_filter(), occ) {
            return;
        }
        self.add_models(occ, self.zoom.get(), self.rotation(), t, true);
    }

    /// Loads occupant models for a zoom and rotation: the placeable is created for that zoom and rotation, then nothing more if it has none. Without models, AddModels(zoom, rot, type, true). With models and class != 0xaa123bf9, the ids of the new zoom and rotation are compared with those of the first zoom/rotation it was created for: different ids (or different size) = `RemoveModels` + `AddModels`. If equal but the rotation differs: with property 0x4835c6a6, Remove+Add; without it and without the night flag, each model is rotated by the yaw (cosf(yaw), sinf(-yaw)) and the new masks are written on the placeable.
    pub fn load_occupant_models_for_zoom_and_rotation(
        &self,
        occ: &Rc<dyn OccupantInterface>,
        zoom: i32,
        rotation: i32,
    ) {
        let holder = occ.as_property_holder().expect("AsPropertyHolder (the original does not test)");
        let zoom_bit = 1i32.wrapping_shl(zoom.cast_unsigned());
        let f4c = 1i32.wrapping_shl(rotation.cast_unsigned());
        let po = occ.get_placeable_object();
        let (created_zooms, created_rots) = match po.as_ref() {
            None => (0, 0),
            Some(p) => {
                let z = p.get_zoom_levels_created_for();
                let r = p.get_rotations_created_for();
                if z & zoom_bit != 0 && r & f4c != 0 {
                    return;
                }
                (z, r)
            }
        };
        let kind = occ.get_type();
        let count = match po.as_ref() {
            None => 0u32,
            Some(p) => p.get_model_count().cast_unsigned(),
        };
        if count == 0 {
            self.add_models(occ, zoom, rotation, kind, true);
            return;
        }
        if ::av_networks::model_maker_utility::get_occupant_model_class(&**occ) == 0xaa12_3bf9 {
            return;
        }
        let night = holder.has_property(0xe83a_081d);
        let mut old_zoom = 5i32;
        if created_zooms != 0 {
            for i in 0..=4 {
                if (1 << i) & created_zooms != 0 {
                    old_zoom = i;
                    break;
                }
            }
        }
        let mut old_rot = 4i32;
        if created_rots != 0 {
            for i in 0..=3 {
                if (1 << i) & created_rots != 0 {
                    old_rot = i;
                    break;
                }
            }
        }
        let perf = crate::port_zoom_perf::span(crate::port_zoom_perf::Bucket::IdLookup);
        let mut old_ids: Vec<u32> = vec![0; 4];
        let mut new_ids: Vec<u32> = vec![0; 4];
        let mut state = 0u32;
        let mut orientation = 0i32;
        ::av_networks::model_maker_utility::get_occupant_orientation_and_state(&**occ, &mut state, &mut orientation);
        // This exists only in Avenue, for Retina HiDPI level of detail: both sides
        //         compare the ids
        // `load_models_common` loads (`port_model_zoom`), so zooms 4 and 5 (both model
        //         zoom 4) keep
        // their models.
        ::av_networks::model_maker_utility::get_all_model_instance_ids_occupant(
            &mut new_ids,
            None,
            &**occ,
            port_model_zoom(&**occ, zoom),
            rotation,
            orientation,
            night,
            state,
            None,
            None,
        );
        if old_zoom != 5 && old_rot != 4 {
            ::av_networks::model_maker_utility::get_all_model_instance_ids_occupant(
                &mut old_ids,
                None,
                &**occ,
                port_model_zoom(&**occ, old_zoom),
                old_rot,
                orientation,
                night,
                state,
                None,
                None,
            );
        }
        drop(perf);
        if old_ids.len() != new_ids.len() || old_ids != new_ids {
            // This exists only in Avenue: live play keeps the old zoom's models for
            //             the next visit.
            let perf = crate::port_zoom_perf::span(crate::port_zoom_perf::Bucket::Remove);
            if let Some(p) = po.as_ref() {
                self.port_park_models(occ, p);
            }
            self.remove_models(occ, kind);
            drop(perf);
            let _perf = crate::port_zoom_perf::span(crate::port_zoom_perf::Bucket::Add);
            self.add_models(occ, zoom, rotation, kind, true);
            return;
        }
        if old_rot == rotation {
            return;
        }
        if holder.get_property(0x4835_c6a6).is_some() {
            if let Some(p) = po.as_ref() {
                self.port_park_models(occ, p);
            }
            self.remove_models(occ, kind);
            self.add_models(occ, zoom, rotation, kind, true);
            return;
        }
        if night {
            return;
        }
        let p = po.expect("placeable object (contou modelos)");
        let mut n = count;
        let mut models: Vec<Option<Rc<dyn ModelInstanceInterface>>> = vec![None; count as usize];
        p.get_models(&mut models, &mut n);
        if n != 0 {
            let mut i = 0usize;
            loop {
                let m = models[i].clone().expect("model (the original does not test)");
                let mut t = identity_transform();
                m.get_transform(&mut t);
                let yaw = self.view_yaw();
                // cosf and sinf are computed separately.
                let c = framework::x86_libm::cosf(yaw);
                let s = framework::x86_libm::sinf(-yaw);
                let new_rot_mask = -(c * 0.0f32);
                let old_rot_mask = s * 0.0f32;
                let new_zoom_mask = old_rot_mask + 0.0f32;
                let old_zoom_mask = old_rot_mask * 0.0f32;
                t.rot.rows[0] = Vector3 { x: c, y: new_rot_mask, z: s };
                t.rot.rows[1] = Vector3 { x: new_zoom_mask, y: 1.0f32 - old_zoom_mask, z: new_rot_mask };
                t.rot.rows[2] = Vector3 { x: 0.0f32 - s, y: new_zoom_mask, z: c };
                t.flags |= 4;
                t.generation = t.generation.wrapping_add(1);
                m.set_transform(&t);
                i += 1;
                if n <= i.trunc::<u32>() {
                    break;
                }
            }
        }
        p.set_zoom_levels_created_for(zoom_bit.cast_unsigned());
        p.set_rotations_created_for(f4c.cast_unsigned());
    }

    /// Handles a zoom/rotation change. If the zoom changed, releases the five cached textures; if nothing changed, does nothing. Otherwise it flags the view as needing reload and, when the view is active, records old/new zoom and rotation, the camera angles and the yaw. Without a background loader, it reloads the occupants of the filter set (with terrain hiding on) and re-hides the terrain. With a loader, it calls `RemoveModelsInappropriateForRotation` and `StartLoadingForZoomAndRotation` (or, when loading is disabled, `CancelAllLoadTasks` and the no-loader path). The whole function is covered by an AutoFlushInputMessageQueue(1000), and with the view active an AutoCursor(15) and another AutoFlushInputMessageQueue(1000) cover the body, which ends in an explicit `FlushInputMessageQueue` (guards released in reverse order).
    pub fn do_zoom_and_rotation_change(&self, old_zoom: i32, old_rot: i32, zoom: i32, rotation: i32) {
        let _outer = auto_flush_input_message_queue(1000);
        if old_zoom != zoom {
            for i in 0..5 {
                let t = self.textures.borrow_mut()[i].take();
                drop(t);
            }
        } else if old_rot == rotation {
            return;
        }
        self.needs_unload.set(1);
        if self.occupant_manager.borrow().is_none() {
            return;
        }
        let _cursor = auto_cursor(15);
        let _inner = auto_flush_input_message_queue(1000);
        self.set_old_zoom(old_zoom);
        self.set_old_rotation(old_rot);
        self.new_zoom.set(zoom);
        self.set_new_rotation(rotation);
        {
            let vu = self.view_utilities.borrow().clone().expect("+0x28 SC4ViewUtilities");
            crate::view_utilities::with_view_utilities(&vu, |vu| {
                let (mut a, mut b, mut c) = (self.camera_angle_a(), self.camera_angle_b(), self.camera_angle_c());
                vu.get_camera_view_angles_for_rotation(rotation, zoom, &mut a, &mut b, &mut c);
                self.set_camera_angle_a(a);
                self.set_camera_angle_b(b);
                self.set_camera_angle_c(c);
                self.set_view_yaw(vu.rotation_angle);
            });
        }
        let mut reload = self.use_background_loader() == 0;
        if !reload {
            let tutorial = self.tutorial_restart.get();
            if old_rot != rotation && tutorial == 0 {
                // This exists only in Avenue: during live play, rotation
                //                 removals belong to the target
                // view's swap scope so resident VRAM scenes for other rotations
                //                 stay valid.
                let _swap = (!framework::clock::deterministic())
                    .then(crate::render_3d::port_live_render)
                    .flatten()
                    .map(|r| r.port_zoom_model_swap(zoom, rotation));
                self.remove_models_inappropriate_for_rotation(rotation);
            }
            let l = self.background_loader.borrow().clone().expect("+0x100 cSC4ModelBackgroundLoader");
            if tutorial == 0 {
                self.set_loading_started(1);
                let focus = GridPoint { x: self.focus_x(), y: self.focus_z() };
                model_background_loader_start(&l, self.new_zoom.get(), self.new_rotation(), self.rect_cc(), focus);
                self.set_last_focus(
                    u64::from(self.focus_x().cast_unsigned()) | (u64::from(self.focus_z().cast_unsigned()) << 32),
                );
                // This exists only in Avenue, during live play: the zoom is a dry
                //                 cut. Inside the post-zoom
                // step the on-screen cells are queued, prepared and committed
                //                 before Frame 0 draws (no frame
                // at the new zoom with the old models, no texture popping in);
                //                 the off-screen ones are deferred
                // and built by later ticks (`port_dry_cut_zoom_commit`). Past its
                //                 safety cap the staging
                // ticks finish the screen.
                if !framework::clock::deterministic() {
                    background_loader(&l).borrow_mut().port_dry_cut_zoom_commit();
                }
            } else {
                if self.use_background_loader() != 0 {
                    model_background_loader_cancel_all(&l);
                    self.set_loading_started(0);
                }
                reload = true;
            }
        }
        if reload {
            let f90 = self.zoom_rotation_filter.borrow().clone().expect("+0x90 filtro (CreateOccupantFilters)");
            f90.set_zoom_and_rotation(self.new_zoom.get(), self.new_rotation());
            let list = self.occupants_in(None, None, Some(&(f90 as Rc<dyn OccupantFilterInterface>)));
            if !list.is_empty() {
                self.set_suppress_terrain_hiding(1);
                for occ in &list {
                    self.load_occupant_models_for_zoom_and_rotation(occ, self.new_zoom.get(), self.new_rotation());
                }
                self.set_suppress_terrain_hiding(0);
                self.rehide_whole_map();
            }
        }
        flush_input_message_queue();
    }

    /// This exists only in Avenue, live play: whether a load of the current view would build
    /// nothing ([`ModelBackgroundLoader::port_view_built`]). Never in the deterministic mode.
    fn port_view_already_built(&self, l: &BackgroundLoader) -> bool {
        !framework::clock::deterministic()
            && l.try_borrow()
                .is_ok_and(|l| l.port_view_built(self.new_zoom.get(), self.new_rotation(), &self.rect_cc()))
    }

    /// This exists only in Avenue, live play: whether the current zoom and rotation have a clean
    /// whole-city scene resident in VRAM, so a pan replays it and no model has to be unloaded or
    /// loaded for the pan. Any edit or swap makes the scene stale and the next pan loads normally.
    fn port_pan_inside_resident_scene(&self) -> bool {
        !framework::clock::deterministic()
            && crate::render_3d::port_live_render()
                .is_some_and(|r| r.port_whole_city_scene_resident(self.new_zoom.get(), self.new_rotation()))
    }

    /// Handles a view translation change. In the suppressed state, nothing happens. Otherwise it flags the view as needing reload. With a background loader and loading enabled, it calls `UpdateFocusOfBackgroundLoad` if a load is already running, otherwise `StartLoadingForZoomAndRotation` and marks loading as started. Without a loader, it reloads the occupants of the filter set inside the loaded rectangle.
    pub fn do_view_translation_change(&self) {
        if self.scrolling() != 0 {
            return;
        }
        self.needs_unload.set(1);
        if self.use_background_loader() != 0 && self.tutorial_restart.get() == 0 {
            if self.loading_started() != 0 {
                self.update_focus_of_background_load();
                return;
            }
            let l = self.background_loader.borrow().clone().expect("+0x100 cSC4ModelBackgroundLoader");
            // This exists only in Avenue, live play: a pan inside a view whose cells were all
            // built for this zoom and rotation starts no load (it would only query every cell's
            // occupants again and stage a commit that changes nothing).
            if self.port_view_already_built(&l) || self.port_pan_inside_resident_scene() {
                return;
            }
            let focus = GridPoint { x: self.focus_x(), y: self.focus_z() };
            model_background_loader_start(&l, self.new_zoom.get(), self.new_rotation(), self.rect_cc(), focus);
            self.set_last_focus(
                u64::from(self.focus_x().cast_unsigned()) | (u64::from(self.focus_z().cast_unsigned()) << 32),
            );
            self.set_loading_started(1);
            return;
        }
        let cc = self.rect_cc();
        let a = [cc.x1, cc.y1];
        let b = [cc.x2, cc.y2];
        let f80 = self.model_types_filter.borrow().clone().map(|f| f as Rc<dyn OccupantFilterInterface>);
        let list = self.occupants_in(Some(&a), Some(&b), f80.as_ref());
        for occ in &list {
            self.load_occupant_models_for_zoom_and_rotation(occ, self.new_zoom.get(), self.new_rotation());
        }
    }

    /// Per-occupant filter callback. If included in the view filter: SetFlag(2), otherwise ClearFlag(2). When terrain hiding is not disabled and the type is in the hiding set, DoTerrainHidingForOccupantCells(occ, type, included). With a placeable: if included and without models, AddModels(zoom, rotation, type, false); then `SetVisibility` and `SetOccupantAnimation`. Always returns true.
    pub fn occupant_filter_iteration_function(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        let inc = view_filter_includes(&self.view_filter(), occ);
        if inc {
            occ.set_flag(2);
        } else {
            occ.clear_flag(2);
        }
        let t = occ.get_type();
        if self.suppress_terrain_hiding() == 0 && self.filter88_includes(t) {
            self.do_terrain_hiding_for_occupant_cells(&**occ, t, inc);
        }
        let po = occ.get_placeable_object();
        if let Some(p) = po.as_ref() {
            if inc && p.get_model_count() == 0 {
                self.add_models(occ, self.zoom.get(), self.rotation(), t, false);
            }
            p.set_visibility(inc);
        }
        self.animation_coordinator
            .borrow()
            .clone()
            .expect("+0xb0 cSC4AnimationCoordinator")
            .set_occupant_animation(occ, inc);
        drop(po);
        true
    }

    /// Handles a view filter change. If the new filter is the same as the current one, nothing happens; otherwise it replaces it (AddRef/Release = the Rc). When the city is not initialising and the view is active, it passes all occupants of the filter set through `OccupantFilterIterationFunction` (with terrain hiding on) and re-hides the terrain.
    pub fn do_view_filter_change(
        &self,
        _old: Option<&Rc<ViewFilterInformation>>,
        new: Option<&Rc<ViewFilterInformation>>,
    ) {
        let same = match (new, self.view_filter_info.borrow().as_ref()) {
            (None, None) => true,
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            _ => false,
        };
        if same {
            return;
        }
        *self.view_filter_info.borrow_mut() = new.cloned();
        if self.flag_5c.get() != 0 || self.occupant_manager.borrow().is_none() {
            return;
        }
        let f80 = self.model_types_filter.borrow().clone().map(|f| f as Rc<dyn OccupantFilterInterface>);
        let list = self.occupants_in(None, None, f80.as_ref());
        if list.is_empty() {
            return;
        }
        self.set_suppress_terrain_hiding(1);
        for occ in &list {
            self.occupant_filter_iteration_function(occ);
        }
        self.set_suppress_terrain_hiding(0);
        self.rehide_whole_map();
    }

    /// Handles an occupant being shown or hidden. A type outside the handled set returns false. With deferral active, defers (type 3). Otherwise visible = `flag` and included in the view filter (SetFlag(2)/ClearFlag(2)); terrain is hidden if the type is in the hiding set; `SetVisibility` on the placeable. At the end, returns the result of SetOccupantAnimation(occ, visible).
    pub fn do_occupant_shown(&self, occ: &Rc<dyn OccupantInterface>, is_shown: bool, kind: u32) -> bool {
        if !self.filter80_includes(kind) {
            return false;
        }
        let mut visible = is_shown;
        if self.defer_count() == 0 {
            let visible_now = if !visible || !view_filter_includes(&self.view_filter(), occ) {
                occ.clear_flag(2);
                false
            } else {
                occ.set_flag(2);
                true
            };
            visible = visible_now;
            if self.filter88_includes(kind) {
                self.do_terrain_hiding_for_occupant_cells(&**occ, kind, visible_now);
            }
            if let Some(po) = occ.get_placeable_object() {
                po.set_visibility(visible_now);
            }
        } else {
            self.defer(occ, 3);
        }
        self.animation_coordinator
            .borrow()
            .clone()
            .expect("+0xb0 cSC4AnimationCoordinator")
            .set_occupant_animation(occ, visible)
    }

    /// Handles an occupant being inserted. A type outside the handled set or `flag` false does nothing. Without deferral, DoOccupantShown(occ, true, type); otherwise defers (type 7).
    pub fn do_occupant_inserted(&self, occ: &Rc<dyn OccupantInterface>, is_inserted: bool, kind: u32) {
        if !self.filter80_includes(kind) || !is_inserted {
            return;
        }
        if self.defer_count() == 0 {
            self.do_occupant_shown(occ, true, kind);
            return;
        }
        self.defer(occ, 7);
    }

    /// Handles an occupant being removed. A type outside the handled set does nothing. Without deferral, DoOccupantShown(occ, false, type); otherwise defers (type 8).
    pub fn do_occupant_removed(&self, occ: &Rc<dyn OccupantInterface>, _flag: bool, kind: u32) {
        if !self.filter80_includes(kind) {
            return;
        }
        if self.defer_count() == 0 {
            self.do_occupant_shown(occ, false, kind);
            return;
        }
        self.defer(occ, 8);
    }

    /// Handles a prop state change: takes the prop's occupant (slot 3). Without property 0x4a70d491: `RemoveModels` + AddModels(zoom, rotation, type, true); with it: ChangeModels(occ, 0, 2).
    pub fn do_prop_state_changed(&self, prop: &dyn PropOccupantInterface, _state: u8) -> bool {
        let occ = prop.as_occupant().expect("AsOccupant (the original does not test)");
        let h = occ.as_property_holder().expect("AsPropertyHolder (the original does not test)");
        if !h.has_property(0x4a70_d491) {
            let t = occ.get_type();
            self.remove_models(&occ, t);
            return self.add_models(&occ, self.zoom.get(), self.rotation(), t, true);
        }
        self.change_models(&occ, 0, 2)
    }

    /// Post-city-init with the real environment: the command line, `SL::spViewUtilities` and the `SL::ATM()` of the av_effects.
    pub fn do_post_city_init(&self) {
        let named = |name: &str| command_line_value(name);
        let vu = model_maker_view_utilities();
        let load = vu.map(|v| v.load);
        let env = PostCityInitEnv {
            named_value: &named,
            view_zoom_rotation: vu.map(|v| (v.load.zoom, v.rotation)),
            load_view: load.as_ref(),
            atm: &::av_effects::dynamic_particle_effect::sl_atm,
        };
        self.do_post_city_init_with(&env);
    }

    /// Body of post-city-init. Reads the "backgroundLoader" and "`IgnoreMissingModelDataBugs`" command-line options ("off"/"on" after `MakeLower`; anything else is left as is). With the background loader enabled, creates and starts it. Creates the animation coordinator and gets whichever of spOccupantManager, spLotManager, the lot developer, spTerrain (cell counts, and bounds {0, 0, w - 1, h - 1}) and the ATM are missing. Takes zoom and rotation from spViewUtilities, calls `UpdateModelLoadRect`, and sets up the view filter from spView3D. Runs `DoOccupantCreated` + DoOccupantShown(flag 4) on every occupant of the filter set, registers the 25 messages on spMS2, calls AddTickableObject(this, 0xc0) on the ATM and marks initialisation done.
    pub fn do_post_city_init_with(&self, env: &PostCityInitEnv) {
        // This exists only in Avenue: a new city starts with an empty per-occupant
        //         cache.
        self.port_clear_occupant_cache();
        let opt = |name: &str| -> Option<u8> {
            let v = (env.named_value)(name)?.to_lowercase();
            if v.len() == 3 && v == "off" {
                Some(0)
            } else if v.len() == 2 && v == "on" {
                Some(1)
            } else {
                None
            }
        };
        if let Some(v) = opt("backgroundLoader") {
            self.set_use_background_loader(v);
        }
        if let Some(v) = opt("IgnoreMissingModelDataBugs") {
            self.set_ignore_missing_model_bugs(v);
        }
        if self.use_background_loader() != 0 {
            let l: BackgroundLoader = Rc::new(RefCell::new(ModelBackgroundLoader::new()));
            *self.background_loader.borrow_mut() = Some(l.clone());
            model_background_loader_init(&l, self);
        }
        if self.animation_coordinator.borrow().is_none() {
            let c = crate::animation_coordinator::AnimationCoordinator::new();
            *self.animation_coordinator.borrow_mut() = Some(c.clone());
            c.init();
        }
        if self.occupant_manager.borrow().is_none() {
            *self.occupant_manager.borrow_mut() = Some(ctx().occupant_manager());
        }
        if self.lot_manager.borrow().is_none() {
            *self.lot_manager.borrow_mut() = Some(ctx().lot_manager());
        }
        if self.lot_developer.borrow().is_none() {
            let ld = ctx().building_development_sim().get_lot_developer();
            *self.lot_developer.borrow_mut() =
                Some(ld.expect("GetLotDeveloper (the original does not test)") as Rc<dyn Object>);
        }
        if self.terrain.borrow().is_none() {
            let t = ctx().terrain();
            *self.terrain.borrow_mut() = Some(t.clone());
            let w = t.cell_count_x();
            self.set_terrain_width(w);
            let h = t.cell_count_z();
            self.set_terrain_height(h);
            self.set_rect48(GridRect { x1: 0, y1: 0, x2: w.wrapping_sub(1), y2: h.wrapping_sub(1) });
        }
        if self.animation_tick_manager.borrow().is_none() {
            let a = (env.atm)().expect("SL::ATM()");
            *self.animation_tick_manager.borrow_mut() = Some(a);
        }
        if let Some((z, r)) = env.view_zoom_rotation {
            self.new_zoom.set(z);
            self.zoom.set(z);
            self.set_new_rotation(r);
            self.set_rotation(r);
        }
        let renderer = renderer();
        self.update_model_load_rect_with(env.load_view, renderer.as_ref());
        drop(self.view_filter_info.borrow_mut().take());
        let info: Option<Rc<ViewFilterInformation>> = view3d().expect("SL::spView3D").get_current_view_filter_info();
        if info.is_some() {
            *self.view_filter_info.borrow_mut() = info;
        }
        let f80 = self.model_types_filter.borrow().clone().map(|f| f as Rc<dyn OccupantFilterInterface>);
        let list = self.occupants_in(None, None, f80.as_ref());
        for occ in &list {
            let shown = occ.is_flag_set(4);
            let t = occ.get_type();
            self.do_occupant_created(occ, false, t);
            self.do_occupant_shown(occ, shown, t);
        }
        if let Some(ms2) = ms2() {
            let t = self.target.borrow().clone().expect("+0x0 cIGZMessageTarget2 (o dono liga)");
            for m in MODEL_MAKER_DRAG_MESSAGES {
                ms2.add_notification(&t, m);
            }
        }
        if let Some(a) = (env.atm)() {
            let t = self.target.borrow().clone();
            a.add_tickable_object(t.as_ref(), 0xc0);
        }
        self.set_registered_post_city_init(1);
    }
}

/// The call made for a deferred operation when it is committed, with the two arguments after the occupant (bool + `GetType`, or the two highlights).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeferredCall {
    Created(bool, u32),
    Destroyed(bool, u32),
    Shown(bool, u32),
    Changed(bool, u32),
    Moved(bool, u32),
    Hilighted(i32, i32),
    Inserted(bool, u32),
    Removed(bool, u32),
}

/// The raw pointer of an occupant in the `deferred` vector, for the original's pointer comparison
/// (null = `None`).
fn deferred_occ_ptr(o: Option<&Rc<dyn OccupantInterface>>) -> *const () {
    o.map_or(std::ptr::null(), |r| Rc::as_ptr(r).cast::<()>())
}

impl ModelMaker {
    /// Enables or disables deferral of occupant operations: the deferral counter changes by +1 when `enable`, otherwise -1. Only when the old counter was > 0, the new one is <= 0 and the deferred-operations vector is not empty is `CommitDeferredOccupantOperations` called.
    pub fn enable_deferred_occupant_operations(&self, enable: bool) {
        let old = self.defer_count();
        let new_count = old.wrapping_add(i32::from(enable) * 2 - 1);
        self.set_defer_count(new_count);
        if old <= 0 {
            return;
        }
        if new_count > 0 || self.deferred.borrow().is_empty() {
            return;
        }
        self.commit_deferred_occupant_operations();
    }

    /// Commits the deferred occupant operations. See [`Self::commit_deferred_occupant_operations_by`], which does the dispatch and returns the call with the arguments to pass.
    pub fn commit_deferred_occupant_operations(&self) {
        self.commit_deferred_occupant_operations_by(|occ, call| match call {
            DeferredCall::Created(b, t) => self.do_occupant_created(occ, b, t),
            DeferredCall::Destroyed(b, t) => self.do_occupant_destroyed(occ, b, t),
            DeferredCall::Shown(b, t) => {
                self.do_occupant_shown(occ, b, t);
            }
            DeferredCall::Changed(b, t) => self.do_occupant_changed(occ, b, t),
            DeferredCall::Moved(b, t) => self.do_occupant_moved(occ, b, t),
            DeferredCall::Hilighted(old, new) => self.do_occupant_hilighted(occ, old, new),
            DeferredCall::Inserted(b, t) => self.do_occupant_inserted(occ, b, t),
            DeferredCall::Removed(b, t) => self.do_occupant_removed(occ, b, t),
        });
    }

    /// Runs the deferred occupant operations in four passes, then empties the vector. Pass 1: from back
    /// to front, each destroyed (type 2) operation clears the type and releases every earlier operation
    /// on the same pointer, going back until it reaches a created (type 1) operation. That created
    /// operation is cleared and released too, and the walk stops there. Pass 2: from back to front, each
    /// changed (type 4) operation that has an earlier inserted (type 7) operation on the same pointer
    /// clears its type and releases the occupant. Pass 3: from front to back, each operation with a
    /// non-zero type checks flag 4, reads its type, and is dispatched with `DeferredCall`. The end index
    /// is re-read on every step, so any operation deferred during the loop (when the deferred count is
    /// not zero) is dispatched too. Pass 4: releases the occupants from back to front and empties the vector.
    /// The loop is index-based and does not hold the `RefCell` borrow, so a push made during dispatch,
    /// which may reallocate the vector, is safe here.
    pub fn commit_deferred_occupant_operations_by(
        &self,
        mut dispatch: impl FnMut(&Rc<dyn OccupantInterface>, DeferredCall),
    ) {
        if self.deferred.borrow().is_empty() {
            return;
        }
        {
            let mut d = self.deferred.borrow_mut();
            let n = d.len();
            if framework::clock::deterministic() {
                // 1) destroyed ones cancel the earlier ones of the same occupant; created + destroyed vanishes.
                for i in (1..n).rev() {
                    if d[i].op != 2 {
                        continue;
                    }
                    let target = deferred_occ_ptr(d[i].occupant.as_ref());
                    for j in (0..i).rev() {
                        if deferred_occ_ptr(d[j].occupant.as_ref()) != target {
                            continue;
                        }
                        let old = d[j].op;
                        d[j].op = 0;
                        drop(d[j].occupant.take());
                        if old == 1 {
                            d[i].op = 0;
                            drop(d[i].occupant.take());
                            break;
                        }
                    }
                }
                // 2) changed after inserted (of the same occupant) vanishes.
                for i in (1..n).rev() {
                    if d[i].op != 4 {
                        continue;
                    }
                    let target = deferred_occ_ptr(d[i].occupant.as_ref());
                    for j in (0..i).rev() {
                        if deferred_occ_ptr(d[j].occupant.as_ref()) == target && d[j].op == 7 {
                            d[i].op = 0;
                            drop(d[i].occupant.take());
                            break;
                        }
                    }
                }
            } else {
                // 1) destroyed ones cancel the earlier ones of the same occupant; created + destroyed vanishes.
                // Linear reverse sweep: `active_destroy` holds the index of the latest uncanceled Destroyed(2) per pointer.
                let mut active_destroy: std::collections::HashMap<*const (), usize> = std::collections::HashMap::new();
                for i in (0..n).rev() {
                    let op = d[i].op;
                    if op == 0 {
                        continue;
                    }
                    let target = deferred_occ_ptr(d[i].occupant.as_ref());
                    if let Some(destroy_idx) = active_destroy.get(&target).copied() {
                        d[i].op = 0;
                        drop(d[i].occupant.take());
                        if op == 1 {
                            d[destroy_idx].op = 0;
                            drop(d[destroy_idx].occupant.take());
                            active_destroy.remove(&target);
                        }
                    } else if op == 2 {
                        active_destroy.insert(target, i);
                    }
                }
                // 2) changed after inserted (of the same occupant) vanishes.
                // Record the earliest Inserted(7) per pointer, then clear later Changed(4) entries in reverse order.
                let mut first_inserted: std::collections::HashMap<*const (), usize> = std::collections::HashMap::new();
                for (i, entry) in d.iter().enumerate() {
                    if entry.op == 7 {
                        first_inserted.entry(deferred_occ_ptr(entry.occupant.as_ref())).or_insert(i);
                    }
                }
                if !first_inserted.is_empty() {
                    for i in (1..n).rev() {
                        if d[i].op != 4 {
                            continue;
                        }
                        let target = deferred_occ_ptr(d[i].occupant.as_ref());
                        if first_inserted.get(&target).is_some_and(|&j| j < i) {
                            d[i].op = 0;
                            drop(d[i].occupant.take());
                        }
                    }
                }
            }
        }
        // 3) dispatch, rereading the end at each step.
        let mut i = 0;
        loop {
            let (op, occ, f9, fa) = {
                let d = self.deferred.borrow();
                let Some(e) = d.get(i) else { break };
                (e.op, e.occupant.clone(), e.old_highlight, e.new_highlight)
            };
            i += 1;
            if op == 0 {
                continue;
            }
            let occ = occ.expect("null occupant with operation != 0 (the original dereferences it)");
            // IsFlagSet(4) and GetType before the switch, for any type (even the default).
            let flag = occ.is_flag_set(4);
            let kind = occ.get_type();
            // switch ((signed char)op): 1..8; the rest (including >= 0x80) calls nothing.
            let call = match op {
                1 => DeferredCall::Created(false, kind),
                2 => DeferredCall::Destroyed(false, kind),
                3 => DeferredCall::Shown(flag, kind),
                4 => DeferredCall::Changed(flag, kind),
                5 => DeferredCall::Moved(false, kind),
                6 => DeferredCall::Hilighted(i32::from(f9.cast_signed()), i32::from(fa.cast_signed())),
                7 => DeferredCall::Inserted(flag, kind),
                8 => DeferredCall::Removed(false, kind),
                _ => continue,
            };
            dispatch(&occ, call);
        }
        // 4) Release back to front; f148 = deferred.
        loop {
            let last = self.deferred.borrow_mut().pop();
            match last {
                Some(e) => drop(e),
                None => break,
            }
        }
    }
}

mod placement_world;
pub use placement_world::{
    FoundationRule, KIND_BUILDING, KIND_FLORA, KIND_LOT_BASE_TEXTURE, KIND_NETWORK, KIND_PROP, LiveWorld,
    PROP_NIGHT_LIT, PROP_NIGHT_STATE_CHANGE, PlacementWorld, TileLotStateEnv, TileWorld,
};

#[cfg(test)]
mod tests_night_texture_lookup;

#[cfg(test)]
mod tests_placement_world;

// ---------------------------------------------------------------------------------------------
// J1-F-app: the COM object of ModelMaker (COM_CreateModelMaker, the interface lookup).
// ---------------------------------------------------------------------------------------------

impl Object for ModelMaker {
    // Interfaces are matched in this order: the model maker's own id (as `Rc<dyn av_iface::ModelMakerInterface>`),
    // the serializable interface (`Serializable`), `Object`, and `0x452294aa` (the message target 2 interface).
    framework::interfaces! { ModelMaker {
        dyn av_iface::ModelMakerInterface,
        dyn Serializable,
        dyn Object,
        dyn framework::message2::MessageTarget2Interface,
    } }
    // Reference counting is handled by `Rc`. Nothing here calls release on the model maker (its owner calls `shutdown` itself), and no code reads the count.
}

/// The model maker's `MessageTarget2Interface` face as the message server holds it.
struct ModelMakerTarget(std::rc::Weak<ModelMaker>);
impl framework::message2::MessageTarget2Interface for ModelMakerTarget {
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        match self.0.upgrade() {
            Some(m) => ModelMaker::do_message(&m, msg),
            None => false,
        }
    }
}

impl framework::message2::MessageTarget2Interface for ModelMaker {
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        ModelMaker::do_message(self, msg)
    }
}

/// The object a message carries in its `Object` slot (the senders put it there), asked for
/// interface `T` by type.
fn msg_object<T: framework::object::InterfaceId + ?Sized>(msg: &framework::message2::MessageRef) -> Option<Rc<T>> {
    framework::object::role::<T, _>(&msg.get_unknown()?)
}

/// The pair of ints (zoom, rotation) that GetVoid1/GetVoid2 point to (`get_data(n)` is the raw pointer,
/// as in `lighting_manager.rs` 0xa6b79601).
fn msg_int_pair(msg: &framework::message2::MessageRef, n: usize) -> Option<(i32, i32)> {
    let p = msg.get_data(n).wrap::<usize>() as *const [i32; 2];
    // SAFETY: the sender puts the address of its two adjacent ints and sends synchronously, so the pointee outlives
    // this call; `as_ref` maps null to `None`, and `read_unaligned` needs no alignment (every bit pattern is a
    // valid pair of ints).
    unsafe { p.as_ref().map(|_| p.read_unaligned()) }.map(|[a, b]| (a, b))
}

impl ModelMaker {
    fn background_loader(&self) -> Option<BackgroundLoader> {
        self.background_loader.borrow().clone()
    }

    fn with_background_loader(&self, f: impl FnOnce(&mut ModelBackgroundLoader)) {
        if let Some(l) = self.background_loader() {
            f(&mut l.borrow_mut());
        }
    }

    /// Always returns true.
    /// Occupants are taken from the message's `Object` (`GetVoid1`), following this crate's occupant convention. The (zoom, rotation) pairs and the view filter information in `GetVoid2` are read as the raw pointer from `get_data(2)`.
    /// A `GetVoid1` that does not resolve to an `Rc` makes the message be ignored.
    pub fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        let d = |n: usize| msg.get_data(n).trunc::<u32>();
        match msg.get_type() {
            <msg::LotConditionChanged as MessageId>::ID => {
                // Looks up the lot interface (`LotInterface`) on the message object, then
                //                 reads message data 1, 2 and 3.
                let Some(lot) = msg_object::<dyn LotInterface>(msg) else { return true };
                self.do_lot_state_changed(&*lot, d(1), d(2));
            }
            <msg::OccupantInit as MessageId>::ID => {
                let Some(occ) = msg_object::<dyn OccupantInterface>(msg) else { return true };
                if !occ.is_initialized() {
                    return true;
                }
                self.do_occupant_created(&occ, false, d(3));
            }
            <msg::CityPostInit as MessageId>::ID => self.do_post_city_init(),
            <msg::AppIdle as MessageId>::ID => self.unload_unnecessary_models(),
            <msg::ScrollBegin as MessageId>::ID => {
                self.set_scrolling(1);
                if self.use_background_loader() != 0 {
                    self.with_background_loader(super::model_background_loader::ModelBackgroundLoader::suspend_loading);
                }
            }
            <msg::TutorialRestart as MessageId>::ID => self.tutorial_restart.set(1),
            <msg::ViewChanged as MessageId>::ID | <msg::PostViewScroll as MessageId>::ID => {
                if self.flag_5c.get() != 0 || ctx().try_view_utilities().is_none() {
                    return true;
                }
                let Some((zoom, rot)) = msg_int_pair(msg, 2) else { return true };
                self.new_zoom.set(zoom);
                self.zoom.set(zoom);
                self.set_new_rotation(rot);
                self.set_rotation(rot);
            }
            <msg::ScrollEnd as MessageId>::ID => {
                self.set_scrolling(0);
                self.update_model_load_rect();
                if self.use_background_loader() != 0 {
                    self.with_background_loader(super::model_background_loader::ModelBackgroundLoader::resume_loading);
                }
                self.do_view_translation_change();
            }
            <msg::DeferOccupantOperations as MessageId>::ID => self.enable_deferred_occupant_operations(d(1) != 0),
            <msg::AnimationTick as MessageId>::ID => {
                self.with_background_loader(|l| {
                    l.process_background_thread_to_main_thread_communications();
                });
            }
            <msg::PostViewRotate as MessageId>::ID => {
                self.update_model_load_rect();
                self.do_view_translation_change();
            }
            <msg::PostViewZoom as MessageId>::ID => {
                let (Some((old_zoom, old_rot)), Some((zoom, rot))) = (msg_int_pair(msg, 1), msg_int_pair(msg, 2))
                else {
                    return true;
                };
                if self.flag_5c.get() == 0 {
                    let _perf = crate::port_zoom_perf::span(crate::port_zoom_perf::Bucket::ModelMaker);
                    self.update_model_load_rect();
                    self.do_zoom_and_rotation_change(old_zoom, old_rot, zoom, rot);
                } else {
                    self.pending_zoom.set(zoom);
                    self.pending_rotation.set(rot);
                }
            }
            <msg::OccupantHighlight as MessageId>::ID => {
                let Some(occ) = msg_object::<dyn OccupantInterface>(msg) else { return true };
                self.do_occupant_hilighted(&occ, d(2).cast_signed(), d(3).cast_signed());
            }
            <msg::SaveCityEnd as MessageId>::ID => self.tutorial_restart.set(0),
            <msg::PropStateChanged as MessageId>::ID => {
                let Some(prop) = msg_object::<dyn PropOccupantInterface>(msg) else { return true };
                self.do_prop_state_changed(&*prop, 0);
            }
            <msg::BuildingCompletion as MessageId>::ID => {
                let Some(b) = msg_object::<dyn BuildingOccupantInterface>(msg) else {
                    return true;
                };
                self.do_building_completion_changed(&*b);
            }
            <msg::EffectsParsed as MessageId>::ID => {
                let v = ctx().render_properties().int_value(22);
                let lim = if v < 3 { v } else { 2 };
                ::av_networks::model_maker_utility::N_MODEL_LOD_OFFSET
                    .store(if v > 0 { lim } else { 0 }, std::sync::atomic::Ordering::Relaxed);
            }
            <msg::OccupantLitChanged as MessageId>::ID => {
                // GetUnknown, the interface lookup (OccupantInterface); the lot condition of the occupant's cell
                // (GetPosition, PositionToCell, spLotManager->GetLot(x, z, false)).
                let Some(occ) = msg_object::<dyn OccupantInterface>(msg) else { return true };
                let mut p = [0f32; 3];
                occ.get_position(&mut p);
                let (mut x, mut z) = (0i32, 0i32);
                ctx().city().position_to_cell(p[0], p[2], &mut x, &mut z);
                // A position outside the city (or not a number) has no lot: look nothing up instead of indexing past the lot grid.
                let city = ctx().city();
                let in_city = p[0].is_finite()
                    && p[2].is_finite()
                    && (0..city.cell_count_x()).contains(&x)
                    && (0..city.cell_count_z()).contains(&z);
                let cond = match in_city.then(|| ctx().lot_manager().get_lot(x, z, false)).flatten() {
                    Some(lot) => lot.get_condition().0,
                    None => 0,
                };
                let _ = occ.get_or_create_placeable_object();
                // The second argument is not written before the call, and the body does not read it.
                let kind = occ.get_type();
                self.apply_lot_state_effect(&occ, kind, cond);
            }
            <msg::LightingChanged as MessageId>::ID => self.do_lighting_changed(),
            <msg::ViewFilterChanged as MessageId>::ID => {
                // `GetVoid2` is the address of the new `Option<Rc<ViewFilterInformation>>`, as set by the 3D view window (view3_d_win.rs).
                let p = msg.get_data(2).wrap::<usize>() as *const Option<Rc<ViewFilterInformation>>;
                // SAFETY: the sender sends synchronously with the address of its live Option; `as_ref` maps a null
                // address to `None` (nothing to change).
                let Some(new) = (unsafe { p.as_ref() }).cloned() else { return true };
                self.do_view_filter_change(None, new.as_ref());
            }
            t @ 0x99ef_1141..=0x99ef_1146 => {
                let Some(occ) = msg_object::<dyn OccupantInterface>(msg) else { return true };
                match t {
                    0x99ef_1144 => {
                        self.do_occupant_shown(&occ, d(2) != 0, d(3));
                    }
                    0x99ef_1142 => self.do_occupant_inserted(&occ, d(2) != 0, d(3)),
                    0x99ef_1143 => self.do_occupant_removed(&occ, false, d(3)),
                    0x99ef_1141 => self.do_occupant_destroyed(&occ, false, d(3)),
                    0x99ef_1145 => self.do_occupant_changed(&occ, d(2) != 0, d(3)),
                    _ => self.do_occupant_moved(&occ, false, d(3)),
                }
            }
            _ => {}
        }
        true
    }
}

impl Serializable for ModelMaker {
    fn write(&self, s: &dyn OStream) -> bool {
        ModelMaker::write(self, s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        ModelMaker::read(self, s)
    }
    framework::gzclsid! {
        return CLSID_MODEL_MAKER
    }
}

#[cfg(test)]
mod tests_add_model_bounds;
#[cfg(test)]
mod tests_do_message;

impl av_iface::ModelMakerInterface for ModelMaker {
    fn init(&self) -> bool {
        ModelMaker::init(self)
    }
    fn shutdown(&self) -> bool {
        ModelMaker::shutdown(self)
    }
}

#[cfg(test)]
mod tests_shadow_vertex_count;

#[cfg(test)]
mod tests_port_fast_paths;

#[cfg(test)]
mod tests_tint_source {
    use super::tint_source;

    #[test]
    fn short_tint_level_is_zero_padded() {
        assert_eq!(&*tint_source(&[1, 2], 4), &[1, 2, 0, 0]);
        let full = [1, 2, 3, 4, 5];
        assert_eq!(tint_source(&full, 4).as_ptr(), full.as_ptr());
    }
}

#[cfg(test)]
mod tests_state {
    use super::*;
    use framework::message2::{Message2, MessageRef, StandardMessage};

    fn assert_send_sync<T: Send + Sync>() {}

    fn msg(t: u32) -> MessageRef {
        let m = StandardMessage::new();
        m.set_type(t);
        m
    }

    /// The plain-data core and the atomic field types carry no `Cell`, so they can cross threads.
    #[test]
    fn model_maker_core_state_is_send_and_sync() {
        assert_send_sync::<ModelMakerState>();
        assert_send_sync::<AtomicU8Field>();
        assert_send_sync::<AtomicI32Field>();
    }

    #[test]
    fn a_new_model_maker_has_the_constructor_values() {
        let mm = ModelMaker::new();
        assert_eq!((mm.zoom.get(), mm.rotation()), (-1, -1));
        assert_eq!((mm.old_zoom(), mm.old_rotation(), mm.new_zoom.get(), mm.new_rotation()), (-1, -1, -1, -1));
        assert_eq!(mm.load_radius(), [256; 5]);
        assert_eq!((mm.zoom_mask(), mm.rotation_mask(), mm.use_background_loader()), (0x1f, 15, 1));
        assert_eq!((mm.needs_unload.get(), mm.tutorial_restart.get(), mm.flag_5c.get()), (0, 0, 0));
        assert_eq!(mm.port_night(), None);
        assert_eq!(mm.rect48(), GridRect { x1: 0, y1: 0, x2: 0, y2: 0 });
    }

    #[test]
    fn accessors_store_and_return_each_field() {
        let mm = ModelMaker::new();
        mm.set_focus_x(-7);
        mm.set_focus_z(9);
        mm.set_tint([0.25, 0.5, 1.0]);
        mm.set_last_focus(u64::MAX);
        mm.set_rect_cc(GridRect { x1: 1, y1: 2, x2: 3, y2: 4 });
        assert_eq!((mm.focus_x(), mm.focus_z()), (-7, 9));
        assert_eq!(mm.tint(), [0.25, 0.5, 1.0]);
        assert_eq!(mm.last_focus(), u64::MAX);
        assert_eq!(mm.rect_cc(), GridRect { x1: 1, y1: 2, x2: 3, y2: 4 });
        mm.zoom.set(i32::MIN);
        mm.needs_unload.set(255);
        assert_eq!((mm.zoom.get(), mm.needs_unload.get()), (i32::MIN, 255));
    }

    /// A day/night flip drops the cross-zoom caches; the first call only records the mode.
    #[test]
    fn lighting_mode_flip_is_recorded_without_a_loader() {
        let mm = ModelMaker::new();
        mm.port_note_lighting_mode(false);
        assert_eq!(mm.port_night(), Some(false));
        mm.port_note_lighting_mode(false);
        mm.port_note_lighting_mode(true);
        assert_eq!(mm.port_night(), Some(true));
    }

    /// A message whose pointer slot is empty or null is ignored; a real pair is read back whole.
    #[test]
    fn int_pair_messages_tolerate_missing_pointers() {
        let m = msg(0xa6b7_9601);
        assert_eq!(msg_int_pair(&m, 2), None, "no data");
        m.set_data(2, 0);
        assert_eq!(msg_int_pair(&m, 2), None, "null pointer");
        let pair = [4i32, -3];
        m.set_data(2, pair.as_ptr() as u64);
        assert_eq!(msg_int_pair(&m, 2), Some((4, -3)));
        let mm = ModelMaker::new_rc();
        mm.flag_5c.set(1);
        assert!(mm.do_message(&msg(0xa6b7_9601)), "no payload: handled without a panic");
        assert_eq!((mm.pending_zoom.get(), mm.pending_rotation.get()), (0, 0));
    }

    #[test]
    fn view_filter_change_without_a_payload_is_ignored() {
        let mm = ModelMaker::new_rc();
        assert!(mm.do_message(&msg(<msg::ViewFilterChanged as MessageId>::ID)));
    }

    #[test]
    fn tint_source_pads_and_borrows() {
        assert_eq!(&*tint_source(&[], 3), &[0, 0, 0]);
        assert_eq!(&*tint_source(&[9, 9, 9], 0), &[9, 9, 9]);
    }
}
