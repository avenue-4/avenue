//! A growable vertex/index pool: callers ask for room for N primitives, the pool grows its vertex and index buffers and lets an init callback fill the new part, then `Draw` hands everything to the draw context in batches of 1536.
//! The buffers are `Vec`s and the callbacks and getters work on slices rather than raw pointers, so an out-of-range write panics instead of corrupting memory.

/// Fills the vertices from `from` up to (not including) `to` in the whole vertex buffer.
/// The function receives the start of the buffer as its first argument.
use framework::cast::*;
pub type VertexInitFn = fn(&mut [u8], u32, u32);
/// Fills the indices from `from` up to (not including) `to`.
pub type IndexInitFn = fn(&mut [u16], u32, u32);

/// The three calls the pool's `draw` makes on the draw context. Implementations forward them.
pub trait PrimitivePoolDrawContext {
    fn set_vertex_buffer(&mut self, format: i32, count: u32, vertices: &[u8]) -> u64;
    fn draw_prims(&mut self, prim: i32, start: i32, count: i32) -> u64;
    /// `indices` starts at the first index drawn.
    fn draw_prims_indexed(&mut self, prim: i32, count: i32, indices: &[u16]) -> u64;
}

/// Dropping the pool frees the index buffer, then the vertex buffer; here the fields' `Drop` implementations do this.
#[derive(Debug)]
pub struct PrimitivePool {
    /// The primitive type, as an `eGDPrimType` value.
    pub prim_type: i32,
    /// The number of vertices per primitive.
    pub vertices_per_prim: u32,
    /// The number of indices per primitive.
    pub indices_per_prim: u32,
    /// The vertex format, as an `eGDVertexFormat` value.
    pub vertex_format: i32,
    /// The vertex data, as a byte vector.
    pub vertices: Vec<u8>,
    /// Bytes per vertex, from the standard vertex-format stride.
    pub stride: u32,
    /// The number of vertices handed out so far.
    pub vertices_used: u32,
    pub vertex_init: Option<VertexInitFn>,
    /// The index data, as a vector of unsigned shorts.
    pub indices: Vec<u16>,
    /// The number of indices handed out so far.
    pub indices_used: u32,
    pub index_init: Option<IndexInitFn>,
}

impl Default for PrimitivePool {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for PrimitivePool {
    /// Cloning copies each field member by member, with the vectors cloned through their own `Clone`.
    fn clone(&self) -> Self {
        PrimitivePool {
            prim_type: self.prim_type,
            vertices_per_prim: self.vertices_per_prim,
            indices_per_prim: self.indices_per_prim,
            vertex_format: self.vertex_format,
            vertices: self.vertices.clone(),
            stride: self.stride,
            vertices_used: self.vertices_used,
            vertex_init: self.vertex_init,
            indices: self.indices.clone(),
            indices_used: self.indices_used,
            index_init: self.index_init,
        }
    }
}

/// The `V3F_C4UB_T2F` quad initialisers: per vertex (24 bytes) the colour dword (at byte 12)
/// becomes 0xffffffff, u (at byte 16) `((k - first) >> 1) & 1` (inverted for `h_flip`) and v (at
/// byte 20) `(k >> 1) & 1`, k counting from `first` for the first vertex written, whatever `from`
/// is.
fn quad_vertex_init(buf: &mut [u8], from: u32, to: u32, first: u32, h_flip: bool) {
    if from == to {
        return;
    }
    let mut k = first;
    let mut i = from as usize;
    loop {
        let v = &mut buf[i * 24..i * 24 + 24];
        let u = (k - first) >> 1;
        let u = if h_flip { !u & 1 } else { u & 1 };
        v[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        v[16..20].copy_from_slice(&(u.cast_signed().to_f32_lossy()).to_le_bytes());
        v[20..24].copy_from_slice(&((k >> 1 & 1).cast_signed().to_f32_lossy()).to_le_bytes());
        k = k.wrapping_add(1);
        i += 1;
        if i == to as usize {
            break;
        }
    }
}

impl PrimitivePool {
    /// Fills vertices `[from, to)` with texture corners (0,0) (0,1) (1,1) (1,0) per quad.
    pub fn quad_vertex_init_v3f_c4ub_t2f(buf: &mut [u8], from: u32, to: u32) {
        quad_vertex_init(buf, from, to, 1, false);
    }

    /// Vertically flipped variant: the counter starts at 3, so v runs 1 0 0 1.
    pub fn v_flip_quad_vertex_init_v3f_c4ub_t2f(buf: &mut [u8], from: u32, to: u32) {
        quad_vertex_init(buf, from, to, 3, false);
    }

    /// Horizontally flipped variant: u is `~(k >> 1) & 1`.
    pub fn h_flip_quad_vertex_init_v3f_c4ub_t2f(buf: &mut [u8], from: u32, to: u32) {
        quad_vertex_init(buf, from, to, 1, true);
    }

    /// Writes two triangles (0 1 2) (0 2 3) per quad; the first vertex is `(from << 2) / 6` (u32), six indices per step until `to`.
    pub fn quad_tri_list_index_init(buf: &mut [u16], from: u32, to: u32) {
        if from == to {
            return;
        }
        let mut v = (from << 2) / 6;
        let mut i = from as usize;
        loop {
            let q = &mut buf[i..i + 6];
            q[0] = v.trunc::<u16>();
            q[1] = v.wrapping_add(1).trunc::<u16>();
            q[2] = v.wrapping_add(2).trunc::<u16>();
            q[3] = v.trunc::<u16>();
            q[4] = v.wrapping_add(2).trunc::<u16>();
            q[5] = v.wrapping_add(3).trunc::<u16>();
            v = v.wrapping_add(4);
            i += 6;
            if i == to as usize {
                break;
            }
        }
    }

    /// Starts as a triangle list (6) with 4 vertices and no index per primitive, format 10 (`V3F_C4UB_T2F`), stride 0 until `set_format` is called.
    pub fn new() -> Self {
        PrimitivePool {
            prim_type: 6,
            vertices_per_prim: 4,
            indices_per_prim: 0,
            vertex_format: 10,
            vertices: Vec::new(),
            stride: 0,
            vertices_used: 0,
            vertex_init: None,
            indices: Vec::new(),
            indices_used: 0,
            index_init: None,
        }
    }

    /// Sets the vertex buffer, then draws from the end in batches of 1536 while more than 1536 remain, consuming the used counts, leaving `vertices_used`/`indices_used` at the last batch. The rest is drawn from the start. Returns the last draw's result.
    pub fn draw(&mut self, dc: &mut dyn PrimitivePoolDrawContext) -> u64 {
        dc.set_vertex_buffer(self.vertex_format, self.vertices_used, &self.vertices);
        if self.indices_used == 0 {
            if self.vertices_used >= 1537 {
                loop {
                    dc.draw_prims(self.prim_type, self.vertices_used.wrapping_sub(1536).cast_signed(), 1536);
                    self.vertices_used = self.vertices_used.wrapping_sub(1536);
                    if self.vertices_used <= 1536 {
                        break;
                    }
                }
            }
            return dc.draw_prims(self.prim_type, 0, self.vertices_used.cast_signed());
        }
        if self.indices_used >= 1537 {
            loop {
                let start = self.indices_used.wrapping_sub(1536) as usize;
                dc.draw_prims_indexed(self.prim_type, 1536, &self.indices[start..]);
                self.indices_used = self.indices_used.wrapping_sub(1536);
                if self.indices_used <= 1536 {
                    break;
                }
            }
        }
        dc.draw_prims_indexed(self.prim_type, self.indices_used.cast_signed(), &self.indices)
    }

    /// Stores the format, the stride from the standard vertex-format stride, and the callbacks, and empties both vectors (length goes to zero, capacity stays).
    pub fn set_format(
        &mut self,
        prim_type: i32,
        vertices_per_prim: u32,
        indices_per_prim: u32,
        vertex_format: i32,
        vertex_init: Option<VertexInitFn>,
        index_init: Option<IndexInitFn>,
    ) {
        let stride = standard_vf_stride(vertex_format);
        self.set_format_with_stride(
            prim_type,
            vertices_per_prim,
            indices_per_prim,
            vertex_format,
            stride,
            vertex_init,
            index_init,
        );
    }

    /// Second half of `set_format`, run after the stride is computed.
    fn set_format_with_stride(
        &mut self,
        prim_type: i32,
        vertices_per_prim: u32,
        indices_per_prim: u32,
        vertex_format: i32,
        stride: i32,
        vertex_init: Option<VertexInitFn>,
        index_init: Option<IndexInitFn>,
    ) {
        self.prim_type = prim_type;
        self.vertices_per_prim = vertices_per_prim;
        self.indices_per_prim = indices_per_prim;
        self.vertex_format = vertex_format;
        self.stride = stride.cast_unsigned();
        self.vertex_init = vertex_init;
        self.index_init = index_init;
        self.vertices_used = 0;
        self.indices_used = 0;
        self.indices.clear();
        self.vertices.clear();
    }

    /// Number of vertices used so far.
    pub fn vertices_used(&self) -> u32 {
        self.vertices_used
    }

    /// The index buffer's data as a mutable slice.
    pub fn indices(&mut self) -> &mut [u16] {
        &mut self.indices
    }

    /// Number of indices used so far.
    pub fn indices_used(&self) -> u32 {
        self.indices_used
    }

    /// Ensures room for `prims` primitives. When the byte size is below `stride * (used + n)` (computed as a signed int), the vector grows to exactly that with zeros and the init callback fills vertices `[used, used + n)`; no callback runs when the old bytes already suffice. Returns the buffer from the first new vertex on.
    pub fn get_prim_vertices(&mut self, prims: u32) -> &mut [u8] {
        let n = prims.wrapping_mul(self.vertices_per_prim);
        let need =
            i64::from(self.stride.wrapping_mul(self.vertices_used.wrapping_add(n)).cast_signed()).cast_unsigned();
        if (self.vertices.len() as u64) < need {
            self.vertices.resize(need.wrap::<usize>(), 0);
            if let Some(init) = self.vertex_init {
                init(&mut self.vertices, self.vertices_used, self.vertices_used.wrapping_add(n));
            }
        }
        let used = self.vertices_used;
        let off = self.stride.wrapping_mul(used) as usize;
        self.vertices_used = n.wrapping_add(used);
        &mut self.vertices[off..]
    }

    /// Same as `get_prim_vertices`, but for indices: resizes to `used + n` (signed int) when the count is smaller, then calls the init callback with the old count (truncated to int) and the new one.
    pub fn get_prim_indices(&mut self, prims: u32) -> &mut [u16] {
        let n = prims.wrapping_mul(self.indices_per_prim);
        let need = self.indices_used.wrapping_add(n).cast_signed();
        let count = self.indices.len() as u64;
        let old = count.trunc::<i32>();
        if count < i64::from(need).cast_unsigned() {
            self.indices.resize(i64::from(need).cast_unsigned().wrap::<usize>(), 0);
            if let Some(init) = self.index_init {
                init(&mut self.indices, old.cast_unsigned(), need.cast_unsigned());
            }
        }
        let used = self.indices_used;
        self.indices_used = n.wrapping_add(used);
        &mut self.indices[used as usize..]
    }

    /// Resets both used counts to 0; the buffers and their contents are kept.
    pub fn restart_arrays(&mut self) {
        self.vertices_used = 0;
        self.indices_used = 0;
    }
}

/// Returns the standard vertex stride for a format; the format is passed as its 32-bit value.
fn standard_vf_stride(format: i32) -> i32 {
    graphic::simgl_help::vertex_format::standard_vf_stride(format.cast_unsigned())
}
