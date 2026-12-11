//! An instance of a model resource: one frame's meshes and materials, the transform, the cached bounds and the draw attributes.
//! `draw` and `pick` hand the instance to the external rendering and picking code, and `get_world_bounds` to the external bounding-box transform. That code lives outside this crate.

use std::rc::Rc;

use crate::camera::Xform;
use crate::material::Material;
use crate::res_model::{BoundingBox, ModelData, ModelMesh, ResModel};
use crate::texture_binding::TextureBindingFactoryInterface;
use crate::thread_state::THREAD_STATE;
use framework::cast::*;

/// `MeshAndMaterialInterface`.
pub const IID_IS3D_MESH_AND_MATERIAL: u32 = 0x26A6_8448;
/// `ModelInstanceInterface`.
pub const IID_IS3D_MODEL_INSTANCE: u32 = 0x26A6_8449;
/// `ModelInstanceAnimatedInterface`.
pub const IID_IS3D_MODEL_INSTANCE_ANIMATED: u32 = 0xA818_EDD8;

/// Dropping releases the resource, then the owner, then the frame. The explicit [`Drop`] below uses the same order.
/// Each pointer is cleared once it is released, so the member destructors' second check finds nothing and does nothing.
/// A size of exactly 0xD0 bytes is the instance pool's block size. Other sizes use the general allocator, and freeing a null pointer does nothing. Rust allocates through `Rc` and `Box` with no pool, so only the size test is kept ([`Self::uses_pool`]).
pub struct ModelInstance {
    /// The frame: a `MeshAndMaterial` with its mesh count and the mesh and material accessors.
    pub data: ModelData,
    /// The resource, reference-counted. Set by [`Self::set_model_resource`] and read by [`Self::get_res_model`].
    pub res_model: Option<Rc<ResModel>>,
    /// Owner, read and written through the owner accessors; the reference is taken when set.
    owner: Option<Rc<dyn av_iface::Object>>,
    /// The reference count of the mesh and material frame, incremented and decremented as it is
    /// shared.
    ref_count: std::cell::Cell<u32>,
    pub transform: Xform,
    /// The cached bounding box, valid when `bounds_dirty` is false. The port starts dirty, and the
    /// constructor's initial value is not checked.
    bounds: BoundingBox,
    bounds_dirty: bool,
    /// Five dwords of draw attributes. The constructor sets the two float values to 1.0 and clears
    /// the low half of the first word. The remaining bytes are left as the pool allocator returns
    /// them, which is zero here.
    pub draw_attributes: [u32; 5],
    /// `GetCustomData`/`SetCustomData`.
    pub custom_data: usize,
    /// Properties, read and written through the property accessors; the constructor sets it to 2.
    pub properties: u16,
}

impl Drop for ModelInstance {
    /// Drops the resource first, then the owner. The frame drops after them.
    fn drop(&mut self) {
        self.res_model.take();
        self.owner.take();
    }
}

impl ModelInstance {
    /// sizeof(`ModelInstance`) (the `cmpq $0xd0` of `operator new`/`delete`).
    pub const SIZEOF: usize = 0xD0;

    /// Returns true when a block of this size comes from the instance pool, false otherwise.
    /// Freeing a null pointer does nothing.
    pub fn uses_pool(size: usize) -> bool {
        size == Self::SIZEOF
    }

    /// Creates a new instance on `frame`, or returns `None` if the frame does not exist.
    pub fn new(res: Rc<ResModel>, frame: u32, factory: &dyn TextureBindingFactoryInterface) -> Option<ModelInstance> {
        let mut data = ModelData::default();
        if !res.get_model_frame(frame, &mut data, factory) {
            return None;
        }
        let mut inst = ModelInstance::with_data(data);
        inst.set_model_resource(Some(res));
        Some(inst)
    }

    /// Builds an instance around the frame filled in by the model lookup, before the resource is set. Draw attributes start as `[0, 1.0, 1.0, 1.0, 1.0]` and properties as 2.
    pub fn with_data(model_data: ModelData) -> ModelInstance {
        ModelInstance {
            data: model_data,
            res_model: None,
            owner: None,
            ref_count: std::cell::Cell::new(0),
            transform: Xform {
                counter: 0,
                flags: 0,
                rot: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                trans: [0.0; 3],
                scale: 1.0,
            },
            bounds: BoundingBox::EMPTY,
            bounds_dirty: true,
            draw_attributes: [0, 0x3F80_0000, 0x3F80_0000, 0x3F80_0000, 0x3F80_0000],
            custom_data: 0,
            properties: 2,
        }
    }

    /// Keeps the resource. The first material decides transparency. If its blend fields are 8 and 1, it sets property bit 2 and clears bits 1 and 2. It also clears flag 0x80, ORs 0xE into the first draw attribute, and zeroes a byte of the first layer. Otherwise flag 0x10 sets the property bit.
    /// Without any materials this does nothing.
    pub fn set_model_resource(&mut self, res: Option<Rc<ResModel>>) {
        let same = match (&self.res_model, &res) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.res_model = res;
        }
        let Some(m) = self.data.materials.first_mut() else { return };
        if m.b9 == 8 && m.ba == 1 {
            self.properties = (self.properties & 0xFFF9) | 4;
            m.flags &= !0x80;
            self.draw_attributes[0] |= 0xE;
            m.layers[0].b14 = 0;
            return;
        }
        if m.flags & 0x10 != 0 {
            self.properties = (self.properties & 0xFFF9) | 4;
        }
    }

    /// Returns the resource's model bounds, cached on the instance.
    pub fn bounds(&mut self) -> BoundingBox {
        if self.bounds_dirty
            && let Some(r) = &self.res_model
        {
            self.bounds = r.model_bounds();
            self.bounds_dirty = false;
        }
        self.bounds
    }

    /// The cached bounding box and its dirty flag, for inspection.
    pub fn cached_bounds(&self) -> (BoundingBox, bool) {
        (self.bounds, self.bounds_dirty)
    }

    /// Writes the cached box and dirty flag as given, without recomputing them. Tests use this to set up state directly.
    pub fn set_cached_bounds(&mut self, b: BoundingBox, dirty: bool) {
        self.bounds = b;
        self.bounds_dirty = dirty;
    }

    pub fn recalculate_bounds(&mut self) {
        if let Some(r) = &self.res_model {
            self.bounds = r.model_bounds();
            self.bounds_dirty = false;
        }
    }

    /// Copies the transform out and increments the output's counter.
    pub fn get_transform(&self, out: &mut Xform) {
        let counter = out.counter.wrapping_add(1);
        *out = Xform { counter, ..self.transform };
    }

    /// Copies the transform in and increments this instance's counter.
    pub fn set_transform(&mut self, t: &Xform) {
        let counter = self.transform.counter.wrapping_add(1);
        self.transform = Xform { counter, ..*t };
    }

    /// Sets the five draw-attribute values.
    pub fn set_draw_attributes(&mut self, a: &[u32; 5]) {
        self.draw_attributes = *a;
    }

    /// Returns the five draw-attribute values (20 bytes).
    pub fn get_draw_attributes(&self) -> [u32; 5] {
        self.draw_attributes
    }

    /// Returns the owner as a cloned handle. The clone stands in for the borrowed reference, so no extra count is taken.
    pub fn get_owner(&self) -> Option<Rc<dyn av_iface::Object>> {
        self.owner.clone()
    }

    /// Does nothing if the owner is unchanged. Otherwise it clones the new owner handle, stores it, and drops the old one.
    pub fn set_owner(&mut self, owner: Option<&Rc<dyn av_iface::Object>>) {
        let same = match (&self.owner, owner) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let new = owner.cloned();
        let old = std::mem::replace(&mut self.owner, new);
        drop(old);
    }

    /// Returns the custom data value.
    pub fn get_custom_data(&self) -> usize {
        self.custom_data
    }

    /// Sets the custom data value.
    pub fn set_custom_data(&mut self, p: usize) {
        self.custom_data = p;
    }

    /// Returns the properties value, a 16-bit field widened to `i32`.
    pub fn get_properties(&self) -> i32 {
        i32::from(self.properties)
    }

    /// Stores the low 16 bits of the value as the properties.
    pub fn set_properties(&mut self, v: i32) {
        self.properties = v.trunc::<u16>();
    }

    /// Returns a borrow of the resource, without taking a reference.
    pub fn get_res_model(&self) -> Option<&Rc<ResModel>> {
        self.res_model.as_ref()
    }

    /// Increments the reference count and returns the new count.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// When the count is 2 or more, it is decremented and the new count is returned. Otherwise it returns 0 and leaves the count unchanged. The owning `Rc` is what frees the object.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get();
        if n >= 2 {
            self.ref_count.set(n - 1);
            return n - 1;
        }
        0
    }

    pub fn ref_count(&self) -> u32 {
        self.ref_count.get()
    }

    /// Answers the model-instance interface ID `0x26A68449` with the virtual base view of this object. Answers the mesh-and-material ID `0x26A68448` and the base unknown ID `1` with this object. Each answered ID adds a reference and returns true. Other IDs return false.
    pub fn query_interface(&self, iid: u32) -> bool {
        match iid {
            IID_IS3D_MODEL_INSTANCE | IID_IS3D_MESH_AND_MATERIAL | 1 => {
                self.add_ref();
                true
            }
            _ => false,
        }
    }

    /// If the dirty flag is set and there is a resource, the resource's model bounds refresh the cached box and the flag is cleared. The box is then copied to `out`, max first and then min, as plain copies. The external bounding-box transform maps it by the instance's transform.
    pub fn get_world_bounds(&mut self, out: &mut av_iface::BoundingBox) {
        if self.bounds_dirty
            && let Some(r) = &self.res_model
        {
            self.bounds = r.model_bounds();
            self.bounds_dirty = false;
        }
        let v = |a: [f32; 3]| av_iface::Vector3 { x: a[0], y: a[1], z: a[2] };
        out.max = v(self.bounds.max);
        out.min = v(self.bounds.min);
        let t = &self.transform;
        let xf = av_iface::Transform {
            generation: t.counter,
            flags: t.flags,
            rot: av_iface::Matrix3 {
                rows: [
                    v([t.rot[0], t.rot[1], t.rot[2]]),
                    v([t.rot[3], t.rot[4], t.rot[5]]),
                    v([t.rot[6], t.rot[7], t.rot[8]]),
                ],
            },
            trans_scale: [t.trans[0], t.trans[1], t.trans[2], t.scale],
        };
        av_iface::services::ctx().view_utility_statics().transform_bounding_box(&xf, out);
    }

    /// Hands the pick context to the external model-picking routine, passing this instance as both of its views. The struct is not a COM object here, so the caller passes the two views of the same instance.
    pub fn pick(
        &self,
        ctx: &mut av_iface::PickContext,
        instance: Option<&Rc<dyn av_iface::ModelInstanceInterface>>,
        mesh_and_material: Option<&Rc<dyn av_iface::MeshAndMaterialInterface>>,
    ) -> bool {
        av_iface::services::ctx().view_utility_statics().model_pick(ctx, instance, mesh_and_material)
    }

    /// Passes the context, both views of this instance, the draw attributes and the force flag to the external renderer, and returns 1. As in [`Self::pick`], the caller passes the two views of the same instance.
    pub fn draw(
        &mut self,
        ctx: &av_iface::DrawContext,
        force: bool,
        instance: Option<&Rc<dyn av_iface::ModelInstanceInterface>>,
        mesh_and_material: Option<&Rc<dyn av_iface::MeshAndMaterialInterface>>,
    ) -> bool {
        let dc: &::av_iface::DrawContext = ctx;
        dc.render_model_instance(instance, mesh_and_material, &mut self.draw_attributes, force);
        true
    }

    /// Returns the first driver texture of the first material's first layer, or 0 if there is none. Draw calls are sorted by this value.
    pub fn sort_value(&self) -> u32 {
        self.data.materials.first().and_then(|m| m.layers[0].binding.as_ref()).map_or(0, |b| b.texture(0))
    }
}

/// The frame: a vector of meshes, a vector of materials, and the reference count.
/// Dropping destroys the materials first, then the meshes. The fields drop in that order here.
#[derive(Debug, Default)]
pub struct MeshAndMaterial {
    pub data: ModelData,
    ref_count: std::cell::Cell<u32>,
}

impl MeshAndMaterial {
    /// Creates an empty frame: both vectors empty and the count zero.
    pub fn new() -> Self {
        Self::default()
    }

    /// Increments the reference count and returns the new count.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// When the count is 2 or more, it is decremented and the new count is returned. Otherwise it returns 0 and leaves the count unchanged. The owner drops the object when that happens.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get();
        if n >= 2 {
            self.ref_count.set(n - 1);
            return n - 1;
        }
        0
    }

    /// Answers the mesh-and-material interface ID `0x26A68448` or the ID `1` with this object, and adds a reference.
    pub fn query_interface(&self, iid: u32) -> bool {
        if iid == IID_IS3D_MESH_AND_MATERIAL || iid == 1 {
            self.add_ref();
            return true;
        }
        false
    }

    pub fn ref_count(&self) -> u32 {
        self.ref_count.get()
    }

    /// Returns the number of meshes as an `i32`.
    pub fn mesh_count(&self) -> i32 {
        self.data.meshes.len().trunc::<i32>()
    }

    /// Returns the mesh at index `i`. Panics if the index is out of range.
    pub fn mesh(&self, i: u32) -> &ModelMesh {
        &self.data.meshes[i as usize]
    }

    /// Mutable counterpart of [`Self::mesh`], with the same behaviour.
    pub fn mesh_mut(&mut self, i: u32) -> &mut ModelMesh {
        &mut self.data.meshes[i as usize]
    }

    /// Returns the material at index `i`. Panics if the index is out of range.
    pub fn material(&self, i: u32) -> &Material {
        &self.data.materials[i as usize]
    }

    /// Mutable counterpart of [`Self::material`], with the same behaviour.
    pub fn material_mut(&mut self, i: u32) -> &mut Material {
        &mut self.data.materials[i as usize]
    }
}

/// The base that the occupant models derive from. It implements the plumbing of the model-instance interface. [`get_world_bounds`](Self::get_world_bounds), `pick`, `draw` and `sort_value` are left to the subclass.
/// Field offsets here are relative to this base, not to the model-instance interface view, which sits at a different position in subclasses.
pub struct ModelInstanceBasic {
    /// Owner, held as a reference when set.
    owner: std::cell::RefCell<Option<Rc<dyn av_iface::Object>>>,
    custom_data: std::cell::Cell<*mut std::ffi::c_void>,
    /// Reference count, a 16-bit unsigned value.
    ref_count: std::cell::Cell<u16>,
    properties: std::cell::Cell<i32>,
    /// Five dwords of draw attributes.
    draw_attributes: std::cell::Cell<[u32; 5]>,
}

impl Default for ModelInstanceBasic {
    fn default() -> Self {
        Self::new()
    }
}

impl ModelInstanceBasic {
    /// Creates an instance with no owner, no custom data and a zero count. Properties are set to 2, and draw attributes to `[0, 1.0f, 1.0f, 1.0f, 1.0f]`.
    pub fn new() -> Self {
        ModelInstanceBasic {
            owner: std::cell::RefCell::new(None),
            custom_data: std::cell::Cell::new(std::ptr::null_mut()),
            ref_count: std::cell::Cell::new(0),
            properties: std::cell::Cell::new(2),
            draw_attributes: std::cell::Cell::new([0, 0x3F80_0000, 0x3F80_0000, 0x3F80_0000, 0x3F80_0000]),
        }
    }

    /// Returns the owner without adding a reference. The returned handle is a loan.
    pub fn get_owner(&self) -> Option<Rc<dyn av_iface::Object>> {
        self.owner.borrow().clone()
    }

    /// Setting a different owner releases the previous one, then takes a reference to the new one.
    pub fn set_owner(&self, owner: Option<&Rc<dyn av_iface::Object>>) {
        let same = match (&*self.owner.borrow(), owner) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = self.owner.borrow_mut().take();
        drop(old);
        *self.owner.borrow_mut() = owner.cloned();
    }

    /// Returns the custom data pointer.
    pub fn get_custom_data(&self) -> *mut std::ffi::c_void {
        self.custom_data.get()
    }

    /// Stores the custom data pointer.
    pub fn set_custom_data(&self, p: *mut std::ffi::c_void) {
        self.custom_data.set(p);
    }

    /// Delegates to the subclass's `GetWorldBounds` through the object's own vtable, so the bounds come from the subclass. `this` is the subclass object.
    pub fn get_bounds(&self, this: &dyn av_iface::ModelInstanceInterface, out: &mut av_iface::BoundingBox) {
        this.get_world_bounds(out);
    }

    /// This instance has no transform of its own. If the destination has its flags set, it is reset to the identity (no rotation, zero translation, scale 1), its flags are cleared and its counter is incremented. Otherwise it is left unchanged.
    pub fn get_transform(&self, t: &mut av_iface::Transform) {
        if t.flags == 0 {
            return;
        }
        let v = |x, y, z| av_iface::Vector3 { x, y, z };
        t.rot = av_iface::Matrix3 { rows: [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)] };
        t.trans_scale = [0.0, 0.0, 0.0, 1.0];
        t.flags = 0;
        t.generation = t.generation.wrapping_add(1);
    }

    /// Intentionally a no-op.
    pub fn set_transform(&self, _t: &av_iface::Transform) {}

    /// Never picks anything; always returns false.
    pub fn pick(&self) -> bool {
        false
    }

    /// Returns true.
    pub fn draw(&self) -> bool {
        true
    }

    /// Returns the properties value.
    pub fn get_properties(&self) -> i32 {
        self.properties.get()
    }

    /// Sets the properties value.
    pub fn set_properties(&self, v: i32) {
        self.properties.set(v);
    }

    /// Returns the five draw attribute dwords.
    pub fn get_draw_attributes(&self) -> [u32; 5] {
        self.draw_attributes.get()
    }

    /// Copies the five draw attribute dwords into the instance.
    pub fn set_draw_attributes(&self, a: &[u32; 5]) {
        self.draw_attributes.set(*a);
    }

    /// Increments the reference count and returns the new count.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        u32::from(n)
    }

    /// If the count is above 2, it is decremented and the new count is returned. Otherwise the object is destroyed by its deleting destructor and 0 is returned. The owner drops the object on 0; the count is left unchanged.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get();
        if n >= 2 {
            self.ref_count.set(n - 1);
            return u32::from(n - 1);
        }
        0
    }

    /// Answers the `ModelInstanceInterface` interface id (0x26A68449) or id 1 with the virtual base subobject, adjusted by the vtable's base offset, and adds a reference.
    pub fn query_interface(&self, iid: u32) -> bool {
        if iid == IID_IS3D_MODEL_INSTANCE || iid == 1 {
            self.add_ref();
            return true;
        }
        false
    }

    /// Returns no resource model (always None).
    pub fn get_res_model(&self) -> Option<Rc<dyn av_iface::ResModelInterface>> {
        None
    }

    pub fn ref_count(&self) -> u32 {
        u32::from(self.ref_count.get())
    }
}

impl Drop for ModelInstanceBasic {
    /// Releases the owner and clears it on drop.
    fn drop(&mut self) {
        self.owner.get_mut().take();
    }
}

// Draw context functions used by the instance draw path that are not yet in draw_context.rs: SetModelShade, the material and draw attributes render state setter, and DrawBoundingBox.
// The `MeshAndMaterialInterface` pointers follow `crate::model_processor`: a `av_iface::ModelMesh` holds `Arc::into_raw` of the av_scene3d vertex, index and primitive arrays (null means none), and `Material(i)` is a pointer to the `Material`.

/// The arrays behind a `MeshAndMaterialInterface::mesh_mut` slot, viewed for one draw without taking a reference
/// on them. The slot's own reference keeps the arrays alive while its mesh-and-material object lives, so the
/// per-mesh draw skips the three reference-count increments and decrements a counted copy would cost.
struct BorrowedMesh(std::mem::ManuallyDrop<ModelMesh>);

impl BorrowedMesh {
    /// Views the arrays of the slot at `slot`.
    ///
    /// Panics when `slot` is null.
    ///
    /// # Safety
    /// `slot` points at a live mesh slot whose three pointers are null or `Arc::into_raw` pointers of the matching
    /// array type, and the arrays they point at stay alive for as long as the view is used.
    unsafe fn of_slot(slot: *mut av_iface::ModelMesh) -> Self {
        /// The array at `p` as an `Arc` that must never be dropped (it owns no count).
        ///
        /// # Safety
        /// `p` is null or an `Arc::into_raw::<T>` pointer to a live array.
        unsafe fn view<T>(p: *mut std::ffi::c_void) -> Option<std::sync::Arc<T>> {
            // SAFETY: per the contract, a non-null `p` comes from `Arc::into_raw::<T>` and the array is alive.
            (!p.is_null()).then(|| unsafe { std::sync::Arc::from_raw(p.cast_const().cast::<T>()) })
        }
        assert!(!slot.is_null(), "MeshAndMaterialInterface::mesh_mut returned null");
        // SAFETY: `slot` is non-null (asserted above) and live (the contract).
        let s = unsafe { &*slot };
        // SAFETY: the slot pointers follow the contract; the `ManuallyDrop` never releases the counts the views do
        // not own.
        let mesh =
            unsafe { ModelMesh { vertices: view(s.vertices), indices: view(s.indices), prims: view(s.primitives) } };
        BorrowedMesh(std::mem::ManuallyDrop::new(mesh))
    }
}

impl std::ops::Deref for BorrowedMesh {
    type Target = ModelMesh;
    fn deref(&self) -> &ModelMesh {
        &self.0
    }
}

/// The draw context members that need av_scene3d's mesh builder (for the static mesh used by
/// `draw_bounding_box`)
/// and `render_model_instance`, which calls it. Unlike the original game, the draw context lives in
/// av_iface (`av_iface::s3dlib::draw_context`), below the mesh builder, so these two members are a
/// trait that av_scene3d implements for it; the callers bring it into scope.
pub trait DrawContextModel {
    /// Draws the bounding box in the given colour.
    fn draw_bounding_box(&self, bbox: &av_iface::BoundingBox, color: &[f32; 4]);
    /// Renders a model instance's meshes with the given draw attributes. The final bool marks a highlighted draw.
    fn render_model_instance(
        &self,
        instance: Option<&Rc<dyn av_iface::ModelInstanceInterface>>,
        mesh_and_material: Option<&Rc<dyn av_iface::MeshAndMaterialInterface>>,
        attrs: &mut [u32; 5],
        highlight: bool,
    );
}

impl DrawContextModel for crate::draw_context::DrawContext {
    /// Draws a bounding box with a fixed render state that is built once and reused. Nothing is drawn unless `min.x <= max.x` (or the comparison fails on NaN).
    /// Otherwise it clears the mesh builder, sets a directional light (0.25, 0.5, 1.0), sets the colour, builds the box corners and box mesh, applies the state and renders the mesh.
    fn draw_bounding_box(&self, bbox: &av_iface::BoundingBox, color: &[f32; 4]) {
        let state = THREAD_STATE.with(|tls| {
            let c = &tls.box_render_state;
            if let Some(s) = c.get() {
                s
            } else {
                let mut s = crate::packed_render_state::PackedRenderStateBits::default();
                s.pack_render_state(true, true, true, false, true, 0, false, 3, 4, 5, -1, -1.0, 1, -1);
                c.set(Some(s));
                s
            }
        });
        if bbox.min.x > bbox.max.x {
            return;
        }
        THREAD_STATE.with(|tls| {
            let m = &tls.box_mesh;
            let mut m = m.borrow_mut();
            let mb = m.get_or_insert_with(crate::mesh_builder::MeshBuilder::new);
            mb.clear();
            // movabs 0x3f0000003e800000, +8 = 0x3f800000.
            mb.set_dir_light(&[0.25, 0.5, 1.0]);
            mb.c4(color);
            let zero = av_iface::Vector3 { x: 0.0, y: 0.0, z: 0.0 };
            let mut corners = [zero; 8];
            crate::texture_utilities::make_box_corners(bbox, &mut corners);
            crate::texture_utilities::add_box_mesh(mb, &corners);
            self.set_render_state(&state);
            mb.mesh();
            self.render_mesh(&mb.mesh);
        });
    }

    /// When highlighted, attribute bit 3 is skipped and the highlight state is used. Otherwise, if the kShowBoundingBoxes setting is on, only the world bounds (red) and the owner occupant's box (blue, alpha 0.5) are drawn.
    /// If the second setting is on, a model whose largest world extent times the view scale is below the kRenderModelThreshold value is skipped.
    /// Then the instance transform is applied, and the shade is set (or the colour is multiplied by the attribute colour). Each mesh is drawn with its material's state, including an emulated second stage for two-layer materials without kUseSecondStage. The shade is restored if it changed, and the alpha multiplier is set to 1.0.
    fn render_model_instance(
        &self,
        instance: Option<&Rc<dyn av_iface::ModelInstanceInterface>>,
        mesh_and_material: Option<&Rc<dyn av_iface::MeshAndMaterialInterface>>,
        attrs: &mut [u32; 5],
        highlight: bool,
    ) {
        let inst = instance.expect("RenderModelInstance: null cIS3DModelInstance");
        let empty_box = || av_iface::BoundingBox {
            min: av_iface::Vector3 { x: 1.0, y: 1.0, z: 1.0 },
            max: av_iface::Vector3 { x: 0.0, y: 0.0, z: 0.0 },
        };
        if !highlight {
            if self.bool_prop(26) {
                let mut b = empty_box();
                inst.get_world_bounds(&mut b);
                self.draw_bounding_box(&b, &[1.0, 0.0, 0.0, 1.0]);
                if inst.get_owner().is_none() {
                    return;
                }
                let owner = inst.get_owner().expect("cIS3DModelInstance::GetOwner");
                let Some(occ) = av_iface::handle_occupant(&owner) else {
                    return;
                };
                let mut lo = [b.min.x, b.min.y, b.min.z];
                let mut hi = [b.max.x, b.max.y, b.max.z];
                occ.get_bounding_box(&mut lo, &mut hi);
                b.min = av_iface::Vector3 { x: lo[0], y: lo[1], z: lo[2] };
                b.max = av_iface::Vector3 { x: hi[0], y: hi[1], z: hi[2] };
                self.draw_bounding_box(&b, &[0.0, 0.0, 1.0, 0.5]);
                return;
            }
        } else if attrs[0] & 8 != 0 {
            return;
        }
        if self.bool_prop(30) {
            let mut b = empty_box();
            inst.get_world_bounds(&mut b);
            let dx = b.max.x - b.min.x;
            let dy = b.max.y - b.min.y;
            let dz = b.max.z - b.min.z;
            let mut size = if dy > dx { dy } else { dx };
            if dz > size {
                size = dz;
            }
            let vu = self.view_utilities.borrow().clone().expect("SC4DrawContext +0x28 (SC4ViewUtilities) is null");
            // View utilities, 0x15c bytes in.
            let v = size * vu.f15c();
            let threshold =
                self.render_properties.borrow().as_ref().expect("SC4DrawContext +0x50 is null").float_value(9);
            if threshold > v {
                return;
            }
        }
        let mm = mesh_and_material.expect("RenderModelInstance: null cIS3DMeshAndMaterial");
        let count = mm.mesh_count();
        let row = |x, y, z| av_iface::Vector3 { x, y, z };
        let mut t = av_iface::Transform {
            generation: 0,
            flags: 0,
            rot: av_iface::Matrix3 { rows: [row(1.0, 0.0, 0.0), row(0.0, 1.0, 0.0), row(0.0, 0.0, 1.0)] },
            trans_scale: [0.0, 0.0, 0.0, 1.0],
        };
        inst.get_transform(&mut t);
        self.set_model_transform(&t);
        let c = |k: usize| f32::from_bits(attrs[k]);
        if !highlight && attrs[0] & 4 == 0 {
            let color = av_iface::Vector3 { x: c(1), y: c(2), z: c(3) };
            self.set_model_shade(Some(inst), Some(&color));
        } else {
            self.drv_().color_multiplier(c(1), c(2), c(3));
            self.shade_set.set(1);
        }
        // Whether the driver runs the second texture stage natively. It is a render property, which nothing in the
        // walk changes, so it is read once, on the first two-layer material.
        let mut native_second_stage = None;
        let mut i = 0i32;
        while i != count {
            let mat = crate::draw_context::res_material_of(mm.material_mut(i.cast_unsigned()));
            // SAFETY: the slot belongs to `mm`, which lives for the whole walk, and nothing in the walk replaces
            // the slot's arrays (the render calls only reach the driver).
            let mesh = unsafe { BorrowedMesh::of_slot(mm.mesh_mut(i.cast_unsigned())) };
            if highlight {
                self.set_render_state_highlight_material(mat, attrs);
            } else {
                self.set_render_state_material(mat, attrs);
            }
            self.render_mesh(&mesh);
            if mat.layer_count == 2 && !*native_second_stage.get_or_insert_with(|| self.bool_prop(11)) {
                self.set_emulated_second_stage_render_state();
                self.render_mesh(&mesh);
            }
            i += 1;
        }
        if self.shade_set.get() != 0 {
            let s = self.shade.get();
            self.drv_().color_multiplier(s[0], s[1], s[2]);
            self.shade_set.set(0);
        }
        self.drv_().alpha_multiplier(1.0);
    }
}

#[cfg(test)]
mod render_instance_tests;
