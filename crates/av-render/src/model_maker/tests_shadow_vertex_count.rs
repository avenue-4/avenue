//! Tree and building shadows never appear in the game. `CreateOccupantShadow` adds a shadow per mesh only when the mesh's vertex array has at least 3 vertices.
//! It reads the vertex count from the array and extracts the positions (element 0) and texture coordinates (element 7) from the data in the array's format (`ExtractElements`).
//! Reading those fields raw from the Rust `VertexArray` behind the mesh's `Arc` pointer always gave 0 vertices.
use super::*;
use ::av_scene3d::res_model::VertexArray;
use std::sync::Arc;

/// A mesh as `Mesh` gives it: the vertex array is held through an `Arc` pointer that owns one count
/// (the `ModelMesh` contract), or is null when there is none; no indices or primitives.
struct Mesh(ModelMesh);
impl Mesh {
    fn new(va: Option<VertexArray>) -> Mesh {
        let f0 = va.map_or(std::ptr::null_mut(), |va| Arc::into_raw(Arc::new(va)) as *mut std::ffi::c_void);
        Mesh(ModelMesh { vertices: f0, indices: std::ptr::null_mut(), primitives: std::ptr::null_mut() })
    }
}
impl Drop for Mesh {
    fn drop(&mut self) {
        if !self.0.vertices.is_null() {
            // SAFETY: f0 is the Arc::into_raw of `new`, released once here.
            unsafe { drop(Arc::from_raw(self.0.vertices as *const VertexArray)) }
        }
    }
}

/// Format 2 (stride 20): position (12 bytes) then one texture coordinate pair (8 bytes).
fn quad() -> VertexArray {
    let pts: [[f32; 5]; 4] =
        [[0.0, 1.0, 2.0, 0.0, 0.0], [3.0, 4.0, 5.0, 1.0, 0.0], [6.0, 7.0, 8.0, 1.0, 1.0], [9.0, 10.0, 11.0, 0.0, 1.0]];
    let data: Vec<u8> = pts.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
    VertexArray { format: 2, stride: 20, count: 4, data, bbox: ::av_scene3d::res_model::BoundingBox::EMPTY }
}

/// Behaviour: the shadow's vertex count is the mesh vertex array's count (4 here, so the mesh passes the `>= 3` test and gets its `AddShadow`); a mesh without array has none.
/// Why: the count is read from the array; a raw read of the Rust struct gave 0 and no shadow.
#[test]
fn vertex_count_is_the_arrays_count() {
    let mut m = Mesh::new(Some(quad()));
    assert_eq!(shadow_mesh_vertex_count(&raw mut m.0), 4);
    let mut empty = Mesh::new(None);
    assert_eq!(shadow_mesh_vertex_count(&raw mut empty.0), 0);
}

/// Behaviour: the positions and texture coordinates handed to `AddShadow` are elements 0 and 7 of each vertex. Why: they are extracted from the array's data in its format by two `ExtractElements` calls in `CreateOccupantShadow`.
#[test]
fn elements_are_positions_and_uvs() {
    let mut m = Mesh::new(Some(quad()));
    let mut v = vec![Vector3 { x: 0.0, y: 0.0, z: 0.0 }; 4];
    let mut t = vec![Vector2 { x: 0.0, y: 0.0 }; 4];
    shadow_mesh_elements(&raw mut m.0, 4, &mut v, &mut t);
    let pos: Vec<[f32; 3]> = v.iter().map(|p| [p.x, p.y, p.z]).collect();
    let uv: Vec<[f32; 2]> = t.iter().map(|p| [p.x, p.y]).collect();
    assert_eq!(pos, vec![[0.0, 1.0, 2.0], [3.0, 4.0, 5.0], [6.0, 7.0, 8.0], [9.0, 10.0, 11.0]]);
    assert_eq!(uv, vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
}
