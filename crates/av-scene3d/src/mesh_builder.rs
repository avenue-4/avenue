//! Builds a mesh vertex by vertex, with position and lit ARGB8 color (vertex format 1), producing one primitive per `begin` call.
//! Holds the mesh's vertices, indices and primitives, the directional light, the current normal, the current RGBA color, and a flag marking the bounds as dirty.
//! The vertex and primitive arrays are `Arc`s. Writes go through `Arc::make_mut`, so an array shared with another holder is copied on write rather than modified under them.

use std::sync::Arc;

use framework::cast::*;
use graphic::simgl_help::vertex_format::standard_vf_stride;

use crate::res_model::{BoundingBox, ModelMesh, PrimitiveArray, PrimitiveData, VertexArray};

/// `MeshBuilder`.
#[derive(Clone, Debug, Default)]
pub struct MeshBuilder {
    /// The base `ModelMesh`.
    pub mesh: ModelMesh,
    /// Set by the directional light setter.
    pub dir_light: [f32; 3],
    pub normal: [f32; 3],
    /// Color components (r, g, b, a).
    pub color: [f32; 4],
    /// Set when building begins, and cleared once the bounds are recomputed.
    pub dirty: bool,
}

/// Adding `49152.0` to `f` leaves `round(f * 256)` in the low mantissa bits (ulp 1/256). Subtracting the bit pattern of `49152.0` and then computing `x - (x >> 8)` maps 0..=256 onto 0..=255.
#[inline]
fn unit_to_byte(f: f32) -> u32 {
    let x = (f + 49152.0f32).to_bits().wrapping_add(0xb8c0_0000);
    x.wrapping_sub(x >> 8)
}

impl MeshBuilder {
    /// Creates an empty builder with all fields zeroed and the dirty flag cleared.
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears the builder: the vertex count is reset to zero and its bytes are emptied while keeping capacity. The primitive list is truncated to empty. The bounds are left unchanged.
    pub fn clear(&mut self) {
        if let Some(va) = self.mesh.vertices.as_mut() {
            let va = Arc::make_mut(va);
            va.count = 0;
            va.data.clear();
        }
        if let Some(pa) = self.mesh.prims.as_mut() {
            Arc::make_mut(pa).prims.clear();
        }
    }

    /// Sets the dirty flag. Creates the vertex array (format 1, with the standard stride for that format, and an empty box min (1,1,1) max (0,0,0)) and the primitive array if missing.
    /// Then appends a primitive `{type, first = vertex count, count = 0}`.
    pub fn begin(&mut self, prim_type: u32) -> &mut Self {
        self.dirty = true;
        if self.mesh.vertices.is_none() {
            self.mesh.vertices = Some(Arc::new(VertexArray {
                format: 1,
                stride: standard_vf_stride(1).trunc::<u16>(),
                count: 0,
                data: Vec::new(),
                bbox: BoundingBox::EMPTY,
            }));
        }
        if self.mesh.prims.is_none() {
            self.mesh.prims = Some(Arc::new(PrimitiveArray::default()));
        }
        let first = u32::from(self.mesh.vertices.as_ref().unwrap().count);
        let pa = Arc::make_mut(self.mesh.prims.as_mut().unwrap());
        pa.prims.push(PrimitiveData { prim_type, first, count: 0 });
        self
    }

    /// Appends a vertex with the given position and a color lit by `(light . normal) * 0.7 + 0.3`. The dot product is computed in f32 and the affine part in f64.
    /// The color is packed as ARGB8 with red in the low byte.
    /// The vertex count is stored as a u16, but the byte vector size is computed from the 32-bit `count + 1`. The vertex is written at the old count times the stride.
    /// Panics if `begin` has not been called, since there is no vertex array yet.
    pub fn p(&mut self, pos: &[f32; 3]) -> &mut Self {
        let l = &self.dir_light;
        let n = &self.normal;
        let dot = l[0] * n[0] + l[1] * n[1];
        let dot = l[2] * n[2] + dot;
        let k = (f64::from(dot) * 0.7 + 0.3).to_f32_lossy();
        let r = unit_to_byte(self.color[0] * k);
        let g = unit_to_byte(self.color[1] * k);
        let b = unit_to_byte(k * self.color[2]);
        let a = unit_to_byte(self.color[3]);
        let argb = (r & 0xff) | (a << 24) | ((g << 8) & 0xffff) | ((b << 16) & 0xff_0000);
        let va = Arc::make_mut(self.mesh.vertices.as_mut().expect("Begin before P"));
        let old = va.count as usize;
        let new = old.trunc::<u32>() + 1;
        va.count = new.trunc::<u16>();
        let stride = va.stride as usize;
        va.data.resize((new.wrapping_mul(stride.trunc::<u32>())) as usize, 0);
        let o = old * stride;
        for (i, w) in [pos[0].to_bits(), pos[1].to_bits(), pos[2].to_bits(), argb].iter().enumerate() {
            va.data[o + i * 4..o + i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        self
    }

    /// Sets the normal.
    pub fn n(&mut self, v: &[f32; 3]) -> &mut Self {
        self.normal = *v;
        self
    }

    /// Sets the RGB color, with alpha 1.0.
    pub fn c3(&mut self, v: &[f32; 3]) -> &mut Self {
        self.color = [v[0], v[1], v[2], 1.0];
        self
    }

    /// Sets the RGBA color.
    pub fn c4(&mut self, v: &[f32; 4]) -> &mut Self {
        self.color = *v;
        self
    }

    /// Sets the directional light.
    pub fn set_dir_light(&mut self, v: &[f32; 3]) -> &mut Self {
        self.dir_light = *v;
        self
    }

    /// When dirty, grows the vertex array's bounding box over all vertices. Min and max use the running value as the first operand, so a NaN coordinate is taken.
    /// If the box is empty (min.x > max.x), it is seeded from the first vertex. Then the dirty flag is cleared.
    /// Panics if the box is empty and there are no vertices, since the vertex count would underflow.
    pub fn mesh(&mut self) -> &mut Self {
        if !self.dirty {
            return self;
        }
        let Some(va) = self.mesh.vertices.as_mut() else { return self };
        let va = Arc::make_mut(va);
        let stride = va.stride as usize;
        let rd = |d: &[u8], o: usize| f32::from_le_bytes(d[o..o + 4].try_into().unwrap());
        let mut n = u32::from(va.count);
        let mut o = 0usize;
        let b = &mut va.bbox;
        if b.min[0] > b.max[0] {
            n = n.wrapping_sub(1);
            let p = [rd(&va.data, 0), rd(&va.data, 4), rd(&va.data, 8)];
            b.min = p;
            b.max = p;
            o += stride;
        }
        while n != 0 {
            n -= 1;
            for k in 0..3 {
                let v = rd(&va.data, o + k * 4);
                b.max[k] = if b.max[k] > v { b.max[k] } else { v };
                b.min[k] = if b.min[k] < v { b.min[k] } else { v };
            }
            o += stride;
        }
        self.dirty = false;
        self
    }
}

impl Drop for MeshBuilder {
    /// Dropping the builder drops the three `Arc`s held by `mesh`, which is all the cleanup needed.
    fn drop(&mut self) {}
}
