//! Every draw is converted into the canonical vertex format and appended to a single ring buffer of 32768 vertices. Draws are queued as primitives and sent to the device when the queue is flushed: on any state change made by the driver, at the end of a frame, or when the ring or the index array fills up.
//! Consecutive point, line or triangle lists of the same kind are merged into one primitive.
//! The buffer is never cleared between uses, so vertex fields that a format lacks keep whatever the ring held before. The exception is when the ring wraps: the buffer is then discarded and recreated, which is modelled here as zeroed memory.

use super::d3d::{D3dDevice, pt};
use super::vertex::{CANONICAL_VERTEX_SIZE, CanonicalVertex, copy_to_vertex_buffer};
use crate::simgl_help::vertex_format::{standard_vf_num_elements, standard_vf_stride};

/// Vertices of the ring (`cPrimitiveManager::Reset`: AllocateVertexBuffer(32768)).
pub const VB_CAPACITY: u32 = 32768;

/// `E_FAIL`, returned when the manager is not started.
pub const E_FAIL: i32 = -2147483640;

/// Maps a GD primitive type to the D3D primitive type used by `DrawPrims` and `DrawPrimsIndexed`.
pub const LOOKUP_PRIMITIVE_TYPE: [u32; 8] = [4, 5, 6, 1, 2, 3, 4, 4];

/// cVertexBuffer.
pub struct VertexBuffer {
    /// The vertices (the locked GL buffer's memory on the Mac).
    pub data: Vec<CanonicalVertex>,
    /// f10 != 0
    allocated: bool,
    /// f18
    pub capacity: u32,
    /// f30: next free vertex.
    pub pos: u32,
    /// f34: start of the last GetVertices/ContinueVertices.
    pub last_start: u32,
    /// f38: start of the last `GetVertices`.
    pub lock_start: u32,
    /// f40: the next lock discards the contents.
    discard: bool,
    /// One past the highest vertex any lock reached since the ring was last zeroed; slots above
    /// it are still default, so a discard only has to clear `..dirty_end`, not the whole ring.
    dirty_end: u32,
    /// f41
    locked: bool,
}

impl VertexBuffer {
    fn new() -> Self {
        Self {
            data: Vec::new(),
            allocated: false,
            capacity: 0,
            pos: 0,
            last_start: 0,
            lock_start: 0,
            discard: false,
            dirty_end: 0,
            locked: false,
        }
    }

    /// `cVertexBuffer::AllocateVertexBuffer`: the capacity and position are
    /// reset, then the device vertex buffer is made — unless the capacity
    /// is 0 or `IDirectDraw7::TestCooperativeLevel` fails (`cooperative`
    /// false), when the buffer stays without one and every lock fails.
    fn allocate(&mut self, capacity: u32, cooperative: bool) {
        self.capacity = capacity;
        self.pos = 0;
        self.discard = false;
        self.dirty_end = 0;
        self.locked = false;
        self.allocated = capacity != 0 && cooperative;
        self.data = vec![CanonicalVertex::default(); if self.allocated { capacity as usize } else { 0 }];
    }

    /// `cVertexBuffer::GetVertices(count`, allowWrap): locks room for `count`
    /// vertices and returns where they start.
    pub fn get_vertices(&mut self, count: u32, allow_wrap: bool) -> Option<u32> {
        if self.locked || !self.allocated || self.capacity < count {
            return None;
        }
        if self.pos + count > self.capacity {
            if !allow_wrap {
                return None;
            }
            self.discard = true;
            self.pos = 0;
        }
        if self.discard {
            self.discard = false;
            let end = (self.dirty_end as usize).min(self.data.len());
            self.data[..end].fill(CanonicalVertex::default());
            self.dirty_end = 0;
        }
        self.locked = true;
        self.lock_start = self.pos;
        self.last_start = self.pos;
        self.pos += count;
        self.dirty_end = self.dirty_end.max(self.pos);
        Some(self.last_start)
    }

    /// `cVertexBuffer::ContinueVertices(count)`: extends the current lock.
    pub fn continue_vertices(&mut self, count: u32) -> Option<u32> {
        if !self.locked {
            return None;
        }
        let end = self.pos + count;
        if end > self.capacity {
            return None;
        }
        self.last_start = self.pos;
        self.pos = end;
        self.dirty_end = self.dirty_end.max(end);
        Some(self.last_start)
    }

    /// `cVertexBuffer::ReleaseVertices`.
    pub fn release_vertices(&mut self) {
        self.locked = false;
    }
}

/// cPrimitive (48 bytes).
#[derive(Clone, Copy, Debug)]
struct Primitive {
    /// D3DPRIMITIVETYPE
    prim: u32,
    /// f4: first vertex in the ring.
    start: u32,
    /// f8
    num_verts: u32,
    /// f10: offset of the indices in the index array (None: not indexed).
    indices: Option<usize>,
    /// f18
    index_count: u32,
}

/// cPrimitiveManager.
pub struct PrimitiveManager {
    /// f20 != 0 (Restart gave it a device).
    started: bool,
    /// f30: queued primitives.
    queue: Vec<Primitive>,
    /// f48: index storage; `index_len` is the vector's size, `index_cap`
    /// its capacity as libc++ grows it (the queue is flushed before the
    /// storage would move).
    indices: Vec<u16>,
    index_len: usize,
    index_cap: usize,
    /// f60: indices handed out since the last flush.
    used: usize,
    /// f68: the vertex buffer (one, created by Init).
    pub vb: VertexBuffer,
}

impl Default for PrimitiveManager {
    fn default() -> Self {
        Self::new()
    }
}

/// The FVF `cPrimitiveManager::QueueVersionA` computes for a format
/// (position, diffuse, TEX1/TEX2).
pub fn format_fvf(format: u32) -> u32 {
    let has_pos = standard_vf_num_elements(format, 0) != 0;
    let mut fvf = if has_pos { 2 } else { 0 };
    if standard_vf_num_elements(format, 5) != 0 {
        fvf = if has_pos { 66 } else { 64 };
    }
    match standard_vf_num_elements(format, 7) {
        n if n >= 2 => fvf | 0x200,
        1 => fvf | 0x100,
        _ => fvf,
    }
}

impl PrimitiveManager {
    pub fn new() -> Self {
        Self {
            started: false,
            queue: Vec::new(),
            indices: Vec::new(),
            index_len: 0,
            index_cap: 0,
            used: 0,
            vb: VertexBuffer::new(),
        }
    }

    /// `cPrimitiveManager::IsStarted`.
    pub fn is_started(&self) -> bool {
        self.started
    }

    /// `cPrimitiveManager::Restart` (+ Reset): the device is taken and the
    /// vertex buffer (one, of the canonical format, made by Init) is
    /// allocated with 32768 vertices. `cooperative` is what
    /// `TestCooperativeLevel` answered for `AllocateVertexBuffer`.
    pub fn start(&mut self, cooperative: bool) {
        self.started = true;
        self.vb.allocate(VB_CAPACITY, cooperative);
    }

    /// `cPrimitiveManager::Stop/Shutdown`.
    pub fn stop(&mut self) {
        self.started = false;
        self.queue.clear();
        self.vb.allocate(0, true);
    }

    /// `cPrimitiveManager::GetIndices(count)`: room for `count` indices,
    /// returned as an offset into the index array. When the array would
    /// have to move, the queue is flushed first.
    pub fn get_indices(&mut self, dev: &mut dyn D3dDevice, count: u32) -> usize {
        let needed = self.used + count as usize;
        if needed > self.index_len {
            if self.index_cap < needed {
                self.flush_internal(dev);
                self.used = 0;
            }
            if needed > self.index_cap {
                self.index_cap = needed.max(self.index_cap * 2);
            }
            self.index_len = needed;
        }
        let at = self.used;
        self.used += count as usize;
        if self.indices.len() < at + count as usize {
            self.indices.resize(at + count as usize, 0);
        }
        at
    }

    /// Mutable access to indices handed out by `get_indices`.
    pub fn index_slice(&mut self, at: usize, count: usize) -> &mut [u16] {
        &mut self.indices[at..at + count]
    }

    /// `cPrimitiveManager::Flush`.
    pub fn flush(&mut self, dev: &mut dyn D3dDevice) -> i32 {
        let r = self.flush_internal(dev);
        self.used = 0;
        r
    }

    /// `cPrimitiveManager::FlushInternal`: draws the queue.
    pub fn flush_internal(&mut self, dev: &mut dyn D3dDevice) -> i32 {
        if self.queue.is_empty() {
            return 0;
        }
        if !self.started {
            return E_FAIL;
        }
        for p in std::mem::take(&mut self.queue) {
            match p.indices {
                None => dev.draw_primitive_vb(p.prim, &self.vb.data, p.start, p.num_verts),
                Some(at) => {
                    let idx = &self.indices[at..at + p.index_count as usize];
                    dev.draw_indexed_primitive_vb(p.prim, &self.vb.data, p.start, p.num_verts, idx)
                }
            };
        }
        0
    }

    /// `cPrimitiveManager::Queue` (QueueVersionA): copies `num_verts` vertices
    /// starting at source vertex `min_index` of `data` into the ring and
    /// queues the primitive. `indices` is an offset from `get_indices`.
    #[allow(clippy::too_many_arguments)]
    pub fn queue(
        &mut self,
        dev: &mut dyn D3dDevice,
        format: u32,
        prim: u32,
        stride: u32,
        min_index: u32,
        num_verts: u32,
        vertex_data: &[u8],
        index_count: u32,
        indices: Option<usize>,
    ) -> i32 {
        if !self.started {
            return E_FAIL;
        }
        if standard_vf_stride(format) >= 33 {
            // DrawPrimsImmediate: DrawPrimitive(Strided) and the indexed
            // forms, which the Mac shim does not implement (they return 0
            // without drawing).
            let _ = format_fvf(format);
            return 0;
        }
        let src_start = (min_index as usize).saturating_mul(stride as usize);
        let src = vertex_data.get(src_start..).unwrap_or(&[]);
        let mut p = Primitive { prim, start: 0, num_verts, indices, index_count };
        if !self.queue.is_empty()
            && let Some(start) = self.vb.get_vertices(num_verts, false)
        {
            self.copy_vertices(format, stride, num_verts, src, start);
            p.start = start;
            self.vb.release_vertices();
            let last = self.queue.last_mut().unwrap();
            if last.prim == prim && prim <= 4 && (22u32 >> prim) & 1 != 0 {
                if let (Some(_), Some(at)) = (last.indices, indices) {
                    let off = start.wrapping_sub(min_index).wrapping_sub(last.start).cast_signed();
                    last.index_count += index_count;
                    last.num_verts += num_verts;
                    super::help::fast_add_offset(&mut self.indices[at..at + index_count as usize], off);
                    return 0;
                }
                if last.indices.is_none() && indices.is_none() {
                    last.num_verts += num_verts;
                    return 0;
                }
            }
            self.add_offset(indices, index_count, min_index);
            self.queue.push(p);
            return 0;
        }
        self.flush_internal(dev);
        let Some(start) = self.vb.get_vertices(num_verts, true) else {
            return 0;
        };
        self.copy_vertices(format, stride, num_verts, src, start);
        p.start = start;
        self.vb.release_vertices();
        self.add_offset(indices, index_count, min_index);
        self.queue.push(p);
        0
    }

    fn add_offset(&mut self, indices: Option<usize>, count: u32, min_index: u32) {
        if min_index != 0
            && let Some(at) = indices
        {
            super::help::fast_add_offset(
                &mut self.indices[at..at + count as usize],
                (min_index.cast_signed()).wrapping_neg(),
            );
        }
    }

    fn copy_vertices(&mut self, format: u32, stride: u32, count: u32, src: &[u8], start: u32) {
        let dst = &mut self.vb.data[start as usize..(start + count) as usize];
        copy_to_vertex_buffer(format, stride, count as usize, src, dst);
    }

    // --- GDriverVertexBufferExtension (QI 164464377) -----------------

    /// `GetVertexBufferName`: always buffer 0.
    pub fn vertex_buffer_name(&self, _format: u32) -> u32 {
        0
    }

    /// `VertexBufferType`: the canonical format (11).
    pub fn vertex_buffer_type(&self, _buffer: u32) -> u32 {
        11
    }

    /// `MaxVertices`.
    pub fn max_vertices(&self, _buffer: u32) -> u32 {
        self.vb.capacity
    }

    /// GetVertices(buffer, count): flushes the queue, then locks `count`
    /// vertices of the ring (wrapping if needed).
    pub fn ext_get_vertices(
        &mut self,
        dev: &mut dyn D3dDevice,
        buffer: u32,
        count: u32,
    ) -> Option<&mut [CanonicalVertex]> {
        if !self.started {
            return None;
        }
        if buffer == 0 {
            self.flush_internal(dev);
            self.used = 0;
        }
        let start = self.vb.get_vertices(count, true)?;
        Some(&mut self.vb.data[start as usize..(start + count) as usize])
    }

    /// ContinueVertices(buffer, count).
    pub fn ext_continue_vertices(&mut self, count: u32) -> Option<&mut [CanonicalVertex]> {
        if !self.started {
            return None;
        }
        let start = self.vb.continue_vertices(count)?;
        Some(&mut self.vb.data[start as usize..(start + count) as usize])
    }

    /// ReleaseVertices(buffer).
    pub fn ext_release_vertices(&mut self) {
        self.vb.release_vertices();
    }

    /// DrawPrims(buffer, prim, …): draws the vertices of the last
    /// GetVertices/ContinueVertices run. `apply` is `cGDriver::ApplyTextureState`.
    pub fn ext_draw_prims(&mut self, dev: &mut dyn D3dDevice, prim: u32) {
        if !self.started {
            return;
        }
        let start = self.vb.lock_start;
        let count = self.vb.pos - start;
        dev.draw_primitive_vb(LOOKUP_PRIMITIVE_TYPE[(prim & 7) as usize], &self.vb.data, start, count);
    }

    /// DrawPrimsIndexed(buffer, prim, count, indices, …).
    pub fn ext_draw_prims_indexed(&mut self, dev: &mut dyn D3dDevice, prim: u32, indices: &[u16]) {
        if !self.started {
            return;
        }
        let start = self.vb.lock_start;
        let count = self.vb.pos - start;
        dev.draw_indexed_primitive_vb(LOOKUP_PRIMITIVE_TYPE[(prim & 7) as usize], &self.vb.data, start, count, indices);
    }
}

/// Bytes of one canonical vertex, re-exported for the renderer.
pub const VERTEX_SIZE: usize = CANONICAL_VERTEX_SIZE;

/// D3D primitive types the merge rule accepts (POINTLIST, LINELIST,
/// TRIANGLELIST: bits of 22).
pub const MERGEABLE: [u32; 3] = [pt::POINTLIST, pt::LINELIST, pt::TRIANGLELIST];

#[cfg(test)]
mod tests {
    use super::*;

    /// A wrap clears every slot a lock reached and nothing else is touched, so the ring after a
    /// discard is all default exactly as when the whole buffer was cleared.
    #[test]
    fn a_discard_clears_all_written_slots() {
        let mut vb = VertexBuffer::new();
        vb.allocate(8, true);
        let a = vb.get_vertices(6, true).unwrap();
        vb.data[a as usize..a as usize + 6].fill(CanonicalVertex([7; 8]));
        vb.release_vertices();
        // 6 + 4 > 8: wraps and discards.
        let b = vb.get_vertices(4, true).unwrap();
        assert_eq!(b, 0);
        assert!(vb.data.iter().all(|v| *v == CanonicalVertex::default()));
    }
}
