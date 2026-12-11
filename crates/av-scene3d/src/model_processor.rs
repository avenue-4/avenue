//! Model processor that holds a model instance, its mesh-and-material handle, the destination vertex format, the meshes' original vertex arrays, a list of byte-array copies that is only copied and freed, per-mesh vertex normals, the mesh draw order, and a flag recording that the mesh was released.
//! The vertex array of a `av_iface::ModelMesh` (`f0`, a `AutoRefCount<VertexArray>`) is, in this port, a pointer from `Arc::into_raw(Arc<VertexArray>)` that owns one strong count (null means none); assignment to it goes through [`assign_vertex_array`].

use std::ffi::c_void;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use av_iface::{
    ColorARGB8, LightingManagerInterface, Matrix3, MeshAndMaterialInterface, ModelInstanceInterface, Transform, Vector3,
};
use graphic::simgl_help::vertex_format::{pack_standard_vertex_format, standard_vf_stride};

use crate::res_model::{ModelMesh, VertexArray};
use crate::triangle_iterator::TriangleIterator;
use crate::utilities::triangle_double_area_normal;
use framework::cast::*;

/// A new strong count of the `Arc::into_raw` pointer in a `ModelMesh` slot (null = none).
///
/// # Safety
/// `p` is null or a live `Arc::into_raw::<T>` pointer.
unsafe fn arc_of<T>(p: *mut c_void) -> Option<Arc<T>> {
    if p.is_null() {
        return None;
    }
    let p = p as *const T;
    // SAFETY: non-null and, per the contract, a live `Arc::into_raw::<T>` pointer.
    unsafe { Arc::increment_strong_count(p) };
    // SAFETY: as above; the count was just raised for the Arc built here.
    Some(unsafe { Arc::from_raw(p) })
}

/// `AutoRefCount<VertexArray>::operator=(VertexArray*)`: the slot takes a new
/// strong count of `new` and gives back the one it held.
///
/// # Safety
/// `slot` and `new` are null or pointers from `Arc::into_raw` that own a strong count.
pub unsafe fn assign_vertex_array(slot: &mut *mut c_void, new: *const VertexArray) {
    let old = *slot as *const VertexArray;
    if old == new {
        return;
    }
    if !new.is_null() {
        // SAFETY: non-null and, per the contract, an `Arc::into_raw` pointer owning a strong count.
        unsafe { Arc::increment_strong_count(new) };
    }
    *slot = new as *mut c_void;
    if !old.is_null() {
        // SAFETY: `old` was the slot's own pointer, which owned one strong count, now given back.
        unsafe { Arc::decrement_strong_count(old) };
    }
}

/// The live mesh slot `index` of `m`.
///
/// # Safety
/// `index` is below the mesh count, and the slot stays alive and is not accessed through another
/// reference for as long as the returned borrow is used. `m` owns the slot, which bounds the lifetime.
unsafe fn mesh_slot(m: &dyn MeshAndMaterialInterface, index: u32) -> &mut av_iface::ModelMesh {
    // SAFETY: per the contract, `mesh_mut(index)` returns a valid slot owned by `m`.
    unsafe { &mut *m.mesh_mut(index) }
}

/// A new strong count of the vertex array in slot `index` of `m` (`None` when the slot holds none).
fn slot_vertices(m: &dyn MeshAndMaterialInterface, index: u32) -> Option<Arc<VertexArray>> {
    // SAFETY: callers pass `index` below the mesh count; the borrow ends within this call.
    let slot = unsafe { mesh_slot(m, index) };
    // SAFETY: a slot's vertex field is null or an `Arc::into_raw` pointer owning a strong count.
    unsafe { arc_of(slot.vertices) }
}

/// Makes slot `index` of `m` hold a new strong count of `new` (null = none) and gives back its old one.
fn set_slot_vertices(m: &dyn MeshAndMaterialInterface, index: u32, new: *const VertexArray) {
    // SAFETY: callers pass `index` below the mesh count; the borrow ends within this call.
    let slot = unsafe { mesh_slot(m, index) };
    // SAFETY: the slot owns one strong count (slot contract) and `new` is null or a live Arc pointer
    // kept alive by the caller.
    unsafe { assign_vertex_array(&mut slot.vertices, new) };
}

/// A pointer to the colour channel (byte 12) of the first vertex of slot `index`'s stride-24 vertex array.
fn vertex_colors_ptr(m: &dyn MeshAndMaterialInterface, index: u32) -> *mut ColorARGB8 {
    // SAFETY: callers pass `index` below the mesh count; the borrow ends within this call.
    let slot = unsafe { mesh_slot(m, index) };
    let va = slot.vertices.cast::<VertexArray>();
    // SAFETY: the slot holds a live vertex array (format 2, checked by the caller) that the lighting pass
    // writes in place; the slot's own strong count keeps it alive after this call returns.
    let data = unsafe { (*va).data.as_mut_ptr() };
    // SAFETY: 12 bytes into a vertex of the stride-24 array stay inside its data.
    unsafe { data.add(12) }.cast::<ColorARGB8>()
}

/// A snapshot of mesh `index` of `m` with fresh strong counts on its vertex, index and primitive arrays.
fn slot_snapshot(m: &dyn MeshAndMaterialInterface, index: u32) -> ModelMesh {
    // SAFETY: callers pass `index` below the mesh count; the borrow ends within this call.
    let slot = unsafe { mesh_slot(m, index) };
    // SAFETY: each slot field is null or an `Arc::into_raw` pointer owning a strong count.
    unsafe {
        ModelMesh { vertices: arc_of(slot.vertices), indices: arc_of(slot.indices), prims: arc_of(slot.primitives) }
    }
}

/// `ModelProcessor`.
pub struct ModelProcessor {
    pub model: Option<Rc<dyn ModelInstanceInterface>>,
    /// The mesh pointer while it is held.
    pub mesh: Option<Rc<dyn MeshAndMaterialInterface>>,
    /// After `ReleaseModel`, the released pointer is kept and the vertex arrays are still
    /// restored through it (the owner keeps the object alive).
    pub released_mesh: Option<Weak<dyn MeshAndMaterialInterface>>,
    /// The format of the converted arrays.
    pub dest_format: u32,
    /// The original vertex array of each mesh.
    pub saved: Vec<Option<Arc<VertexArray>>>,
    pub bytes: Vec<Vec<u8>>,
    /// Per mesh, the vertex normals (`CreateVertexNormals`).
    pub normals: Vec<Vec<Vector3>>,
    /// Sorts the meshes (`SortMeshes`).
    pub order: Vec<i32>,
    pub released: bool,
}

impl Default for ModelProcessor {
    fn default() -> Self {
        Self::new()
    }
}

impl ModelProcessor {
    /// Creates a processor with null pointers, format 10, and everything else zeroed.
    pub fn new() -> Self {
        Self {
            model: None,
            mesh: None,
            released_mesh: None,
            dest_format: 10,
            saved: Vec::new(),
            bytes: Vec::new(),
            normals: Vec::new(),
            order: Vec::new(),
            released: false,
        }
    }

    /// Sets the destination vertex format.
    pub fn set_dest_format(&mut self, format: u32) {
        self.dest_format = format;
    }

    /// The mesh pointer, whether it is held or released.
    fn mesh_ptr(&self) -> Option<Rc<dyn MeshAndMaterialInterface>> {
        self.mesh.clone().or_else(|| self.released_mesh.as_ref().and_then(Weak::upgrade))
    }

    fn has_mesh_ptr(&self) -> bool {
        self.mesh.is_some() || self.released_mesh.is_some()
    }

    /// Puts the saved arrays back into the meshes. A released mesh that is gone is skipped, since writing through its freed pointer would be unsafe.
    fn restore_meshes(&self) {
        let Some(m) = self.mesh_ptr() else { return };
        for (i, va) in self.saved.iter().enumerate() {
            // `new` is null or the pointer of an Arc kept alive in `self.saved`.
            let new = va.as_ref().map_or(std::ptr::null(), Arc::as_ptr);
            set_slot_vertices(&*m, i.trunc::<u32>(), new);
        }
    }

    /// Releases the mesh pointer when it is not already released, otherwise only forgets it.
    fn drop_mesh_ptr(&mut self) {
        if self.released {
            self.released_mesh = None;
        } else {
            self.mesh = None;
            self.released_mesh = None;
        }
    }

    /// Assigns from another processor: takes a new reference to the incoming model and mesh pointers and drops the old ones, then copies the format, the four vectors and the flag. Self-assignment cannot happen through `&mut`, so it needs no separate branch.
    pub fn assign(&mut self, other: &ModelProcessor) {
        self.model = other.model.clone();
        self.mesh = other.mesh.clone();
        self.released_mesh = other.released_mesh.clone();
        self.dest_format = other.dest_format;
        self.saved = other.saved.clone();
        self.bytes = other.bytes.clone();
        self.normals = other.normals.clone();
        self.order = other.order.clone();
        self.released = other.released;
    }

    /// Undoes the previous model first: saved arrays go back into its meshes, the saved arrays, normals and mesh order are emptied (the byte-array list is left as is), and the mesh pointer is released, or just forgotten after `ReleaseModel`.
    /// Then holds the new model and clears the flag. It refuses the model, drops both pointers and returns 0 if the model is animated with 2 or more frames, has no mesh-and-material handle, has no meshes, or has any mesh whose vertex format is not `PackStandardVertexFormat(2)` (stride 20: position, uv).
    /// Otherwise every mesh gets a new vertex array in `dest_format` (stride `StandardVFStride`) with the same count and box. Each vertex is written as a 24-byte record: position, 0xFFFFFFFF, then uv, whatever the stride. A stride under 24 would overflow the buffer, so this panics instead. The original array is kept. Returns 1.
    pub fn set_model(&mut self, model: Option<&Rc<dyn ModelInstanceInterface>>) -> bool {
        if self.has_mesh_ptr() {
            self.restore_meshes();
            self.saved.clear();
            self.normals.clear();
            self.order.clear();
            self.drop_mesh_ptr();
        }
        self.model = model.cloned();
        self.released = false;
        if let Some(a2) = model {
            let anim = a2.as_animated();
            if let Some(anim) = anim {
                if anim.get_frame_count() >= 2 {
                    self.model = None;
                    drop(anim);
                    return false;
                }
                drop(anim);
            }
            let mm = a2.as_mesh_and_material();
            self.mesh = mm;
            if let Some(m) = self.mesh.clone() {
                // Re-checks the mesh count after every mesh, compared as unsigned.
                if m.mesh_count() != 0 {
                    let mut i = 0u32;
                    loop {
                        let va = slot_vertices(&*m, i).expect("mesh without vertex array");
                        if va.format != pack_standard_vertex_format(2) {
                            self.mesh = None;
                            break;
                        }
                        i += 1;
                        if i >= m.mesh_count().cast_unsigned() {
                            break;
                        }
                    }
                }
            }
        }
        if let Some(m) = self.mesh.clone() {
            let n = m.mesh_count();
            if n != 0 {
                self.saved.resize(n.cast_unsigned() as usize, None);
                let mut i = 0u32;
                loop {
                    self.saved[i as usize] = slot_vertices(&*m, i);
                    let src = self.saved[i as usize].as_ref().expect("mesh without vertex array");
                    let stride = standard_vf_stride(self.dest_format).trunc::<u16>();
                    let count = src.count;
                    let mut data = vec![0u8; stride as usize * count as usize];
                    for k in 0..count as usize {
                        let s = &src.data[k * 20..k * 20 + 20];
                        let d = &mut data[k * 24..k * 24 + 24];
                        d[0..12].copy_from_slice(&s[0..12]);
                        d[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
                        d[16..24].copy_from_slice(&s[12..20]);
                    }
                    let new = Arc::new(VertexArray { format: self.dest_format, stride, count, data, bbox: src.bbox });
                    // The slot takes its own strong count; `new` keeps the array alive meanwhile.
                    set_slot_vertices(&*m, i, Arc::as_ptr(&new));
                    i += 1;
                    if m.mesh_count().cast_unsigned() <= i {
                        break;
                    }
                }
                return true;
            }
        }
        self.model = None;
        self.mesh = None;
        false
    }

    /// Releases the model and the mesh reference without clearing the stored mesh address, and marks the mesh as released.
    pub fn release_model(&mut self) {
        self.model = None;
        let m = self.mesh.take().expect("ReleaseModel without a mesh (null +0x08)");
        self.released_mesh = Some(Rc::downgrade(&m));
        drop(m);
        self.released = true;
    }

    /// Rebuilds the vertex normals. Clears the normals and creates one vector per saved array. For each mesh it makes zeroed normals and zeroed weights, one per vertex. It then walks every primitive of the mesh, re-querying the primitive count on each loop test and comparing unsigned. The triangle indices pick positions in the saved array at byte offset `index * stride` (computed in 32 bits). Each triangle's double-area normal is added to its three vertex normals, and its length is added to the three weights.
    /// Afterwards, each normal whose weight is greater than 0 (NaN does not qualify) is multiplied by `1.0 / weight`. An index past the data or the normals panics rather than reading or writing out of bounds.
    pub fn create_vertex_normals(&mut self) {
        self.normals.clear();
        self.normals.resize(self.saved.len(), Vec::new());
        if self.normals.is_empty() {
            return;
        }
        let m = self.mesh_ptr().expect("CreateVertexNormals without a mesh (null +0x08)");
        let mut weights: Vec<f32> = Vec::new();
        let mut mesh_idx = 0usize;
        loop {
            let saved = self.saved[mesh_idx].clone().expect("CreateVertexNormals: null saved array");
            let count = saved.count as usize;
            let stride = u32::from(saved.stride);
            self.normals[mesh_idx].resize(count, Vector3::new(0.0, 0.0, 0.0));
            weights.resize(count, 0.0);
            weights.fill(0.0);
            let pos = |i: i32| -> [f32; 3] {
                let o = (i.cast_unsigned()).wrapping_mul(stride) as usize;
                let f = |k: usize| f32::from_le_bytes(saved.data[o + k..o + k + 4].try_into().unwrap());
                [f(0), f(4), f(8)]
            };
            let mut prim = 0u32;
            loop {
                // The mesh is re-read on every loop test, as the primitive count may change.
                let res = slot_snapshot(&*m, mesh_idx.trunc::<u32>());
                let nprims = res.prims.as_ref().expect("mesh without primitive array").prims.len().trunc::<u32>();
                if prim >= nprims {
                    break;
                }
                let mut it = TriangleIterator::new(&res, prim as usize).expect("cS3DTriangleIterator::Init");
                while let Some(t) = it.next_triangle_indices() {
                    let n = triangle_double_area_normal(&pos(t[0]), &pos(t[1]), &pos(t[2]));
                    let nv = &mut self.normals[mesh_idx];
                    for &k in &t {
                        let d = &mut nv[k.wrap::<usize>()];
                        d.x += n[0];
                        d.y += n[1];
                        d.z += n[2];
                    }
                    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                    for &k in &t {
                        weights[k.wrap::<usize>()] += len;
                    }
                }
                prim += 1;
            }
            for (k, &w) in weights.iter().enumerate() {
                if w > 0.0 {
                    let inv = 1.0f32 / w;
                    let d = &mut self.normals[mesh_idx][k];
                    d.x *= inv;
                    d.y *= inv;
                    d.z *= inv;
                }
            }
            mesh_idx += 1;
            if mesh_idx >= self.normals.len() {
                break;
            }
        }
    }

    /// Lights the model. Computes the normals first if there are none, then sets bit 3 of material 0's flags. It reads the model's transform into an identity transform. For every mesh whose original format was `PackStandardVertexFormat(2)`, the lighting manager writes the colors (at offset 12 of each 24-byte vertex) from the normals and the rotation, negated when `invert` is set.
    pub fn light_model(&mut self, lm: &dyn LightingManagerInterface, invert: bool) {
        if self.normals.is_empty() {
            self.create_vertex_normals();
        }
        let m = self.mesh_ptr().expect("LightModel without a mesh (null +0x08)");
        // SAFETY: `material_mut(0)` is an interior pointer into the mesh-and-material, valid while `m` lives,
        // and no other reference to it exists during this write.
        unsafe { (*m.material_mut(0)).flags |= 8 };
        let mut t = Transform::default();
        t.rot.rows = [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)];
        t.trans_scale = [0.0, 0.0, 0.0, 1.0];
        self.model.as_ref().expect("LightModel without a model").get_transform(&mut t);
        let mut rot: Matrix3 = t.rot;
        if invert {
            for r in &mut rot.rows {
                *r = Vector3::new(-r.x, -r.y, -r.z);
            }
        }
        let packed2 = pack_standard_vertex_format(2);
        for i in 0..self.saved.len() {
            let fmt = self.saved[i].as_ref().expect("null saved array").format;
            if fmt != packed2 {
                continue;
            }
            let colors = vertex_colors_ptr(&*m, i.trunc::<u32>());
            let nrm = &self.normals[i];
            lm.get_vertex_colors(nrm.len().trunc::<i32>(), nrm.as_ptr(), 12, colors.cast::<ColorARGB8>(), 24, &rot);
        }
    }
}

impl Drop for ModelProcessor {
    /// Releases the model, puts the saved arrays back into the meshes, then releases the mesh pointer (or just forgets it after `ReleaseModel`), and finally drops the vectors.
    fn drop(&mut self) {
        self.model = None;
        if self.has_mesh_ptr() {
            self.restore_meshes();
            self.drop_mesh_ptr();
        }
        self.order.clear();
        self.normals.clear();
        self.bytes.clear();
        self.saved.clear();
    }
}

impl ModelProcessor {
    /// Sorts the held mesh's draw order along `dir`. Does nothing if there is no held mesh. Otherwise clears the order and refills it via [`sort_meshes`] over the mesh count and the mesh accessors of the held mesh. Always returns 0, since the count is only returned when no mesh was inserted, which means 0.
    pub fn sort_meshes(&mut self, dir: &[f32; 3]) -> u32 {
        let Some(mm) = self.mesh.clone() else { return 0 };
        let n = mm.mesh_count().max(0).cast_unsigned();
        let meshes: Vec<ModelMesh> =
            (0..n).map(|i| ModelMesh { vertices: slot_vertices(&*mm, i), indices: None, prims: None }).collect();
        self.order = sort_meshes(&meshes, dir);
        0
    }
}

/// Orders meshes by the projection of their box center onto `dir`, largest first. Each key is inserted before the first existing key that is not greater, so among equal keys the later mesh comes first. A NaN key goes to the front of the keys not greater than it.
pub fn sort_meshes(meshes: &[ModelMesh], dir: &[f32; 3]) -> Vec<i32> {
    let mut keys: Vec<f32> = Vec::with_capacity(meshes.len());
    let mut order: Vec<i32> = Vec::with_capacity(meshes.len());
    for (i, m) in meshes.iter().enumerate() {
        let b = m.vertices.as_ref().map_or(crate::res_model::BoundingBox::EMPTY, |v| v.bbox);
        let cx = f32::midpoint(b.min[0], b.max[0]);
        let cy = f32::midpoint(b.min[1], b.max[1]);
        let cz = f32::midpoint(b.min[2], b.max[2]);
        let key = (cx * dir[0] + cy * dir[1]) + cz * dir[2];
        let k = keys.iter().position(|&x| !(x > key)).unwrap_or(keys.len());
        keys.insert(k, key);
        order.insert(k, i.trunc::<i32>());
    }
    order
}
