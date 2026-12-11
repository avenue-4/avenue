//! Vertex buffer path of the Mac OpenGL driver: rows of terrain vertices are copied into the extension's buffer, and triangle indices are remapped to that buffer.
//! The driver's mapped memory is the `Vec<u8>` in [`VertBufState::buf`], handed to the extension on unlock.
//! `is_fast_ati_card` is always false because this port has no ATI path.
//! Querying vertex array support has no effect beyond its first call.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Mutex;

use crate::terrain_view3_d::ViewPoint;

use av_api::services::ctx;
use framework::Object;
use framework::cast::*;

/// IID of the vertex buffer extension, requested from the driver via the interface lookup (decimal 164464377).
pub const IID_VERTEX_BUFFER_EXTENSION: u32 = 0x09cd_86f9;
/// Tipo de buffer pedido (slot 3) e conferido (slot 4).
const BUFFER_KIND: i32 = 11;
/// Índice do bool kUseVertexBuffers (`f18[1656]` = 25 * 0x40 + 0x38).
const RP_USE_VERTEX_BUFFERS: u32 = 25;
/// Bytes de um vértice do terreno em spVertexData (`a4 * 32`).
const VERTEX_BYTES: usize = 32;

/// The slots of the extension that VertBufExtn calls (the concrete type is the driver's).
pub trait VertexBufferExtension {
    /// Creates a buffer of the given kind and returns its name.
    fn gen_buffer(&self, kind: i32) -> i32;
    /// Returns the kind of the buffer `name`.
    fn buffer_kind(&self, name: i32) -> i32;
    /// Returns the capacity of `name`, in vertices.
    fn capacity(&self, name: i32) -> u32;
    /// Maps `count` vertices of `name` (`last` is the final column); false means null.
    fn lock(&self, name: i32, count: i32, last: i32) -> bool;
    /// Unmaps `name`, with the bytes written.
    fn unlock(&self, name: i32, bytes: &[u8]);
    /// Draws `count` indices of `name`, `bytes` of vertices.
    fn draw_indexed(&self, name: i32, first: i32, count: i32, indices: &[u16], base: i32, bytes: i32);
}
framework::interface_id!(dyn VertexBufferExtension = IID_VERTEX_BUFFER_EXTENSION);

/// What the vertex data points at. The terrain view supplies the terrain or water point arrays, and each row load reads whatever those arrays hold at the moment of the draw.
/// `Points` keeps that: a reference to the array, read under its lock by each row load, so nothing is copied per frame.
/// `Bytes` is a buffer owned here (the lava's vertices, which are not kept as 32 B records).
pub enum VertexData {
    Bytes(Rc<[u8]>),
    Points(&'static Mutex<Vec<ViewPoint>>),
}

impl Default for VertexData {
    fn default() -> Self {
        Self::Bytes(Rc::from([]))
    }
}

/// The 32 B records of `pts` as the driver reads them: `ViewPoint` is `repr(C)`, 32 B, plain data
/// with no padding (the layout of the original's records).
fn view_points_bytes(pts: &[ViewPoint]) -> &[u8] {
    const _: () = assert!(std::mem::size_of::<ViewPoint>() == VERTEX_BYTES);
    // SAFETY: ViewPoint is repr(C) plain old data (f32, [u8; 4], u32) without padding, so its
    // `size_of_val` bytes are initialized; u8 has alignment 1 and the borrow keeps `pts` alive.
    unsafe { std::slice::from_raw_parts(pts.as_ptr().cast::<u8>(), std::mem::size_of_val(pts)) }
}

/// Os estáticos de VertBufExtn.
#[derive(Default)]
pub struct VertBufState {
    pub extn: Option<Rc<dyn VertexBufferExtension>>,
    /// None when there is no buffer.
    pub buf: Option<Vec<u8>>,
    /// This exists only in Avenue. It holds the storage of the last span buffer, which is given
    /// back after `unlock` and reused by the next `lock`, so a frame does not allocate one buffer
    /// per span.
    pub spare: Vec<u8>,
    pub name: i32,
    pub capacity: u32,
    pub num_verts: i32,
    pub num_indices: i32,
    /// Triangle indices remapped to the buffer.
    pub vert_buf_tri_indices: Vec<u16>,
    /// The terrain's vertices, 32 B each.
    pub vertex_data: VertexData,
    pub index_buffer: Rc<[u16]>,
    pub index_buffer_is_for_whole_city: bool,
    pub cell_count_x: i32,
    pub cell_count_z: i32,
    pub vertex_count_x: i32,
    pub num_triangle_indices_per_row: i32,
}

thread_local! {
    /// The statics (the render thread is the only one that uses them).
    pub static STATE: RefCell<VertBufState> = RefCell::new(VertBufState::default());
}

/// Always false: there is no ATI path in this port (see the module docs).
fn is_fast_ati_card() -> bool {
    false
}

/// No-op: the SSE row copy does nothing.
pub fn copy_row_sse(_dst: &mut [f32], _src: &[f32], _n: u32) {}

/// Copies a row of `n` vertices, each 32 B in the source, into 48 B slots in `dst`.
/// The first 16 B are copied as-is to the start of the slot.
/// The colour is unpacked into four floats `(>> 24, >> 16, >> 8, low byte) * (1/255)` in the next 16 B.
/// The 16 B after that are written to the start of the next vertex, which overwrites them;
/// the last vertex writes 16 B past 48 * n.
/// The last 16 B of each slot are never written. `dst` needs 12 * n + 4 floats.
pub fn copy_row_no_altivec(dst: &mut [f32], src: &[f32], n: u32) {
    let k = f32::from_bits(0x3b80_8081);
    for i in 0..n as usize {
        let (s, o) = (&src[i * 8..i * 8 + 8], i * 12);
        let c = s[3].to_bits();
        dst[o..o + 4].copy_from_slice(&s[0..4]);
        dst[o + 4] = (c >> 24).cast_signed().to_f32_lossy() * k;
        dst[o + 5] = i32::from((c >> 16).trunc::<u8>()).to_f32_lossy() * k;
        dst[o + 6] = i32::from((c >> 8).trunc::<u8>()).to_f32_lossy() * k;
        dst[o + 7] = i32::from(c.trunc::<u8>()).to_f32_lossy() * k;
        dst[o + 12..o + 16].copy_from_slice(&s[4..8]);
    }
}

/// Always returns true.
pub fn create_buffer() -> bool {
    true
}

/// Copies `count` vertices from row `row`, starting at column `col`, to the end of the buffer.
/// Always returns true; the return value carries no meaning.
pub fn load_vert_row_into_buf(row: i32, col: i32, count: i32) -> bool {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let first = (row.wrapping_mul(s.vertex_count_x).wrapping_add(col) as isize).cast_unsigned();
        let _ati = is_fast_ati_card();
        let at = s.num_verts.wrap::<usize>() * VERTEX_BYTES;
        if count > 0 {
            let n = count.wrap::<usize>() * VERTEX_BYTES;
            let from = first * VERTEX_BYTES;
            let VertBufState { vertex_data, buf, .. } = &mut *s;
            let buf = buf.as_mut().expect("spBuf");
            // The row goes to `at..at + n`; appended when the buffer ends at `at` (the usual case),
            // so the bytes are not zeroed first.
            let copy = |src: &[u8], buf: &mut Vec<u8>| {
                if buf.len() == at {
                    buf.extend_from_slice(src);
                } else {
                    if buf.len() < at + n {
                        buf.resize(at + n, 0);
                    }
                    buf[at..at + n].copy_from_slice(src);
                }
            };
            match vertex_data {
                VertexData::Bytes(b) => copy(&b[from..from + n], buf),
                VertexData::Points(m) => {
                    let pts = m.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    copy(&view_points_bytes(&pts)[from..from + n], buf);
                }
            }
        }
        s.num_verts = s.num_verts.wrapping_add(count);
    });
    true
}

/// Unmaps the buffer and draws the accumulated indices.
pub fn flush_buffer() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.num_verts == 0 || s.buf.is_none() {
            return;
        }
        let extn = s.extn.clone().expect("spExtn");
        let mut data = s.buf.take().unwrap_or_default();
        extn.unlock(s.name, &data);
        if s.num_indices > 0 {
            let count = (s.num_indices.cast_unsigned() / 3 * 3).cast_signed();
            let bytes = (if is_fast_ati_card() { 56 } else { 32 }) * s.num_verts;
            extn.draw_indexed(s.name, 0, count, &s.vert_buf_tri_indices, 0, bytes);
        }
        s.num_verts = 0;
        s.num_indices = 0;
        data.clear();
        s.spare = data;
    });
}

/// Loads the rows `row` and `row + 1` for columns `col..=last`, remaps the triangle indices to the buffer, and unloads.
pub fn draw_prims_indexed_using_vert_buf(row: i32, col: i32, last: i32) {
    let cols = last.wrapping_sub(col);
    let (extn, name) = STATE.with(|s| {
        let s = s.borrow();
        (s.extn.clone().expect("spExtn"), s.name)
    });
    let ok = extn.lock(name, (cols << 1).wrapping_add(2), last);
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.buf = if ok { Some(std::mem::take(&mut s.spare)) } else { None };
    });
    if !ok {
        return;
    }
    let n = cols.wrapping_add(1);
    let first_row_base = STATE.with(|s| s.borrow().num_verts);
    load_vert_row_into_buf(row, col, n);
    let second_row_base = STATE.with(|s| s.borrow().num_verts);
    load_vert_row_into_buf(row.wrapping_add(1), col, n);
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let emit = (i64::from(cols) * 2 * 3).trunc::<i32>();
        let total = (i64::from(s.num_indices) + i64::from(cols) * 6).cast_unsigned();
        if (s.vert_buf_tri_indices.len() as u64) < total {
            s.vert_buf_tri_indices.resize((total.trunc::<i32>()).wrapping_add(16).wrap::<usize>(), 0);
        }
        let second_row_end = second_row_base.wrapping_sub(s.vertex_count_x);
        let mut src = ((col << 1) * 3).wrap::<usize>();
        if s.index_buffer_is_for_whole_city {
            src += s.num_triangle_indices_per_row.wrap::<usize>() * row.wrap::<usize>();
        }
        let (lo, hi) = (first_row_base.wrapping_sub(col), second_row_end.wrapping_sub(col));
        let base = s.num_indices.wrap::<usize>();
        let cx = s.cell_count_x;
        let ib = s.index_buffer.clone();
        for k in 0..emit.max(0).wrap::<usize>() {
            let v = i32::from(ib[src + k]);
            let off = if cx >= v { lo } else { hi };
            s.vert_buf_tri_indices[base + k] = off.wrapping_add(v).trunc::<u16>();
        }
        s.num_indices = total.trunc::<i32>();
    });
    flush_buffer();
}

/// Asks the driver for the extension and sizes the indices.
/// Returns true when the shared instance is returned.
pub fn get_vertex_buffer_extension(driver: &Rc<dyn Object>) -> bool {
    let use_vb = ctx().try_render_properties().is_some_and(|p| p.bool_value(RP_USE_VERTEX_BUFFERS));
    if !use_vb {
        return false;
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.extn = None;
        s.buf = None;
    });
    if let Some(extn) = framework::concrete_slot::role_of::<dyn VertexBufferExtension, _>(driver) {
        STATE.with(|s| s.borrow_mut().extn = Some(extn.clone()));
        let name = extn.gen_buffer(BUFFER_KIND);
        STATE.with(|s| s.borrow_mut().name = name);
        if extn.buffer_kind(name) == BUFFER_KIND {
            let (cx, cz) = drawn_terrain_cell_counts();
            let cap = extn.capacity(name);
            let done = STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.cell_count_x = cx;
                s.vertex_count_x = cx.wrapping_add(1);
                s.cell_count_z = cz;
                s.num_triangle_indices_per_row = (cx << 1).wrapping_mul(3);
                s.capacity = cap;
                if cap < (s.vertex_count_x << 1).cast_unsigned() {
                    return false;
                }
                let rows = (cap / s.vertex_count_x.cast_unsigned()).cast_signed();
                let rows = if rows > cz { cz } else { rows };
                let need = (rows.wrapping_mul(cx) << 1).wrapping_mul(3);
                if need > s.vert_buf_tri_indices.len().trunc::<i32>() {
                    s.vert_buf_tri_indices.resize(need.wrap::<usize>(), 0);
                }
                true
            });
            if done {
                return true;
            }
        }
        STATE.with(|s| s.borrow_mut().extn = None);
    }
    STATE.with(|s| s.borrow_mut().extn = None);
    false
}

/// The cell counts (X, Z) of the terrain being drawn: the active city's, or the render-only terrain's whose geometry
/// a [`crate::terrain_view3_d::TerrainGeometryScope`] installed.
fn drawn_terrain_cell_counts() -> (i32, i32) {
    if crate::terrain_view3_d::TerrainGeometryScope::is_open() {
        return crate::terrain_view3_d::with_view_statics(|s| {
            (s.geom.size.cell_count_x.cast_signed(), s.geom.size.cell_count_z.cast_signed())
        });
    }
    let terrain = ctx().terrain();
    (terrain.cell_count_x(), terrain.cell_count_z())
}

pub fn release_vertex_buffer_extension() {
    STATE.with(|s| s.borrow_mut().extn = None);
}

pub fn set_index_buffer(indices: Rc<[u16]>, whole_city: bool) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.index_buffer = indices;
        s.index_buffer_is_for_whole_city = whole_city;
    });
}

/// Static initialiser: sets up the header's colour and percentage constants and leaves the triangle index list empty.
pub fn global_init() {
    STATE.with(|s| s.borrow_mut().vert_buf_tri_indices = Vec::new());
}

#[cfg(test)]
mod tests_vertex_buffer_iid {
    //! Asks the driver for the vertex buffer extension with IID `0x09cd86f9`.
    //! The previous value, 0x09cd8df9, was a typo: no driver answered it, so the terrain never took the vertex buffer path.
    use super::*;

    use framework::object::RoleLookup as _;

    #[test]
    fn iid_is_the_drivers_vertex_buffer_extension() {
        assert_eq!(IID_VERTEX_BUFFER_EXTENSION, 0x09cd_86f9);
        assert_eq!(IID_VERTEX_BUFFER_EXTENSION, 164_464_377);
        assert_ne!(IID_VERTEX_BUFFER_EXTENSION, 0x09cd_8df9, "the old typo");
        // The driver's the interface lookup case for the primitive manager's extension.
        assert_eq!(IID_VERTEX_BUFFER_EXTENSION, graphic::wgpu_driver::iid::VERTEX_BUFFER_EXTENSION);
    }

    struct Ext;
    impl Object for Ext {
        framework::interfaces! { Ext { dyn VertexBufferExtension } }
    }
    impl VertexBufferExtension for Ext {
        fn gen_buffer(&self, _: i32) -> i32 {
            7
        }
        fn buffer_kind(&self, _: i32) -> i32 {
            BUFFER_KIND
        }
        fn capacity(&self, _: i32) -> u32 {
            0
        }
        fn lock(&self, _: i32, _: i32, _: i32) -> bool {
            false
        }
        fn unlock(&self, _: i32, _: &[u8]) {}
        fn draw_indexed(&self, _: i32, _: i32, _: i32, _: &[u16], _: i32, _: i32) {}
    }

    /// A driver whose interface answers the extension for one IID only, and logs the IIDs
    /// it is asked.
    struct Driver {
        answers: u32,
        asked: RefCell<Vec<u32>>,
    }
    impl Object for Driver {
        fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
            self.asked.borrow_mut().push(iid);
            (iid == self.answers).then(|| Rc::new(Ext) as framework::DynObj)
        }
    }

    /// The typed query asks the driver for 0x09cd86f9 and gets the extension from a driver that
    /// answers it; a driver answering only the old typo gives nothing.
    #[test]
    fn typed_query_asks_the_driver_for_0x09cd86f9() {
        let real = Rc::new(Driver { answers: 0x09cd_86f9, asked: RefCell::default() });
        let ext = real.role::<dyn VertexBufferExtension>().expect("the driver's extension");
        assert_eq!(ext.gen_buffer(BUFFER_KIND), 7);
        assert_eq!(*real.asked.borrow(), [0x09cd_86f9]);

        let typo = Rc::new(Driver { answers: 0x09cd_8df9, asked: RefCell::default() });
        assert!(typo.role::<dyn VertexBufferExtension>().is_none());
        assert_eq!(*typo.asked.borrow(), [0x09cd_86f9]);
    }
}
