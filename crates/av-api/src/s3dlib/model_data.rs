//! `ModelData` (a list of meshes, then a list of materials; no runtime type information or
//! methods of its own: the original's skeleton tool finds nothing) and the arrays its meshes point
//! to, moved from `av_scene3d::res_model` (which re-exports them): the model-frame lookup takes it by
//! type.
//!
//! Not glob-exported at the crate root: this `BoundingBox` (arrays) and `ModelMesh` (the three
//! `Arc`s) are av_scene3d's views; the crate root has the `#[repr(C)]` ones the generated interfaces
//! use. Only `ModelData` is re-exported there.

use std::sync::Arc;

use super::material::Material;

/// The lowest corner of the box; `max` holds the highest corner. The "empty" box of the
/// constructors has low corner (1, 1, 1) and high corner (0, 0, 0) (`min.x > max.x` means
/// empty).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoundingBox {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

impl BoundingBox {
    /// The seed `VertexArray` and `GetModelBounds` start from.
    pub const EMPTY: BoundingBox = BoundingBox { min: [1.0; 3], max: [0.0; 3] };
}

/// Vertex array: the vertex format, with the stride, count, vertex bytes and bounding box stored alongside it.
/// Allocation and freeing are plain `malloc` and a null-checked `free`; this is the backing allocation for the `Arc`.
#[derive(Clone, Debug, PartialEq)]
pub struct VertexArray {
    /// eGDVertexFormat (named or packed). The constructor's default is 2 (stride 20).
    pub format: u32,
    pub stride: u16,
    pub count: u16,
    pub data: Vec<u8>,
    pub bbox: BoundingBox,
}

impl VertexArray {
    /// Position of vertex `i` (the first 12 bytes of the vertex).
    pub fn position(&self, i: usize) -> [f32; 3] {
        let o = i * self.stride as usize;
        let f = |k: usize| f32::from_le_bytes(self.data[o + k..o + k + 4].try_into().unwrap());
        [f(0), f(4), f(8)]
    }
}

/// Index array: a list of u16 indices and a reference count.
/// Allocation and freeing are plain `malloc` and a null-checked `free`; this is the backing allocation for the `Arc`.
/// Releasing decrements the count (a u16) while it is above 1. Otherwise it frees the list and the object and returns 0, which drops the last `Arc`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexArray {
    pub indices: Vec<u16>,
}

/// `PrimitiveData` (12 bytes): three words, see `TriangleIterator`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrimitiveData {
    /// eGDPrimType.
    pub prim_type: u32,
    /// First index (or vertex) of the primitive.
    pub first: u32,
    /// Number of indices (or vertices).
    pub count: u32,
}

/// Primitive array: a list of `PrimitiveData`.
/// Allocation and freeing are plain `malloc` and a null-checked `free`; this is the backing allocation for the
/// `Arc`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrimitiveArray {
    pub prims: Vec<PrimitiveData>,
}

/// Mesh of a model frame, holding three reference-counted groups.
/// Dropping the mesh releases the primitives, the indices and the vertices. Each count is decremented while it is above 1; otherwise the vector and the array are freed. This drops the three `Arc`s in field order; the order of the frees is not observable.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelMesh {
    pub vertices: Option<Arc<VertexArray>>,
    pub indices: Option<Arc<IndexArray>>,
    pub prims: Option<Arc<PrimitiveArray>>,
}

/// A list of `ModelMesh` values, followed by a list of `Material` values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelData {
    pub meshes: Vec<ModelMesh>,
    pub materials: Vec<Material>,
}

#[cfg(test)]
mod tests;
