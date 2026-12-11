//! The COM faces of the 3D resources the resource manager hands out: the model resource
//! (`ResModelRes`), the FSH texture resource (`FSHTextureRes`), and the model instance and
//! mesh-and-material objects the model makes. The data and the algorithms are in
//! [`crate::res_model`], [`crate::fsh_texture`] and [`crate::model`]; here is the persist resource
//! base (key, count) and the slot plumbing.
//!
//! Unlike the original game, the reference counts are the `Rc`'s (a clone is the add-ref, a drop
//! the release); `add_ref`/`release` only report the strong count. The resource object is created
//! empty by the factory and filled by a serial read, as in the original game; here the read result
//! replaces the empty data behind a `RefCell`.

use crate::model::DrawContextModel;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use av_iface::{
    MeshAndMaterialInterface, ModelInstanceAnimatedInterface, ModelInstanceInterface, PersistDBSerialRecord,
    ResModelInterface, ResTexture,
};
use framework::DynObj;
use framework::Object;
use persist::dbpf::TGI;
use persist::iface::{PersistResourceInterface, PersistResourceKey};

use crate::fsh_texture::{FSHTexture, IID_IS3D_RES_TEXTURE};
use crate::model::ModelInstance;
use crate::res_model::{IID_IGZPERSIST_RESOURCE, IID_IS3D_RES_MODEL, ModelData, ResModel, TYPE_S3D};
use crate::texture_binding::{TYPE_FSH, TextureBufferInfo};
use framework::cast::*;

/// The framework's `TextureBindingFactoryInterface` service as the av_scene3d pool trait: every call goes
/// through the interface (`GetBinding(key, &out)`, slot 0x20), as the original does.
struct ServiceFace(Rc<dyn av_iface::TextureBindingFactoryInterface>);

impl crate::texture_binding::TextureBindingFactoryInterface for ServiceFace {
    /// `TextureBindingFactoryInterface::GetBinding(PersistResourceKey const&, TextureBindingRef**)`
    /// (slot 0x20); the binding is the handle the interface hands out.
    fn get_binding_key(&self, key: &TGI) -> Option<crate::texture_binding::TextureBindingRef> {
        let k = PersistResourceKey { type_id: key.type_id, group_id: key.group_id, instance_id: key.instance_id };
        self.0.get_binding_by_key(&k).map(|b| (*b).clone())
    }
}

/// Runs `f` with the framework's `TextureBindingFactory` (the `TextureBindingFactoryInterface`
/// face of the service). Without the service (no framework) the original dereferences null; the
/// port panics.
fn with_binding_factory<R>(f: impl FnOnce(&dyn crate::texture_binding::TextureBindingFactoryInterface) -> R) -> R {
    let svc = av_iface::services::ctx()
        .try_texture_binding_factory_service()
        .expect("cRZSysServPtr<cIS3DTextureBindingFactory> (null in the original)");
    f(&ServiceFace(svc))
}

/// The record bytes from the current position: `get_size()` minus `get_position()`. Unlike the
/// original game, the readers of the port parse a byte slice (`persist::SerialRecord`), not the
/// record's typed slots; the bytes are the same.
fn record_bytes(rec: &dyn PersistDBSerialRecord) -> Option<Vec<u8>> {
    let n = rec.get_size().saturating_sub(rec.get_position());
    let mut buf = vec![0u8; n as usize];
    rec.get_field_void(&mut buf, n).then_some(buf)
}

// ---------------------------------------------------------------------------------------------
// ResModel
// ---------------------------------------------------------------------------------------------

/// Exists only in Avenue: a concrete face of [`ResModelRes`] (IID [`IID_S3D_RES_MODEL_PORT`]):
/// the model data the original's readers reach by casting the model interface to the concrete model
/// type. Unlike the original game, the interface lookup does not answer it; the IID is the port's
/// own, and no game code asks for it.
pub trait ResModelPort: Object {
    /// The model data (the reader's result).
    fn model(&self) -> Rc<ResModel>;
}
/// The port's own IID of [`ResModelPort`] ('3D', 1).
pub const IID_S3D_RES_MODEL_PORT: u32 = 0x5333_4401;
framework::interface_id!(dyn ResModelPort = IID_S3D_RES_MODEL_PORT);

/// Exists only in Avenue (B0444): [`ResModel::port_prewarm_textures`] of the model behind a
/// model interface face (0 for a model that is not the port's concrete model).
// The set type is fixed by `port_prewarm_textures`; a generic hasher would only be forwarded to it.
#[allow(clippy::implicit_hasher)]
pub fn port_prewarm_model_textures(
    res: &Rc<dyn ResModelInterface>,
    factory: &crate::texture_binding::TextureBindingFactory,
    seen: &mut std::collections::HashSet<(u32, u32)>,
    more: &mut dyn FnMut() -> bool,
) -> u32 {
    match ResModelRes::concrete(res) {
        Some(port) => port.model().port_prewarm_textures(factory, seen, more),
        None => 0,
    }
}

impl ResModelPort for ResModelRes {
    fn model(&self) -> Rc<ResModel> {
        ResModelRes::model(self)
    }
}

framework::concrete_slot!(ResModelRes);
framework::concrete_slot!(FSHTextureRes);
framework::concrete_slot!(ResSpriteAnimRes);
framework::concrete_slot!(ResSpriteAnimTableRes);

/// `ResModel` as a COM object: the `PersistResource` key and the model the factory's
/// `SerialRead` filled in.
pub struct ResModelRes {
    /// Weak self handle, so interface methods called on `&self` can hand out a reference to this model instance.
    me: Weak<ResModelRes>,
    key: Cell<TGI>,
    model: RefCell<Rc<ResModel>>,
}

impl ResModelRes {
    /// Only type id 0x5AD0E817 creates a model (zeroed members, animation mode 3). The iid must be the persist-resource base (0x456B8F1D) or the model interface (0x9AD0E7E3); otherwise the new model is dropped and the call fails. The reference count is the `Rc`.
    pub fn create(type_id: u32, iid: u32) -> Option<Rc<ResModelRes>> {
        if type_id != TYPE_S3D || !(iid == IID_IGZPERSIST_RESOURCE || iid == IID_IS3D_RES_MODEL) {
            return None;
        }
        let key = TGI { type_id: 0, group_id: 0, instance_id: 0 };
        let res = Rc::new_cyclic(|me| ResModelRes {
            me: me.clone(),
            key: Cell::new(key),
            model: RefCell::new(Rc::new(ResModel::empty(key))),
        });
        Self::publish_concrete(&res);
        Some(res)
    }

    /// Reads this model back from a persist database record, using the resource's key ([`ResModel::serial_read`]).
    pub fn serial_read(&self, rec: &dyn PersistDBSerialRecord) -> bool {
        let Some(bytes) = record_bytes(rec) else { return false };
        let mut r = persist::SerialRecord::from_data(bytes);
        match ResModel::serial_read(self.key.get(), &mut r) {
            Some(m) => {
                *self.model.borrow_mut() = Rc::new(m);
                true
            }
            None => false,
        }
    }

    /// The model data (the reader's result).
    pub fn model(&self) -> Rc<ResModel> {
        self.model.borrow().clone()
    }

    /// Replaces the model data, as a successful `SerialRead` does (tests of the crates that build
    /// a model by hand).
    pub fn set_model(&self, model: ResModel) {
        *self.model.borrow_mut() = Rc::new(model);
    }
}

impl Object for ResModelRes {
    // Supported faces: the persist-resource face (at offset 0x08), then the model interface itself. No other faces are answered, not even the base unknown face. The last face is the port's own concrete one (divergence, see [`ResModelPort`]).
    framework::interfaces! { ResModelRes {
        dyn PersistResourceInterface,
        dyn ResModelInterface,
        dyn ResModelPort,
        struct ResModelRes,
    } }
}

/// Exists only in Avenue: interface id for the concrete model face; the game does not define it.
pub const IID_PORT_S3D_RES_MODEL_RES: u32 = 0xffff_0d12;
impl framework::object::InterfaceId for ResModelRes {
    const IID: u32 = IID_PORT_S3D_RES_MODEL_RES;
}
framework::role_slot!(ResModelRes);

persist::persist_resource_base!(ResModelRes);

impl ResModelInterface for ResModelRes {
    /// Returns this model's animation info, stored at offset 0x88 and exposed through the `av_iface` placeholder pointer (readers cast it back, see [`anim_info_of`]).
    fn get_anim_info(&self) -> *mut av_iface::AnimInfo {
        let m = self.model.borrow();
        &raw const m.anim as *mut av_iface::AnimInfo
    }
    /// Creates a new reference-counted model instance and loads the given frame into its data (offset 0x08). On failure the instance is released and the call returns false, leaving `out` untouched. On success this model is set as the instance's resource and `out` receives the instance's interface face.
    fn get_model_instance(&self, frame_index: u32, out_instance: &mut Option<Rc<dyn ModelInstanceInterface>>) -> bool {
        let Some(me) = self.me.upgrade() else { return false };
        let model = self.model();
        let Some(inst) = with_binding_factory(|f| ModelInstance::new(model, frame_index, f)) else { return false };
        *out_instance = Some(ModelInstanceCom::new(inst, Some(me as Rc<dyn ResModelInterface>)));
        true
    }
    /// Same steps as the plain instance getter, but for an animated instance. Loads the frame into it; on failure it is released and the call returns false. On success this model is set as its resource and the instance is returned in `out`.
    fn get_model_instance_animated(
        &self,
        frame_index: u32,
        out_instance: &mut Option<Rc<dyn ModelInstanceAnimatedInterface>>,
    ) -> bool {
        let Some(me) = self.me.upgrade() else { return false };
        let model = self.model();
        let anim = crate::animated_model::ModelInstanceAnimated::new();
        // Unlike the original game, the globals the original reads go through `services`.
        *anim.services.borrow_mut() = Some(Rc::new(GameMeshAnimServices));
        let ok = {
            let mut b = anim.base.borrow_mut();
            with_binding_factory(|f| model.get_model_frame(frame_index, &mut b.data, f))
        };
        if !ok {
            return false;
        }
        anim.base.borrow_mut().set_model_resource(Some(model));
        *out_instance = Some(ModelInstanceAnimatedCom::new(anim, Some(me as Rc<dyn ResModelInterface>)));
        true
    }
    /// Interface wrapper around [`ResModel::get_mesh_and_material`].
    fn get_mesh_and_material(
        &self,
        mesh_index: u32,
        out_mesh_and_material: &mut Option<Rc<dyn MeshAndMaterialInterface>>,
    ) -> bool {
        let model = self.model();
        let Some(mm) = with_binding_factory(|f| model.get_mesh_and_material(mesh_index, f)) else { return false };
        let mm = Rc::try_unwrap(mm).expect("new cS3DMeshAndMaterial");
        *out_mesh_and_material = Some(MeshAndMaterialCom::new(mm.data));
        true
    }
    /// Interface wrapper around [`ResModel::model_bounds`]: fills in the model's bounding box.
    fn get_model_bounds(&self, out_bounds: &mut av_iface::BoundingBox) {
        let b = self.model.borrow().model_bounds();
        out_bounds.min = av_iface::Vector3 { x: b.min[0], y: b.min[1], z: b.min[2] };
        out_bounds.max = av_iface::Vector3 { x: b.max[0], y: b.max[1], z: b.max[2] };
    }
    /// Fills the given frame's data into the av_scene3d [`ModelData`] (wrapper of [`ResModel::get_model_frame`]).
    fn get_model_frame(&self, frame_index: u32, out_model_data: &mut av_iface::ModelData) -> bool {
        let model = self.model();
        with_binding_factory(|f| model.get_model_frame(frame_index, out_model_data, f))
    }
}

/// The av_scene3d animation info of a model this module made (stored at offset 0x88).
///
/// # Safety
/// `p` must come from [`ResModelRes::get_anim_info`] of a model still alive.
/// The model it belongs to: readers reach the reg-point map at `anim + 0x20` (offset 0xA8 in the model).
///
/// # Safety
/// `p` must come from `get_anim_info` of a port object (it points at `ResModel::anim` of a live model).
// `model` is the start of a live `ResModel`, so it is aligned for that type.
#[allow(clippy::cast_ptr_alignment)]
pub unsafe fn res_model_of_anim_info<'a>(p: *mut av_iface::AnimInfo) -> &'a ResModel {
    let off = std::mem::offset_of!(ResModel, anim);
    // SAFETY: per the contract, `p` points at the `anim` field of a live `ResModel`, so stepping back by the
    // field's offset stays inside that allocation and lands on the model.
    let model = unsafe { (p as *const u8).sub(off) };
    // SAFETY: `model` is the start of that live, aligned `ResModel`.
    unsafe { &*(model.cast::<ResModel>()) }
}

///
/// # Safety
/// `p` must point at a live `crate::res_model::AnimInfo` (the layout `av_iface::AnimInfo` mirrors), valid
/// for `'a`.
pub unsafe fn anim_info_of<'a>(p: *mut av_iface::AnimInfo) -> &'a crate::res_model::AnimInfo {
    // SAFETY: per the contract above.
    unsafe { &*(p as *const crate::res_model::AnimInfo) }
}

// ---------------------------------------------------------------------------------------------
// ModelInstance, MeshAndMaterial
// ---------------------------------------------------------------------------------------------

/// The three mesh slots of a mesh-and-material object, each holding three pointers. In the original game
/// they are the frame's own mesh list: three auto-ref-counted slots that each own a reference.
/// The processor swaps the vertex array in place ([`assign_vertex_array`]), and the frame loader assigns all
/// three on a frame load.
/// Unlike the original game, the frame here keeps `Option<Arc<_>>`s, and `Arc::into_raw` points past the
/// header, so the slots are a separate vector. Every non-null pointer owns one strong count (from
/// `Arc::into_raw` of a clone), released when it is replaced and on drop.
/// Earlier versions stored borrowed pointers (`Arc::as_ptr`), and the processor's `assign_vertex_array`
/// released a count it never owned, freeing arrays the model resource still held.
pub struct MeshSlots {
    slots: Vec<av_iface::ModelMesh>,
    /// The frame's meshes the slots were last assigned from (to tell a frame load from a no-op).
    synced: Vec<crate::res_model::ModelMesh>,
}

impl MeshSlots {
    /// Slots owning a reference to each array of `data`'s meshes.
    pub fn new(model_data: &ModelData) -> Self {
        let mut s = MeshSlots { slots: Vec::new(), synced: Vec::new() };
        s.assign(model_data);
        s
    }

    fn owned<T>(a: Option<&Arc<T>>) -> *mut c_void {
        a.map_or(std::ptr::null_mut(), |a| Arc::into_raw(a.clone()) as *mut c_void)
    }

    /// Releases the strong count a slot pointer owns (null = none).
    ///
    /// # Safety
    /// `p` is null or an `Arc::into_raw::<T>` pointer that owns one strong count.
    unsafe fn release<T>(p: *mut c_void) {
        if !p.is_null() {
            // SAFETY: non-null and, per the contract, an `Arc::into_raw::<T>` pointer owning one strong count.
            unsafe { Arc::decrement_strong_count(p as *const T) };
        }
    }

    fn release_all(&mut self) {
        for m in self.slots.drain(..) {
            // SAFETY: each pointer is null or owns one count (`owned`, or the processor's
            // `assign_vertex_array`), with the array type matching its field.
            unsafe {
                Self::release::<crate::res_model::VertexArray>(m.vertices);
                Self::release::<crate::res_model::IndexArray>(m.indices);
                Self::release::<crate::res_model::PrimitiveArray>(m.primitives);
            }
        }
    }

    /// Every slot assigned from `data` (the `AutoRefCount` assignments of `GetModelFrame`:
    /// the new reference taken, the old one released).
    fn assign(&mut self, model_data: &ModelData) {
        let new: Vec<av_iface::ModelMesh> = model_data
            .meshes
            .iter()
            .map(|m| av_iface::ModelMesh {
                vertices: Self::owned(m.vertices.as_ref()),
                indices: Self::owned(m.indices.as_ref()),
                primitives: Self::owned(m.prims.as_ref()),
            })
            .collect();
        self.release_all();
        self.slots = new;
        self.synced = model_data.meshes.clone();
    }

    /// After a call that may have loaded a frame into `data`: when it did (an array or the mesh
    /// count changed), every slot is assigned again, as `GetModelFrame` does; otherwise the slots
    /// stay as they are (a processor's vertex arrays stay, as in the original, where a no-op
    /// `SetFrame` does not touch the meshes).
    pub fn sync(&mut self, model_data: &ModelData) {
        fn same<T>(a: Option<&Arc<T>>, b: Option<&Arc<T>>) -> bool {
            match (a, b) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            }
        }
        let unchanged = self.synced.len() == model_data.meshes.len()
            && self.synced.iter().zip(&model_data.meshes).all(|(a, b)| {
                same(a.vertices.as_ref(), b.vertices.as_ref())
                    && same(a.indices.as_ref(), b.indices.as_ref())
                    && same(a.prims.as_ref(), b.prims.as_ref())
            });
        if !unchanged {
            self.assign(model_data);
        }
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// The slot `i` (`Mesh(i)`; unchecked in the original, a panic here).
    pub fn slot_ptr(&mut self, i: usize) -> *mut av_iface::ModelMesh {
        &raw mut self.slots[i]
    }
}

impl Drop for MeshSlots {
    /// `~vector<ModelMesh>`: each `AutoRefCount` releases its reference.
    fn drop(&mut self) {
        self.release_all();
    }
}

/// `Mesh(i)` of a `RefCell<MeshSlots>`: an interior pointer, as the original's (no borrow is held
/// after the call; the caller uses the pointer while the object lives).
fn slot_of(slots: &RefCell<MeshSlots>, i: u32) -> *mut av_iface::ModelMesh {
    // SAFETY: no `RefCell` borrow is held across this call (the slots are only borrowed inside
    // MeshSlots' own methods); the pointer is used as the original's interior pointer.
    unsafe { (*slots.as_ptr()).slot_ptr(i as usize) }
}

/// Interior pointer to material `index` of the frame at `data`, as the original's.
///
/// Panics when `index` is out of range.
///
/// # Safety
/// `data` points at the live frame of an object that outlives every use of the returned pointer, and no
/// `RefCell` borrow of that frame is held across the call (only the raw interior pointer escapes).
unsafe fn material_ptr(data: *mut ModelData, index: u32) -> *mut av_iface::Material {
    // SAFETY: per the contract, `data` is live and unborrowed for the duration of this call.
    let data = unsafe { &mut *data };
    &raw mut data.materials[index as usize]
}

/// Model instance handed out as a COM object by the model's instance getters.
pub struct ModelInstanceCom {
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): Pick and Draw hand `this` out from an
    /// interface method the game calls on `&self`.
    me: Weak<ModelInstanceCom>,
    pub inst: RefCell<ModelInstance>,
    /// The model as a model interface face; `inst` keeps the data.
    res: Option<Rc<dyn ResModelInterface>>,
    views: RefCell<MeshSlots>,
}

impl ModelInstanceCom {
    pub fn new(inst: ModelInstance, res: Option<Rc<dyn ResModelInterface>>) -> Rc<Self> {
        let views = RefCell::new(MeshSlots::new(&inst.data));
        Rc::new_cyclic(|me| ModelInstanceCom { me: me.clone(), inst: RefCell::new(inst), res, views })
    }
}

impl Object for ModelInstanceCom {
    // Answers queries for interface ids 0x26A68449, 0x26A68448 and 1 only.
    framework::interfaces! { ModelInstanceCom {
        dyn ModelInstanceInterface,
        dyn MeshAndMaterialInterface,
        dyn Object,
    } }
}

impl ModelInstanceInterface for ModelInstanceCom {
    fn as_mesh_and_material(&self) -> Option<std::rc::Rc<dyn av_iface::MeshAndMaterialInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::MeshAndMaterialInterface>)
    }
    /// Returns the owning object, if one is set.
    fn get_owner(&self) -> Option<Rc<dyn Object>> {
        self.inst.borrow().get_owner()
    }
    /// Sets the owning object, or clears it when `None`.
    fn set_owner(&self, owner: Option<&Rc<dyn Object>>) {
        self.inst.borrow_mut().set_owner(owner);
    }
    /// Returns the custom data pointer stored on this instance.
    fn get_custom_data(&self) -> *mut c_void {
        self.inst.borrow().get_custom_data() as *mut c_void
    }
    /// Stores an opaque custom data pointer on this instance.
    fn set_custom_data(&self, data_ptr: *mut c_void) {
        self.inst.borrow_mut().set_custom_data(data_ptr as usize);
    }
    /// Writes this instance's local bounding box into the out parameter.
    fn get_bounds(&self, out_bounds: &mut av_iface::BoundingBox) {
        let b = self.inst.borrow_mut().bounds();
        out_bounds.min = av_iface::Vector3 { x: b.min[0], y: b.min[1], z: b.min[2] };
        out_bounds.max = av_iface::Vector3 { x: b.max[0], y: b.max[1], z: b.max[2] };
    }
    /// Writes this instance's bounding box in world space into the out parameter.
    fn get_world_bounds(&self, out_bounds: &mut av_iface::BoundingBox) {
        self.inst.borrow_mut().get_world_bounds(out_bounds);
    }
    /// Writes this instance's transform into the out parameter.
    fn get_transform(&self, out_transform: &mut av_iface::Transform) {
        let mut x = crate::camera::Xform { counter: 0, flags: 0, rot: [0.0; 9], trans: [0.0; 3], scale: 0.0 };
        crate::animated_model::transform_to_xform(out_transform, &mut x);
        self.inst.borrow().get_transform(&mut x);
        *out_transform = crate::animated_model::xform_to_transform(&x);
    }
    /// Sets this instance's transform.
    fn set_transform(&self, transform: &av_iface::Transform) {
        let mut x = crate::camera::Xform { counter: 0, flags: 0, rot: [0.0; 9], trans: [0.0; 3], scale: 0.0 };
        crate::animated_model::transform_to_xform(transform, &mut x);
        self.inst.borrow_mut().set_transform(&x);
    }
    /// Runs a pick test against this instance with the given pick context, using the model pick helper with both of this instance's faces. No borrow is held across the call, because the pick calls back into the instance.
    fn pick(&self, pick_context: &mut av_iface::PickContext) -> bool {
        let Some(me) = self.me.upgrade() else { return false };
        let (i, m) = (me.clone() as Rc<dyn ModelInstanceInterface>, me as Rc<dyn MeshAndMaterialInterface>);
        av_iface::services::ctx().view_utility_statics().model_pick(pick_context, Some(&i), Some(&m))
    }
    /// Draws this instance with the draw context, passing the given force flag, and returns true. The draw attributes are copied out and back so no borrow is held while the draw context calls back into the instance.
    fn draw(&self, draw_context: &av_iface::DrawContext, force: bool) -> bool {
        let Some(me) = self.me.upgrade() else { return false };
        let (i, m) = (me.clone() as Rc<dyn ModelInstanceInterface>, me as Rc<dyn MeshAndMaterialInterface>);
        let dc: &::av_iface::DrawContext = draw_context;
        let mut attrs = self.inst.borrow().draw_attributes;
        dc.render_model_instance(Some(&i), Some(&m), &mut attrs, force);
        self.inst.borrow_mut().draw_attributes = attrs;
        true
    }
    /// Returns the instance's property flags.
    fn get_properties(&self) -> i32 {
        self.inst.borrow().get_properties()
    }
    /// Sets the instance's property flags.
    fn set_properties(&self, properties: i32) {
        self.inst.borrow_mut().set_properties(properties);
    }
    /// Returns the five draw-attribute words.
    fn get_draw_attributes(&self) -> [u32; 5] {
        self.inst.borrow().get_draw_attributes()
    }
    /// Sets the draw attributes.
    fn set_draw_attributes(&self, out_draw_attributes: &mut av_iface::DrawAttributeWords) {
        self.inst.borrow_mut().set_draw_attributes(out_draw_attributes);
    }
    /// Writes the instance's sort value into the out parameter.
    fn get_sort_value(&self, out_sort_value: &mut u32) {
        *out_sort_value = self.inst.borrow().sort_value();
    }
    /// Returns the model resource this instance uses (stored at offset 0x48).
    fn get_res_model(&self) -> Option<Rc<dyn ResModelInterface>> {
        self.res.clone()
    }
}

impl MeshAndMaterialInterface for ModelInstanceCom {
    /// Number of mesh slots in this mesh-and-material.
    fn mesh_count(&self) -> i32 {
        self.inst.borrow().data.meshes.len().trunc::<i32>()
    }
    /// Returns a pointer to the mesh at the given index. The index is not bounds-checked.
    fn mesh(&self, mesh_index: u32) -> *const av_iface::ModelMesh {
        slot_of(&self.views, mesh_index).cast_const()
    }
    /// Returns a mutable pointer to the mesh at the given index. The index is not bounds-checked.
    fn mesh_mut(&self, mesh_index: u32) -> *mut av_iface::ModelMesh {
        slot_of(&self.views, mesh_index)
    }
    /// Returns a pointer to the material at the given index.
    fn material(&self, material_index: u32) -> *const av_iface::Material {
        self.material_mut(material_index)
    }
    /// Returns a mutable pointer to the material at the given index. Materials are laid out 80 bytes apart.
    fn material_mut(&self, material_index: u32) -> *mut av_iface::Material {
        // SAFETY: the frame lives in `inst`, owned by this object; no `borrow_mut` of `inst` is held.
        unsafe { material_ptr(&raw mut (*self.inst.as_ptr()).data, material_index) }
    }
}

/// Mesh-and-material object as a COM object, returned by the model's mesh-and-material getter.
pub struct MeshAndMaterialCom {
    pub data: RefCell<ModelData>,
    views: RefCell<MeshSlots>,
}

impl MeshAndMaterialCom {
    pub fn new(model_data: ModelData) -> Rc<Self> {
        let views = RefCell::new(MeshSlots::new(&model_data));
        Rc::new(MeshAndMaterialCom { data: RefCell::new(model_data), views })
    }
}

impl Object for MeshAndMaterialCom {
    // Answers queries for interface ids 0x26A68448 and 1 only.
    framework::interfaces! { MeshAndMaterialCom {
        dyn MeshAndMaterialInterface,
        dyn Object,
    } }
}

impl MeshAndMaterialInterface for MeshAndMaterialCom {
    /// Number of mesh slots in this mesh-and-material.
    fn mesh_count(&self) -> i32 {
        self.views.borrow().len().trunc::<i32>()
    }
    /// Returns a const pointer to the mesh at the given index.
    fn mesh(&self, index: u32) -> *const av_iface::ModelMesh {
        slot_of(&self.views, index).cast_const()
    }
    /// Returns a mutable pointer to the mesh at the given index.
    fn mesh_mut(&self, index: u32) -> *mut av_iface::ModelMesh {
        slot_of(&self.views, index)
    }
    /// Returns a const pointer to the material at the given index.
    fn material(&self, index: u32) -> *const av_iface::Material {
        self.material_mut(index)
    }
    /// Returns a mutable pointer to the material at the given index.
    fn material_mut(&self, index: u32) -> *mut av_iface::Material {
        // SAFETY: the frame lives in `data`, owned by this object; no borrow of `data` is held.
        unsafe { material_ptr(self.data.as_ptr(), index) }
    }
}

// ---------------------------------------------------------------------------------------------
// FSHTexture
// ---------------------------------------------------------------------------------------------

/// The FSH texture as a COM object. `info` is the texture buffer info; its level slices point into
/// `tex`'s file bytes (declared first, so it drops before them).
pub struct FSHTextureRes {
    key: Cell<TGI>,
    info: RefCell<Box<TextureBufferInfo<'static>>>,
    tex: RefCell<Option<Box<FSHTexture>>>,
}

/// Detaches one mip level slice from the borrow of the texture that owns its bytes, so the buffer info stored
/// next to that texture can keep it. The texture interface hands the info out by pointer, with the level data
/// pointing into the resource's own file bytes, so the resource has to refer to itself here.
///
/// # Safety
/// The bytes must stay allocated, unmoved and unmodified for as long as the returned slice can be reached.
unsafe fn detach_level(level: &[u8]) -> &'static [u8] {
    // SAFETY: pointer and length come from a valid slice; the caller keeps the bytes alive.
    unsafe { std::slice::from_raw_parts(level.as_ptr(), level.len()) }
}

fn empty_buf_info() -> TextureBufferInfo<'static> {
    TextureBufferInfo { frames: 0, levels: 0, width: 0, height: 0, format: 0, data_type: 0, level_data: Vec::new() }
}

impl FSHTextureRes {
    /// Creates an FSH texture for type 0x7AB50E44 only.
    /// The info-only flag comes from the fourth argument, then the object is queried for the requested interface. If that query fails, the texture is dropped.
    /// The info-only flag is not retained: the resource manager passes 0, and an info-only read always fails ([`FSHTexture::read`]).
    pub fn create(type_id: u32, iid: u32) -> Option<Rc<FSHTextureRes>> {
        if type_id != TYPE_FSH || !(iid == IID_IS3D_RES_TEXTURE || iid == IID_IGZPERSIST_RESOURCE) {
            return None;
        }
        let res = Rc::new(FSHTextureRes {
            key: Cell::new(TGI { type_id: 0, group_id: 0, instance_id: 0 }),
            info: RefCell::new(Box::new(empty_buf_info())),
            tex: RefCell::new(None),
        });
        Self::publish_concrete(&res);
        Some(res)
    }

    /// Serial-reads this texture via [`FSHTexture::serial_read`], for a resource of its type that is not info-only.
    pub fn serial_read(&self, rec: &dyn PersistDBSerialRecord) -> bool {
        let Some(bytes) = record_bytes(rec) else { return false };
        let key = self.key.get();
        let Some(t) = FSHTexture::serial_read(key, key.type_id, &bytes, false) else { return false };
        let t = Box::new(t);
        let b = t.buf_info();
        let info = TextureBufferInfo {
            frames: b.frames,
            levels: b.levels,
            width: b.width,
            height: b.height,
            format: b.format,
            data_type: b.data_type,
            // SAFETY: the slices point into the boxed texture's file bytes, which stay put and unmodified
            // while `tex` holds them; `info` is replaced before `tex` (and dropped before it).
            level_data: b.level_data.iter().map(|s| unsafe { detach_level(s) }).collect(),
        };
        **self.info.borrow_mut() = info;
        *self.tex.borrow_mut() = Some(t);
        true
    }
}

impl Object for FSHTextureRes {
    // Exposes the persistent-resource and texture interfaces only.
    // The final face is this crate's own concrete type. The factory's serial read downcasts the resource to it, and it has no interface ID of its own.
    framework::interfaces! { FSHTextureRes {
        dyn PersistResourceInterface,
        dyn ResTexture,
        struct FSHTextureRes,
    } }
}

/// Interface ID for the concrete texture face. This crate defines it; it is not an external interface.
pub const IID_PORT_S3D_FSH_TEXTURE_RES: u32 = 0xffff_0d11;
impl framework::object::InterfaceId for FSHTextureRes {
    const IID: u32 = IID_PORT_S3D_FSH_TEXTURE_RES;
}
framework::role_slot!(FSHTextureRes);

persist::persist_resource_base!(FSHTextureRes);

impl ResTexture for FSHTextureRes {
    /// Returns a pointer to the texture buffer info stored in this texture.
    fn get_buf_info(&self) -> *const av_iface::TextureBufferInfo<'_> {
        let b = self.info.borrow();
        &raw const **b
    }
}

// ---------------------------------------------------------------------------------------------
// ModelInstanceAnimated
// ---------------------------------------------------------------------------------------------

/// The services of [`ModelInstanceAnimated`] in the game: `SL::spRM` and the framework's
/// TextureBindingFactoryInterface service (what the original reaches through globals).
pub struct GameMeshAnimServices;

/// The framework's texture-binding factory as the av_scene3d trait (the pool of
/// `TextureBindingFactory`).
struct ServiceBindingFactory;

impl crate::texture_binding::TextureBindingFactoryInterface for ServiceBindingFactory {
    fn get_binding_key(&self, key: &TGI) -> Option<crate::texture_binding::TextureBindingRef> {
        with_binding_factory(|f| f.get_binding_key(key))
    }
}

impl crate::animated_model::MeshAnimServices for GameMeshAnimServices {
    /// `SL::spRM->GetResource(key, ResModelInterface 0x9AD0E7E3, &model, 0, 0)`.
    fn get_res_model(&self, key: &TGI) -> Option<Rc<ResModel>> {
        let k = PersistResourceKey { type_id: key.type_id, group_id: key.group_id, instance_id: key.instance_id };
        let res = av_iface::sl::get_resource::<dyn ResModelInterface>(&k)?;
        ResModelRes::concrete(&res).map(|r| r.model())
    }
    fn texture_binding_factory(&self) -> Option<Rc<dyn crate::texture_binding::TextureBindingFactoryInterface>> {
        Some(Rc::new(ServiceBindingFactory))
    }
}

/// The model instance animated as a COM object, holding the [`ModelInstanceAnimated`] data and exposing the model-instance-animated, model-instance and mesh-and-material interfaces.
/// Handed out by the owning resource model's instance getter.
pub struct ModelInstanceAnimatedCom {
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): Pick, Draw and `AsModelInstance` hand `this` out from an
    /// interface method the game calls on `&self`.
    me: Weak<ModelInstanceAnimatedCom>,
    pub anim: crate::animated_model::ModelInstanceAnimated,
    /// The model as a model interface face, taken from the base object.
    res: Option<Rc<dyn ResModelInterface>>,
    views: RefCell<MeshSlots>,
}

impl ModelInstanceAnimatedCom {
    pub fn new(anim: crate::animated_model::ModelInstanceAnimated, res: Option<Rc<dyn ResModelInterface>>) -> Rc<Self> {
        let views = RefCell::new(MeshSlots::new(&anim.base.borrow().data));
        Rc::new_cyclic(|me| ModelInstanceAnimatedCom { me: me.clone(), anim, res, views })
    }
    /// The mesh slots follow a frame the call loaded into the instance ([`MeshSlots::sync`]).
    fn refresh_views(&self) {
        self.views.borrow_mut().sync(&self.anim.base.borrow().data);
    }
}

impl Object for ModelInstanceAnimatedCom {
    // Answers IID 0xA818EDD8 directly. Other IIDs are delegated to the embedded base model instance at offset 0x08, which handles 0x26A68449, 0x26A68448 and 1.
    framework::interfaces! { ModelInstanceAnimatedCom {
        dyn ModelInstanceAnimatedInterface,
        dyn ModelInstanceInterface,
        dyn MeshAndMaterialInterface,
        dyn Object,
    } }
}

/// The model instance interface methods forward to the base model instance (the same bodies as
/// [`ModelInstanceCom`]).
impl ModelInstanceInterface for ModelInstanceAnimatedCom {
    fn as_mesh_and_material(&self) -> Option<std::rc::Rc<dyn av_iface::MeshAndMaterialInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::MeshAndMaterialInterface>)
    }
    fn as_animated(&self) -> Option<std::rc::Rc<dyn av_iface::ModelInstanceAnimatedInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::ModelInstanceAnimatedInterface>)
    }
    /// Returns the owner of this instance, if one is set.
    fn get_owner(&self) -> Option<Rc<dyn Object>> {
        self.anim.base.borrow().get_owner()
    }
    /// Sets the owner of this instance. Passing None clears it.
    fn set_owner(&self, new_owner: Option<&Rc<dyn Object>>) {
        self.anim.base.borrow_mut().set_owner(new_owner);
    }
    /// Returns the custom data pointer stored on this instance.
    fn get_custom_data(&self) -> *mut c_void {
        self.anim.base.borrow().get_custom_data() as *mut c_void
    }
    /// Stores the custom data pointer on this instance.
    fn set_custom_data(&self, data_ptr: *mut c_void) {
        self.anim.base.borrow_mut().set_custom_data(data_ptr as usize);
    }
    /// Writes this instance's bounds into the given box.
    fn get_bounds(&self, out_bounding_box: &mut av_iface::BoundingBox) {
        let b = self.anim.base.borrow_mut().bounds();
        out_bounding_box.min = av_iface::Vector3 { x: b.min[0], y: b.min[1], z: b.min[2] };
        out_bounding_box.max = av_iface::Vector3 { x: b.max[0], y: b.max[1], z: b.max[2] };
    }
    /// Writes the bounds in world space into the given box.
    fn get_world_bounds(&self, out_bounding_box: &mut av_iface::BoundingBox) {
        self.anim.base.borrow_mut().get_world_bounds(out_bounding_box);
    }
    /// Writes this instance's transform into the given value.
    fn get_transform(&self, out_transform: &mut av_iface::Transform) {
        let mut x = crate::camera::Xform { counter: 0, flags: 0, rot: [0.0; 9], trans: [0.0; 3], scale: 0.0 };
        crate::animated_model::transform_to_xform(out_transform, &mut x);
        self.anim.base.borrow().get_transform(&mut x);
        *out_transform = crate::animated_model::xform_to_transform(&x);
    }
    /// Replaces this instance's transform.
    fn set_transform(&self, transform: &av_iface::Transform) {
        let mut x = crate::camera::Xform { counter: 0, flags: 0, rot: [0.0; 9], trans: [0.0; 3], scale: 0.0 };
        crate::animated_model::transform_to_xform(transform, &mut x);
        self.anim.base.borrow_mut().set_transform(&x);
    }
    /// Picks this instance through the view utilities' model pick, using this instance's two faces.
    /// No borrow is held across the call, since the pick calls back into the instance.
    fn pick(&self, pick_context: &mut av_iface::PickContext) -> bool {
        let Some(me) = self.me.upgrade() else { return false };
        let (i, m) = (me.clone() as Rc<dyn ModelInstanceInterface>, me as Rc<dyn MeshAndMaterialInterface>);
        av_iface::services::ctx().view_utility_statics().model_pick(pick_context, Some(&i), Some(&m))
    }
    /// Draws this instance through the draw context, passing a copy of the draw attributes. Returns true.
    /// The attributes are copied out and written back, so no borrow is held while the context calls back into the instance.
    fn draw(&self, draw_context: &av_iface::DrawContext, is_flag_set: bool) -> bool {
        let Some(me) = self.me.upgrade() else { return false };
        let (i, m) = (me.clone() as Rc<dyn ModelInstanceInterface>, me as Rc<dyn MeshAndMaterialInterface>);
        let dc: &::av_iface::DrawContext = draw_context;
        let mut attrs = self.anim.base.borrow().draw_attributes;
        dc.render_model_instance(Some(&i), Some(&m), &mut attrs, is_flag_set);
        self.anim.base.borrow_mut().draw_attributes = attrs;
        true
    }
    /// Returns the instance's property flags.
    fn get_properties(&self) -> i32 {
        self.anim.base.borrow().get_properties()
    }
    /// Sets the instance's property flags.
    fn set_properties(&self, properties: i32) {
        self.anim.base.borrow_mut().set_properties(properties);
    }
    /// Returns the draw attributes as five 32-bit words.
    fn get_draw_attributes(&self) -> [u32; 5] {
        self.anim.base.borrow().get_draw_attributes()
    }
    /// Sets the draw attributes from the given value.
    fn set_draw_attributes(&self, out_draw_attributes: &mut av_iface::DrawAttributeWords) {
        self.anim.base.borrow_mut().set_draw_attributes(out_draw_attributes);
    }
    /// Writes the instance's sort value into the output.
    fn get_sort_value(&self, out_sort_value: &mut u32) {
        *out_sort_value = self.anim.base.borrow().sort_value();
    }
    /// Returns the resource model this instance refers to.
    fn get_res_model(&self) -> Option<Rc<dyn ResModelInterface>> {
        self.res.clone()
    }
}

impl MeshAndMaterialInterface for ModelInstanceAnimatedCom {
    /// Returns the number of meshes.
    fn mesh_count(&self) -> i32 {
        self.anim.base.borrow().data.meshes.len().trunc::<i32>()
    }
    /// Returns a const pointer to the mesh at the given index. The index is not range-checked.
    fn mesh(&self, index: u32) -> *const av_iface::ModelMesh {
        slot_of(&self.views, index).cast_const()
    }
    /// Returns a mutable pointer to the mesh at the given index.
    fn mesh_mut(&self, index: u32) -> *mut av_iface::ModelMesh {
        slot_of(&self.views, index)
    }
    /// Returns a const pointer to the material at the given index.
    fn material(&self, index: u32) -> *const av_iface::Material {
        self.material_mut(index)
    }
    /// Returns a mutable pointer to the material at the given index. Each material is 80 bytes, so the index is scaled by that stride.
    fn material_mut(&self, index: u32) -> *mut av_iface::Material {
        // SAFETY: the frame lives in `anim.base`, owned by this object; no `borrow_mut` of it is held.
        unsafe { material_ptr(&raw mut (*self.anim.base.as_ptr()).data, index) }
    }
}

impl ModelInstanceAnimatedInterface for ModelInstanceAnimatedCom {
    /// Returns this object viewed as a model instance (the same object).
    fn as_model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn ModelInstanceInterface>)
    }
    /// Sets the position. Returns a bool.
    fn set_position(&self, position: &av_iface::Vector3) -> bool {
        self.anim.set_position(position) != 0
    }
    framework::delegate! { to self.anim;
        /// Sets the orientation from a direction vector.
        fn set_orientation(&self, direction: &av_iface::Vector3) -> i32;
        /// Sets the orientation from a direction vector and an up vector.
        fn set_orientation_with_up(&self, direction: &av_iface::Vector3, up: &av_iface::Vector3) -> i32;
        /// Converts a point from model space to world space, in place.
        fn model_point_to_world_point(&self, out_point: &mut av_iface::Vector3);
        /// Converts a model-space point given as x, y, z floats to world space, in place.
        fn model_point_to_world_point_xyz(&self, out_point_xyz: &mut [f32; 3]);
        /// Converts a model-space vector to world space, in place.
        fn model_vector_to_world_vector(&self, out_direction: &mut av_iface::Vector3);
        /// Converts a model-space vector given as x, y, z floats to world space, in place.
        fn model_vector_to_world_vector_xyz(&self, out_direction_xyz: &mut [f32; 3]);
    }
    fn set_zoom_and_rotation(&self, zoom: i32, rotation: i32) -> i32 {
        let r = self.anim.set_zoom_and_rotation(zoom, rotation);
        self.refresh_views();
        r
    }
    fn set_frameset(&self, frameset: i32) -> i32 {
        let r = self.anim.set_frameset(frameset);
        self.refresh_views();
        r
    }
    fn set_frame(&self, frame: i32) -> i32 {
        let r = self.anim.set_frame(frame);
        self.refresh_views();
        r
    }
    framework::delegate! { to self.anim;
        fn get_frame(&self) -> i32;
        fn get_frame_count(&self) -> i32;
    }
    fn increment_frame(&self) -> i32 {
        let r = self.anim.increment_frame();
        self.refresh_views();
        r
    }
    /// Always returns 0.
    fn set_auto_frame_rate(&self, auto_frame_rate: f32) -> i32 {
        self.anim.set_auto_frame_rate(auto_frame_rate)
    }
    fn do_auto_frame_update(&self, value: f32) -> i32 {
        let r = self.anim.do_auto_frame_update(value);
        self.refresh_views();
        r
    }
    fn set_play_mode(&self, play_mode: i32) {
        self.anim.set_play_mode(play_mode);
    }
    /// Returns the resource's interior animation info, read back with [`anim_info_of`].
    fn get_anim_info(&self) -> *mut av_iface::AnimInfo {
        let b = self.anim.base.borrow();
        let res = b
            .res_model
            .as_ref()
            .expect("cS3DModelInstanceAnimated::GetAnimInfo: null resource (crash in the original)");
        &raw const res.anim as *mut av_iface::AnimInfo
    }
    framework::delegate! { to self.anim;
        fn set_opacity(&self, enabled: bool, opacity: f32) -> i32;
        fn set_highlight(&self, highlight_level: i32) -> i32;
        fn set_self_illuminated(&self, illuminated: bool) -> i32;
    }
}

// ---------------------------------------------------------------------------------------------
// ResSpriteAnim, ResSpriteAnimTable and ModelInstanceAnimatedSprite
// ---------------------------------------------------------------------------------------------

use crate::animated_model::{ModelInstanceAnimatedSprite, SpriteResourceSource};
use crate::sprite_anim::{ResSpriteAnim, ResSpriteAnimTable, TYPE_SPRITE_ANIM, TYPE_SPRITE_ANIM_TABLE};
use av_iface::{ResSpriteAnimInterface, ResSpriteAnimTableInterface};

/// Exists only in Avenue: a concrete face of [`ResSpriteAnimRes`] (IID
/// [`IID_S3D_RES_SPRITE_ANIM_PORT`]): the animation data the original reaches by casting the
/// sprite-animation interface to its class. Unlike the original game, the IID is the port's own and
/// is not in the original's interface lookup.
pub trait ResSpriteAnimPort: Object {
    /// The animation data (the reader's result).
    fn anim(&self) -> Rc<ResSpriteAnim>;
    /// Replaces the data with the animation the reader produced for this empty object.
    fn set_anim(&self, a: Rc<ResSpriteAnim>);
}
/// The port's own IID of [`ResSpriteAnimPort`] ('3D', 2).
pub const IID_S3D_RES_SPRITE_ANIM_PORT: u32 = 0x5333_4402;
framework::interface_id!(dyn ResSpriteAnimPort = IID_S3D_RES_SPRITE_ANIM_PORT);

/// Exists only in Avenue: a concrete face of [`ResSpriteAnimTableRes`] (IID
/// [`IID_S3D_RES_SPRITE_ANIM_TABLE_PORT`]); the difference from the original is the same as for
/// [`ResSpriteAnimPort`].
pub trait ResSpriteAnimTablePort: Object {
    /// The table (the reader's result).
    fn table(&self) -> Rc<ResSpriteAnimTable>;
    /// Replaces the table (what `ReadTable` filled into the empty object).
    fn set_table(&self, t: Rc<ResSpriteAnimTable>);
}
/// The port's own IID of [`ResSpriteAnimTablePort`] ('3D', 3).
pub const IID_S3D_RES_SPRITE_ANIM_TABLE_PORT: u32 = 0x5333_4403;
framework::interface_id!(dyn ResSpriteAnimTablePort = IID_S3D_RES_SPRITE_ANIM_TABLE_PORT);

/// A sprite-animation resource as a COM object, holding the persist-resource key and the data filled in by serial read.
pub struct ResSpriteAnimRes {
    key: Cell<TGI>,
    anim: RefCell<Rc<ResSpriteAnim>>,
}

/// The sprite animation table as a COM object: key and the raw table.
pub struct ResSpriteAnimTableRes {
    key: Cell<TGI>,
    table: RefCell<Rc<ResSpriteAnimTable>>,
}

/// Creates the sprite-animation COM objects by type. Type 0x29A5D1EC makes a sprite animation (IID 0x29A5D1EC, persist IID 0x456B8F1D or 1). Type 0x09ADCD75 makes a sprite-animation table (IID 0x69B6F01C, persist IID 0x456B8F1D or 1).
/// Any other type or IID fails, and the partly built object is deleted. The type/IID decision is [`crate::res_sprite_anim::ResSpriteAnimFactory::create_instance`]'s.
pub fn create_sprite_anim_resource(type_id: u32, iid: u32) -> Option<DynObj> {
    crate::res_sprite_anim::ResSpriteAnimFactory::new().create_instance(type_id, iid)?;
    let key = TGI { type_id: 0, group_id: 0, instance_id: 0 };
    if type_id == TYPE_SPRITE_ANIM {
        let r = Rc::new(ResSpriteAnimRes { key: Cell::new(key), anim: RefCell::new(Rc::new(ResSpriteAnim::empty())) });
        ResSpriteAnimRes::publish_concrete(&r);
        return r.by_id(iid);
    }
    let r = Rc::new(ResSpriteAnimTableRes {
        key: Cell::new(key),
        table: RefCell::new(Rc::new(ResSpriteAnimTable { key, data: Vec::new() })),
    });
    ResSpriteAnimTableRes::publish_concrete(&r);
    r.by_id(iid)
}

/// Serial read: the resource's type selects the animation reader or the table reader. Any other type, or a resource this module did not create, returns false.
/// The reader's result replaces the empty data.
pub fn sprite_anim_serial_read(res: &Rc<dyn PersistResourceInterface>, rec: &dyn PersistDBSerialRecord) -> bool {
    let key = res.get_key();
    let f = crate::res_sprite_anim::ResSpriteAnimFactory::new();
    match res.get_type() {
        TYPE_SPRITE_ANIM => {
            let Some(r) = ResSpriteAnimRes::concrete(res) else { return false };
            let Some(bytes) = record_bytes(rec) else { return false };
            match f.serial_read(key, &bytes) {
                Some(crate::res_sprite_anim::SpriteAnimResource::Anim(a)) => {
                    r.set_anim(a);
                    true
                }
                _ => false,
            }
        }
        TYPE_SPRITE_ANIM_TABLE => {
            let Some(r) = ResSpriteAnimTableRes::concrete(res) else { return false };
            let Some(bytes) = record_bytes(rec) else { return false };
            match f.serial_read(key, &bytes) {
                Some(crate::res_sprite_anim::SpriteAnimResource::Table(t)) => {
                    r.set_table(t);
                    true
                }
                _ => false,
            }
        }
        _ => false,
    }
}

impl ResSpriteAnimRes {
    /// The animation data (the reader's result).
    pub fn anim(&self) -> Rc<ResSpriteAnim> {
        self.anim.borrow().clone()
    }
}

impl ResSpriteAnimPort for ResSpriteAnimRes {
    fn anim(&self) -> Rc<ResSpriteAnim> {
        ResSpriteAnimRes::anim(self)
    }
    fn set_anim(&self, a: Rc<ResSpriteAnim>) {
        *self.anim.borrow_mut() = a;
    }
}

impl ResSpriteAnimTableRes {
    /// The table (the reader's result).
    pub fn table(&self) -> Rc<ResSpriteAnimTable> {
        self.table.borrow().clone()
    }
}

impl ResSpriteAnimTablePort for ResSpriteAnimTableRes {
    fn table(&self) -> Rc<ResSpriteAnimTable> {
        ResSpriteAnimTableRes::table(self)
    }
    fn set_table(&self, t: Rc<ResSpriteAnimTable>) {
        *self.table.borrow_mut() = t;
    }
}

impl Object for ResSpriteAnimRes {
    // Queries its own IID (0x29A5D1EC), otherwise the persist-resource IIDs (1, 0x456B8F1D). The last face is this port's concrete one, see [`ResSpriteAnimPort`].
    framework::interfaces! { ResSpriteAnimRes {
        dyn ResSpriteAnimInterface,
        dyn Object,
        dyn PersistResourceInterface,
        dyn ResSpriteAnimPort,
    } }
}

persist::persist_resource_base!(ResSpriteAnimRes);

impl ResSpriteAnimInterface for ResSpriteAnimRes {
    /// Returns the av_scene3d [`ResSpriteAnim`] behind the opaque av_iface pointer.
    fn data(&self) -> *mut av_iface::ResSpriteAnimData {
        Rc::as_ptr(&self.anim.borrow()) as *mut av_iface::ResSpriteAnimData
    }
    /// Gets the model instance via [`ResSpriteAnim::get_model_instance`] using the game's services, handed out through the `ModelInstanceAnimatedInterface` face.
    fn get_model_instance(&self, out_model_instance: &mut Option<Rc<dyn ModelInstanceAnimatedInterface>>) -> bool {
        let anim = self.anim();
        *out_model_instance = ResSpriteAnim::get_model_instance(&anim, &GameSpriteServices)
            .map(|s| ModelInstanceAnimatedSpriteCom::wrap(s) as Rc<dyn ModelInstanceAnimatedInterface>);
        out_model_instance.is_some()
    }
}

impl Object for ResSpriteAnimTableRes {
    // Queries IID 0x69B6F01C, otherwise the persist-resource IIDs (1, 0x456B8F1D). The last face is this port's concrete one, see [`ResSpriteAnimTablePort`].
    framework::interfaces! { ResSpriteAnimTableRes {
        dyn ResSpriteAnimTableInterface,
        dyn Object,
        dyn PersistResourceInterface,
        dyn ResSpriteAnimTablePort,
    } }
}

persist::persist_resource_base!(ResSpriteAnimTableRes);

impl ResSpriteAnimTableInterface for ResSpriteAnimTableRes {
    /// Returns the raw table.
    fn data(&self) -> *mut av_iface::ResSpriteAnimTableData {
        self.table.borrow().data.as_ptr() as *mut av_iface::ResSpriteAnimTableData
    }
}

/// The services of [`ModelInstanceAnimatedSprite::load_sprite_resource`] in the game: the
/// resource manager's get-resource call for the animation (0x29A5D1EC) and its tables (0x69B6F01C),
/// and the framework's texture binding factory service.
pub struct GameSpriteServices;

impl SpriteResourceSource for GameSpriteServices {
    fn get_sprite_anim(&self, key: &TGI) -> Option<Rc<ResSpriteAnim>> {
        let k = PersistResourceKey { type_id: key.type_id, group_id: key.group_id, instance_id: key.instance_id };
        let res = av_iface::sl::get_resource::<dyn ResSpriteAnimInterface>(&k)?;
        ResSpriteAnimRes::concrete(&res).map(|r| r.anim())
    }
    fn get_sprite_anim_table(&self, key: &TGI) -> Option<Rc<ResSpriteAnimTable>> {
        let k = PersistResourceKey { type_id: key.type_id, group_id: key.group_id, instance_id: key.instance_id };
        let res = av_iface::sl::get_resource::<dyn ResSpriteAnimTableInterface>(&k)?;
        ResSpriteAnimTableRes::concrete(&res).map(|r| r.table())
    }
    fn texture_binding_factory(&self) -> Option<Rc<dyn crate::texture_binding::TextureBindingFactoryInterface>> {
        Some(Rc::new(ServiceBindingFactory))
    }
}

/// Looks up a sprite animation from a resource key via [`crate::animated_model::get_sprite_anim_from_resource_key`] with [`GameSpriteServices`], returning the instance as its COM object.
pub fn game_sprite_anim_from_resource_key(key: &TGI) -> Option<Rc<ModelInstanceAnimatedSpriteCom>> {
    crate::animated_model::get_sprite_anim_from_resource_key(&GameSpriteServices, key)
        .map(ModelInstanceAnimatedSpriteCom::wrap)
}

/// The animated sprite model instance as a COM object: the [`ModelInstanceAnimatedSprite`] and
/// its faces, the animated model instance interface (0xA818EDD8) and the model instance interface
/// (0x26A68449, the basic model instance it contains).
///
/// Unlike the original game, the av_scene3d instance is built as an `Rc` by the ported lookup
/// functions; the face object holds it. The count is the face's `Rc`. The draw context as
/// [`crate::animated_model::SpriteDrawTarget`]: each method is the `DrawContext` call or member
/// read that the trait names (direct calls in the original).
struct SpriteDc<'a> {
    dc: &'a crate::draw_context::DrawContext,
    /// The instance Draw runs on (`SetModelShade`'s first argument).
    me: Option<Rc<dyn ModelInstanceInterface>>,
}

impl SpriteDc<'_> {
    fn with_camera<R>(&self, f: impl FnOnce(&crate::camera::Camera) -> R) -> R {
        let cam = self.dc.camera.borrow().clone().expect("SC4DrawContext +0x58 (camera) is null");

        f(&cam.borrow())
    }
}

impl crate::animated_model::SpriteDrawContext for SpriteDc<'_> {
    fn viewport_width(&self) -> u32 {
        self.dc.view_params.get()[1]
    }
    fn f28_f158(&self) -> Option<f32> {
        // Reads the view utilities' `f158` member; a null `view_utilities` gives None.
        let vu = self.dc.view_utilities.borrow().clone()?;
        Some(vu.f158())
    }
    fn camera_view_volume(&self) -> [f32; 6] {
        self.with_camera(av_iface::Camera::view_volume)
    }
    fn camera_local_xform(&self) -> crate::camera::Xform {
        self.with_camera(|c| c.local)
    }
    fn custom_magnification(&self) -> f32 {
        let cc = self.dc.camera_control.borrow().clone().expect("SC4DrawContext +0x60 (camera control) is null");
        cc.get_custom_magnification()
    }
}

impl crate::animated_model::SpriteDrawTarget for SpriteDc<'_> {
    fn zoom(&self) -> i32 {
        self.dc.view_params.get()[4].cast_signed()
    }
    fn rotation(&self) -> i32 {
        self.dc.view_params.get()[5].cast_signed()
    }
    fn reset_model_view_transform(&self) {
        self.dc.reset_model_view_transform();
    }
    fn set_model_shade(&self, _inst: &ModelInstanceAnimatedSprite, color: &av_iface::Vector3) {
        self.dc.set_model_shade(self.me.as_ref(), Some(color));
    }
    framework::delegate! { to self.dc;
        fn set_self_lit_shade(&self, color: &av_iface::Vector3);
        fn set_render_state(&self, rs: &crate::packed_render_state::PackedRenderStateBits);
        fn set_transparency(&self, alpha: f32);
        fn set_alpha_func(&self, func: i32, reference: f32);
    }
    fn set_texture(&self, texture: u32, stage: u32) {
        self.dc.set_texture(texture.cast_signed(), stage.cast_signed());
    }
    fn draw_prims(&self, prim: i32, format: i32, count: u32, vertices: &[crate::animated_model::SpriteVertex; 4]) {
        assert!(count as usize <= vertices.len());
        // SAFETY: `count` repr(C) vertices of 0x18 B.
        unsafe {
            self.dc.draw_prims_buffer(
                prim.cast_unsigned(),
                format.cast_unsigned(),
                count,
                vertices.as_ptr().cast::<u8>(),
            );
        }
    }
    framework::delegate! { to self.dc;
        fn reset_shade(&self);
        fn reset_transparency(&self);
    }
}

pub struct ModelInstanceAnimatedSpriteCom {
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): Draw and `AsModelInstance` hand `this` out from an
    /// interface method the game calls on `&self`.
    me: Weak<ModelInstanceAnimatedSpriteCom>,
    pub sprite: Rc<ModelInstanceAnimatedSprite>,
}

impl ModelInstanceAnimatedSpriteCom {
    pub fn wrap(sprite: Rc<ModelInstanceAnimatedSprite>) -> Rc<Self> {
        Rc::new_cyclic(|me| ModelInstanceAnimatedSpriteCom { me: me.clone(), sprite })
    }
}

impl Object for ModelInstanceAnimatedSpriteCom {
    // Queries IID 0xA818EDD8. Otherwise it defers to the basic model instance's query on its embedded base (IIDs 0x26A68449, 1).
    framework::interfaces! { ModelInstanceAnimatedSpriteCom {
        dyn ModelInstanceAnimatedInterface,
        dyn ModelInstanceInterface,
        dyn Object,
    } }
}

impl ModelInstanceInterface for ModelInstanceAnimatedSpriteCom {
    fn as_animated(&self) -> Option<std::rc::Rc<dyn av_iface::ModelInstanceAnimatedInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::ModelInstanceAnimatedInterface>)
    }
    framework::delegate! { to self.sprite.basic;
        fn get_owner(&self) -> Option<Rc<dyn Object>>;
        fn set_owner(&self, new_owner: Option<&Rc<dyn Object>>);
        fn get_custom_data(&self) -> *mut c_void;
        fn set_custom_data(&self, custom_data: *mut c_void);
    }
    framework::delegate! { to self.sprite;
        fn get_bounds(&self, out_bounds: &mut av_iface::BoundingBox);
        fn get_world_bounds(&self, out_world_bounds: &mut av_iface::BoundingBox);
        fn get_transform(&self, out_transform: &mut av_iface::Transform);
        fn set_transform(&self, transform: &av_iface::Transform);
        fn pick(&self, pick_context: &mut av_iface::PickContext) -> bool;
    }
    /// Draws via [`ModelInstanceAnimatedSprite::draw`] over a `SpriteDrawTarget` view of the draw context.
    fn draw(&self, draw_context: &av_iface::DrawContext, is_visible: bool) -> bool {
        let dc: &::av_iface::DrawContext = draw_context;
        let me = self.me.upgrade().map(|m| m as Rc<dyn ModelInstanceInterface>);
        self.sprite.draw(&SpriteDc { dc, me }, is_visible)
    }
    framework::delegate! { to self.sprite.basic;
        fn get_properties(&self) -> i32;
        fn set_properties(&self, properties: i32);
        fn get_draw_attributes(&self) -> [u32; 5];
        fn set_draw_attributes(&self, out_attributes: &mut av_iface::DrawAttributeWords);
    }
    fn get_sort_value(&self, out_sort_value: &mut u32) {
        self.sprite.get_sort_value(out_sort_value);
    }
    /// Returns no resource model (`None`).
    fn get_res_model(&self) -> Option<Rc<dyn ResModelInterface>> {
        None
    }
}

impl ModelInstanceAnimatedInterface for ModelInstanceAnimatedSpriteCom {
    /// Returns the sprite itself as a model instance.
    fn as_model_instance(&self) -> Option<Rc<dyn ModelInstanceInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn ModelInstanceInterface>)
    }
    fn set_position(&self, position: &av_iface::Vector3) -> bool {
        self.sprite.set_position(position) != 0
    }
    framework::delegate! { to self.sprite;
        fn set_orientation(&self, direction: &av_iface::Vector3) -> i32;
        fn set_orientation_with_up(&self, direction: &av_iface::Vector3, up: &av_iface::Vector3) -> i32;
        fn model_point_to_world_point(&self, out_point: &mut av_iface::Vector3);
        fn model_point_to_world_point_xyz(&self, out_point_xyz: &mut [f32; 3]);
        fn model_vector_to_world_vector(&self, out_direction: &mut av_iface::Vector3);
        fn model_vector_to_world_vector_xyz(&self, out_direction_xyz: &mut [f32; 3]);
        fn set_zoom_and_rotation(&self, zoom: i32, rotation: i32) -> i32;
        fn set_frameset(&self, frameset: i32) -> i32;
        fn set_frame(&self, frame: i32) -> i32;
        fn get_frame(&self) -> i32;
        fn get_frame_count(&self) -> i32;
        fn increment_frame(&self) -> i32;
    }
    fn set_auto_frame_rate(&self, frame_rate: f32) -> i32 {
        // Returns 2.
        self.sprite.set_auto_frame_rate(frame_rate)
    }
    framework::delegate! { to self.sprite;
        fn do_auto_frame_update(&self, value: f32) -> i32;
        fn set_play_mode(&self, play_mode: i32);
    }
    /// Returns 0, since a sprite has no animation info.
    fn get_anim_info(&self) -> *mut av_iface::AnimInfo {
        std::ptr::null_mut()
    }
    framework::delegate! { to self.sprite;
        fn set_opacity(&self, use_value: bool, opacity: f32) -> i32;
        fn set_highlight(&self, highlight: i32) -> i32;
        fn set_self_illuminated(&self, self_illuminated: bool) -> i32;
    }
}

#[cfg(test)]
mod view_utilities_seam_tests {
    use super::*;
    use crate::animated_model::SpriteDrawContext;
    use av_iface::s3dlib::draw_context::DrawViewUtilities;

    struct Vu(f32, f32);
    impl DrawViewUtilities for Vu {
        fn f158(&self) -> f32 {
            self.0
        }
        fn f15c(&self) -> f32 {
            self.1
        }
        fn is_point_in_view_frustum(&self, _point: &[f32; 3]) -> bool {
            unreachable!("IsPointInViewFrustum")
        }
    }

    /// `SpriteDc::f28_f158` reads the view utilities' `f158` through the typed face; a null
    /// `view_utilities`
    /// is None.
    #[test]
    fn sprite_dc_reads_f158_from_the_typed_view_utilities() {
        let dc = crate::draw_context::DrawContext::new();
        let s = SpriteDc { dc: &dc, me: None };
        assert_eq!(s.f28_f158(), None);
        let set = Rc::new(Vu(2.5, 7.0));
        *dc.view_utilities.borrow_mut() = Some(set.clone());
        assert_eq!(s.f28_f158(), Some(2.5));
        let vu = dc.view_utilities.borrow().clone().unwrap();
        assert_eq!(vu.f15c(), 7.0);
        assert!(std::ptr::addr_eq(Rc::as_ptr(&vu), Rc::as_ptr(&set)), "the same Vu object");
    }
}

#[cfg(test)]
mod mesh_slot_tests;

/// B0269: the COM wrapper of `SetAutoFrameRate` returns the original's int status, not a bool.
#[cfg(test)]
mod set_auto_frame_rate_status_tests {
    use super::*;

    /// Returns 2 and stores the frame rate on the instance.
    #[test]
    fn sprite_returns_2() {
        let com = ModelInstanceAnimatedSpriteCom::wrap(Rc::new(ModelInstanceAnimatedSprite::new()));
        assert_eq!(ModelInstanceAnimatedInterface::set_auto_frame_rate(&*com, 0.03), 2);
        assert_eq!(com.sprite.st.borrow().auto_frame_rate, 0.03);
    }
}
