//! The 3D model resource (type `0x5AD0E817`, a `3DMD` chunk file) and its factory.
//! `ResModelFactory::serial_read` reads the chunks in a fixed order and fails on the first wrong tag or short read:
//! - `3DMD` tag + size, `HEAD` tag + size, `u16 major`, `u16 minor`; accepted when `major == 0` or `major == 1 && minor <= 5`.
//! - `VERT` tag, size, group count; per group `u16` (ignored), `u16` vertex count, then the format: for 1.0-1.3 a `u16` format and a `u16` stride, otherwise a `u32` format with the stride from the standard vertex-format stride; then `count·stride` bytes. The bounding box comes from the first three floats of every vertex.
//! - `INDX` tag, size, group count; per group `u16` (ignored), `u16` element size, `u16` count, then `count` 16-bit indices when the element size is 2. Any other element size leaves the group empty *without consuming its data*; a count of 0 also leaves it empty.
//! - `PRIM` tag, size, group count; per group a `u16` count of 12-byte primitives.
//! - `MATS` tag, size, material count; per material `u32 flags`, four `u8`, `u16`, `u32`, two `u8` (the second is the layer count), then per layer `u32` texture ID, two `u8`, (1.5+) two more `u8`, two `u16`, `u8` name length and the name.
//! - `ANIM` tag, size, `u16 frames`, `u16 rate`, `u16` (low byte kept), `u32` (low byte kept), `f32`, `u16 meshes`; per mesh `u8` name length, `u8 flags`, the name and `frames` entries of four `i16` (vertex, index, primitive, material group). A mesh with any index out of range (negative included) is dropped and the read goes on.
//! - `PROP` (1.1+): tag, size, count; per property two `i16` and two names, then the array is sorted on the second word as `i16`.
//! - `REGP` (1.2+): tag, size, count; per entry a name (lower-cased), a `u16` count and `count` transforms of seven floats, appended to the map entry of that name.
//!   Names are read into one 256-byte buffer kept for the whole call. It is never NUL-terminated after a read, so a name is the bytes read followed by whatever the buffer held after them (the previous, longer name) up to a NUL. The buffer starts zeroed on each call, where the original starts with stack garbage; a comparison harness zeroes the stack before each call so both start equal.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use persist::SerialRecord;
use persist::dbpf::TGI;

use crate::libcxx_sort::libcxx_sort;
use crate::material::{Material, ResMaterial, ResMaterialLayer, create_material};
use crate::texture_binding::{
    DEFAULT_RES_GROUP, FALLBACK_TEXTURE_ID, TYPE_FSH, TextureBindingFactory, TextureBindingFactoryInterface,
};
use framework::cast::*;

/// Resource `TypeID` of 3D models.
pub const TYPE_S3D: u32 = 0x5AD0_E817;
/// `ResModelInterface`.
pub const IID_IS3D_RES_MODEL: u32 = 0x9AD0_E7E3;
/// `PersistResourceInterface`.
pub const IID_IGZPERSIST_RESOURCE: u32 = 0x456B_8F1D;
/// `COM_ResModelFactoryCLSID` (registered by `COMDirector`).
pub const CLSID_RES_MODEL_FACTORY: u32 = 0xFAD0_F0B6;

// `ModelData` and the arrays it holds live in av_iface (`ResModelInterface::GetModelFrame`
// takes it by type); re-exported here.
pub use av_iface::s3dlib::model_data::{
    BoundingBox, IndexArray, ModelData, ModelMesh, PrimitiveArray, PrimitiveData, VertexArray,
};

/// `maxss b, a` as the loaders use it: `a > b ? a : b` (the second operand wins on NaN).
#[inline]
pub(crate) fn maxss(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

/// `minss b, a`: `a < b ? a : b`.
#[inline]
pub(crate) fn minss(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

/// One frame of a mesh: the groups it draws (`ResMesh` table, 8 bytes per frame).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameEntry {
    pub vertex: i16,
    pub index: i16,
    pub prim: i16,
    pub material: i16,
}

/// A mesh record: its flags, a name held as a string, and its frame table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResMesh {
    pub flags: u8,
    pub name: Vec<u8>,
    pub frames: Vec<FrameEntry>,
}

/// The ANIM header of a model (`AnimInfo`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimInfo {
    /// The frame count.
    pub num_frames: u16,
    /// Frame rate; the animated instance scales it by `0.001` for its auto frame rate.
    pub frame_rate: u16,
    /// The low byte of a `u16` (animation mode; 3 before the read).
    pub anim_mode: u8,
    /// The low byte of a `u32`.
    pub flags: u8,
    /// `f32`.
    pub displacement: f32,
    /// The mesh count, rewritten after the read with the meshes kept.
    pub num_meshes: u16,
}

impl Default for AnimInfo {
    /// Zeroed, except `anim_mode`, which starts at 3.
    fn default() -> Self {
        Self { num_frames: 0, frame_rate: 0, anim_mode: 3, flags: 0, displacement: 0.0, num_meshes: 0 }
    }
}

/// A property record: two words and two strings. The format notes call the words mesh and
/// frame; the sort key is `w2`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResProp {
    pub w0: u16,
    pub w2: u16,
    pub name: Vec<u8>,
    pub value: Vec<u8>,
}

/// Seven floats (28 bytes) for one registration-point transform.
pub type RegTransform = [f32; 7];

/// Releases the vertex, index and primitive arrays, then the materials from the back, each material releasing its two texture bindings (layer 1, then layer 0). Also frees the props, the meshes' frame tables and names, and the registration-point map.
/// Fields drop in declaration order; the order of the frees is not observable (a binding is freed with its last reference either way).
#[derive(Debug)]
pub struct ResModel {
    /// The resource's identifier; `get_model_frame` uses its group for the texture keys.
    pub key: TGI,
    pub vertex_arrays: Vec<Arc<VertexArray>>,
    /// (`None` = null entry)
    pub index_arrays: Vec<Option<Arc<IndexArray>>>,
    pub prim_arrays: Vec<Arc<PrimitiveArray>>,
    /// The texture bindings are filled in lazily by `get_model_frame`.
    pub materials: RefCell<Vec<Material>>,
    pub anim: AnimInfo,
    pub props: Vec<ResProp>,
    /// A map from strings to lists of transforms (keys compare as bytes).
    pub reg_points: BTreeMap<Vec<u8>, Vec<RegTransform>>,
    pub meshes: Vec<ResMesh>,
}

/// The record reader of one `serial_read` call: it reads the record's u8, u8 slices, u16, i16, u32, f32 and raw-void fields, and holds the 256-byte name buffer.
/// A failed read leaves the destination unchanged and consumes nothing.
struct Reader<'a> {
    rec: &'a mut SerialRecord,
    name: [u8; 256],
}

impl Reader<'_> {
    fn u8(&mut self, v: &mut u8) -> bool {
        self.rec.get_u8().map(|x| *v = x).is_ok()
    }
    fn u16(&mut self, v: &mut u16) -> bool {
        self.rec.get_u16().map(|x| *v = x).is_ok()
    }
    fn u32(&mut self, v: &mut u32) -> bool {
        self.rec.get_u32().map(|x| *v = x).is_ok()
    }
    fn f32(&mut self, v: &mut f32) -> bool {
        self.rec.get_u32().map(|x| *v = f32::from_bits(x)).is_ok()
    }
    fn bytes(&mut self, dst: &mut [u8]) -> bool {
        match self.rec.get_bytes(dst.len()) {
            Ok(b) => {
                dst.copy_from_slice(&b);
                true
            }
            Err(_) => false,
        }
    }
    /// Whether `count` items of at least `size` bytes each can still be in the record. Checked before allocating for a count taken from the file.
    fn fits(&self, count: usize, size: usize) -> bool {
        count.checked_mul(size).is_some_and(|n| n <= self.rec.remaining())
    }
    fn tag(&mut self, v: &mut [u8; 4]) -> bool {
        self.bytes(v)
    }
    /// `GetFieldUint8(buf, len)` into the name buffer.
    fn name(&mut self, len: u8) -> bool {
        match self.rec.get_bytes(len as usize) {
            Ok(b) => {
                self.name[..b.len()].copy_from_slice(&b);
                true
            }
            Err(_) => false,
        }
    }
    /// The bytes of the buffer up to its first NUL.
    fn cstr(&self) -> Vec<u8> {
        let n = self.name.iter().position(|&c| c == 0).unwrap_or(self.name.len());
        self.name[..n].to_vec()
    }
}

/// Lower-cases the string: ASCII bytes below 0x7F are lowered bytewise; if any byte is 0x7F
/// or above, the whole string is lower-cased as Unicode text.
/// Unlike the original game, the Unicode path is approximated with Rust's Unicode lowercase
/// of the UTF-8 text (the game data has ASCII names only).
fn make_lower(s: &mut Vec<u8>) {
    for i in 0..s.len() {
        if s[i] >= 0x7F {
            let lower = String::from_utf8_lossy(s).to_lowercase().into_bytes();
            *s = lower;
            return;
        }
        s[i] = s[i].to_ascii_lowercase();
    }
}

impl ResModel {
    /// An empty model (no arrays, no reg points) with `key`: the state the readers start from
    /// (public for the tests of the crates that read a model's parts).
    pub fn empty(key: TGI) -> Self {
        ResModel {
            key,
            vertex_arrays: Vec::new(),
            index_arrays: Vec::new(),
            prim_arrays: Vec::new(),
            materials: RefCell::new(Vec::new()),
            anim: AnimInfo::default(),
            props: Vec::new(),
            reg_points: BTreeMap::new(),
            meshes: Vec::new(),
        }
    }

    /// Returns `None` when the key's type is not `TYPE_S3D` or the data does not parse.
    pub fn read(key: TGI, bytes: &[u8]) -> Option<ResModel> {
        let mut rec = SerialRecord::from_data(bytes.to_vec());
        Self::serial_read(key, &mut rec)
    }

    pub fn serial_read(key: TGI, rec: &mut SerialRecord) -> Option<ResModel> {
        if key.type_id != TYPE_S3D {
            return None;
        }
        let mut m = ResModel::empty(key);
        let mut r = Reader { rec, name: [0; 256] };
        let mut tag = [0u8; 4];
        let mut size = 0u32;
        let mut count = 0u32;
        // Reads the `3DMD` file tag and the `HEAD` chunk header.
        if !(r.tag(&mut tag) && &tag == b"3DMD" && r.u32(&mut size) && r.tag(&mut tag) && &tag == b"HEAD") {
            return None;
        }
        if !r.u32(&mut size) {
            return None;
        }
        let (mut major, mut minor) = (0u16, 0u16);
        let ok = r.u16(&mut major) && r.u16(&mut minor);
        if !(major == 0 || (major == 1 && minor <= 5)) || !ok {
            return None;
        }
        // Reads the `VERT` chunk header and group count.
        if !(r.tag(&mut tag) && &tag == b"VERT" && r.u32(&mut size) && r.u32(&mut count)) {
            return None;
        }
        let old_header = major == 1 && minor < 4;
        let mut vok = true;
        let mut g = 0;
        while g < count {
            let mut va = VertexArray { format: 2, stride: 20, count: 0, data: Vec::new(), bbox: BoundingBox::EMPTY };
            let mut ignored = 0u16;
            let mut n = 0u16;
            let mut ok = r.u16(&mut ignored) && r.u16(&mut n);
            if old_header {
                // The u16 format and stride, each left 0 when not read.
                let mut fmt = 0u16;
                let mut stride = 0u16;
                if ok {
                    ok = r.u16(&mut fmt) && r.u16(&mut stride);
                }
                va.format = u32::from(fmt);
                va.stride = stride;
            } else {
                let mut fmt = 0u32;
                if ok {
                    ok = r.u32(&mut fmt);
                }
                va.format = fmt;
                va.stride = graphic::simgl_help::vertex_format::standard_vf_stride(fmt).trunc::<u16>();
            }
            va.count = n;
            if !r.fits(usize::from(n), usize::from(va.stride)) {
                return None;
            }
            va.data = vec![0; va.stride as usize * n as usize];
            vok = ok && r.bytes(&mut va.data);
            va.bbox = vertex_box(&va);
            m.vertex_arrays.push(Arc::new(va));
            g += 1;
            if !vok {
                break;
            }
        }
        if count != 0 && !vok {
            return None;
        }
        // Reads the `INDX` chunk header and group count.
        if !(r.tag(&mut tag) && &tag == b"INDX" && r.u32(&mut size) && r.u32(&mut count)) {
            return None;
        }
        // A group is at least its three u16 header words.
        if !r.fits(count as usize, 6) {
            return None;
        }
        m.index_arrays = vec![None; count as usize];
        if count != 0 {
            let mut i = 1u32;
            loop {
                let mut ignored = 0u16;
                let mut elem = 0u16;
                let mut n = 0u16;
                let mut ok = r.u16(&mut ignored);
                if ok {
                    ok = r.u16(&mut elem) && r.u16(&mut n);
                }
                if ok && elem == 2 && n != 0 {
                    let mut bytes = vec![0u8; n as usize * 2];
                    ok = r.bytes(&mut bytes);
                    let indices = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                    m.index_arrays[(i - 1) as usize] = Some(Arc::new(IndexArray { indices }));
                } else if ok && elem == 2 {
                    m.index_arrays[(i - 1) as usize] = None;
                }
                if !ok {
                    return None;
                }
                if i >= count {
                    break;
                }
                i += 1;
            }
        }
        // Reads the `PRIM` chunk header and group count.
        if !(r.tag(&mut tag) && &tag == b"PRIM" && r.u32(&mut size) && r.u32(&mut count)) {
            return None;
        }
        for _ in 0..count {
            let mut n = 0u16;
            if !r.u16(&mut n) {
                return None;
            }
            let mut bytes = vec![0u8; n as usize * 12];
            let ok = n == 0 || r.bytes(&mut bytes);
            let w = |k: usize| u32::from_le_bytes(bytes[k..k + 4].try_into().unwrap());
            let prims = (0..n as usize)
                .map(|p| PrimitiveData { prim_type: w(12 * p), first: w(12 * p + 4), count: w(12 * p + 8) })
                .collect();
            m.prim_arrays.push(Arc::new(PrimitiveArray { prims }));
            if !ok {
                return None;
            }
        }
        // Reads the `MATS` chunk header and material count.
        if !(r.tag(&mut tag) && &tag == b"MATS" && r.u32(&mut size) && r.u32(&mut count)) {
            return None;
        }
        if count != 0 {
            // The record local lives across materials: the layer slots are not reset
            // between materials (only their names), so a material with fewer layers
            // keeps the previous material's second slot. CreateMaterial reads only
            // `layer_count` slots, so that residue never reaches a material.
            let mut res = ResMaterial::default();
            let mut ok;
            let mut index = 0u32;
            let mats = m.materials.get_mut();
            loop {
                ok = r.u32(&mut res.flags)
                    && r.u8(&mut res.b4)
                    && r.u8(&mut res.b5)
                    && r.u8(&mut res.b6)
                    && r.u8(&mut res.b7)
                    && r.u16(&mut res.w8)
                    && r.u32(&mut res.dw_c);
                let mut n = 0u8;
                if ok {
                    // Both u8 values go into the same byte; the second one is the layer count.
                    ok = r.u8(&mut n) && r.u8(&mut n);
                }
                let mut last_id_nonzero = false;
                res.layer_count = u32::from(n);
                // Unlike the original game, the extra layers do not run past the record local and
                // overwrite other locals of SerialRead; CreateMaterial does not write past the
                // material. The port reads the extra layers into a scratch slot so the stream stays
                // in step.
                let mut scratch = ResMaterialLayer::default();
                for l in 0..n as usize {
                    let slot: &mut ResMaterialLayer = if l < 2 { &mut res.layers[l] } else { &mut scratch };
                    let mut lok = false;
                    if ok {
                        let read = r.u32(&mut slot.texture_id);
                        last_id_nonzero = slot.texture_id != 0;
                        lok = read && r.u8(&mut slot.bytes[0]) && r.u8(&mut slot.bytes[1]);
                    } else {
                        last_id_nonzero = slot.texture_id != 0;
                    }
                    if major > 1 || (major == 1 && minor >= 5) {
                        lok = lok && r.u8(&mut slot.bytes[2]) && r.u8(&mut slot.bytes[3]);
                    } else {
                        slot.bytes[2] = 0;
                        slot.bytes[3] = 0;
                    }
                    let mut len = 0u8;
                    ok = lok && r.u16(&mut slot.w30) && r.u16(&mut slot.w32) && r.u8(&mut len) && r.name(len);
                    // FromChar into the slot's EngineString: the name is not used by CreateMaterial.
                }
                if !last_id_nonzero {
                    res.layer_count = 0;
                }
                mats.push(create_material(&res));
                index += 1;
                if !(ok && index < count) {
                    break;
                }
            }
            if !ok {
                return None;
            }
        }
        // Reads the `ANIM` chunk header.
        if !(r.tag(&mut tag) && &tag == b"ANIM" && r.u32(&mut size)) {
            return None;
        }
        let mut w = 0u16;
        let mut dw = 0u32;
        if !(r.u16(&mut m.anim.num_frames) && r.u16(&mut m.anim.frame_rate)) {
            return None;
        }
        let ok = r.u16(&mut w);
        m.anim.anim_mode = w.trunc::<u8>();
        if !ok {
            return None;
        }
        let ok = r.u32(&mut dw);
        m.anim.flags = dw.trunc::<u8>();
        if !ok || !r.f32(&mut m.anim.displacement) || !r.u16(&mut m.anim.num_meshes) {
            return None;
        }
        let frames = m.anim.num_frames as usize;
        let mut mi = 0u32;
        while mi < u32::from(m.anim.num_meshes) {
            let mut len = 0u8;
            let mut flags = 0u8;
            let ok = r.u8(&mut len) && r.u8(&mut flags) && r.name(len);
            let name = r.cstr();
            if !ok {
                return None;
            }
            let mut bytes = vec![0xFFu8; frames * 8];
            if !r.bytes(&mut bytes) {
                return None;
            }
            let h = |k: usize| i16::from_le_bytes([bytes[k], bytes[k + 1]]);
            let table: Vec<FrameEntry> = (0..frames)
                .map(|f| FrameEntry {
                    vertex: h(8 * f),
                    index: h(8 * f + 2),
                    prim: h(8 * f + 4),
                    material: h(8 * f + 6),
                })
                .collect();
            let (nv, ni, np, nm) = (
                m.vertex_arrays.len().trunc::<i32>(),
                m.index_arrays.len().trunc::<i32>(),
                m.prim_arrays.len().trunc::<i32>(),
                m.materials.get_mut().len().trunc::<i32>(),
            );
            // Every index must be in [0, n), the material included, since there is no 'no material' value.
            let valid = table.iter().all(|e| {
                (0..nv).contains(&i32::from(e.vertex))
                    && (0..ni).contains(&i32::from(e.index))
                    && (0..np).contains(&i32::from(e.prim))
                    && (0..nm).contains(&i32::from(e.material))
            });
            if valid {
                m.meshes.push(ResMesh { flags, name, frames: table });
            }
            mi += 1;
        }
        m.anim.num_meshes = m.meshes.len().trunc::<u16>();
        if !m.draws_in_bounds() {
            return None;
        }
        // Reads the `PROP` chunk (format 1.1 and later).
        let mut ok = true;
        if major > 1 || (major == 1 && minor != 0) {
            ok = false;
            if r.tag(&mut tag) && &tag == b"PROP" && r.u32(&mut size) {
                ok = r.u32(&mut count);
                // A property is at least two u16 words and two name lengths.
                if count != 0 && ok {
                    if !r.fits(count as usize, 6) {
                        return None;
                    }
                    m.props = vec![ResProp::default(); count as usize];
                    let mut i = 0usize;
                    loop {
                        let mut a = 0u16;
                        let mut b = 0u16;
                        let ra = r.u16(&mut a);
                        m.props[i].w0 = a;
                        if !ra {
                            return None;
                        }
                        let rb = r.u16(&mut b);
                        m.props[i].w2 = b;
                        if !rb {
                            return None;
                        }
                        let mut len = 0u8;
                        ok = r.u8(&mut len) && r.name(len);
                        m.props[i].name = r.cstr();
                        ok = ok && r.u8(&mut len) && r.name(len);
                        m.props[i].value = r.cstr();
                        i += 1;
                        if !(i < count as usize && ok) {
                            break;
                        }
                    }
                    // Props are sorted by their second word, read as a signed `i16`.
                    libcxx_sort(&mut m.props, |x, y| (x.w2.cast_signed()) < (y.w2.cast_signed()));
                }
            }
        }
        // Reads the `REGP` chunk (format 1.2 and later).
        if major > 1 || (major == 1 && minor >= 2) {
            if !(ok && r.tag(&mut tag) && &tag == b"REGP" && r.u32(&mut size) && r.u32(&mut count)) {
                return None;
            }
            let mut i = 0u32;
            while i < count {
                let mut len = 0u8;
                let rok = r.u8(&mut len) && r.name(len);
                let mut name = r.cstr();
                make_lower(&mut name);
                let mut n = 0u16;
                ok = rok && r.u16(&mut n);
                let list = m.reg_points.entry(name).or_default();
                // Every transform is appended, whether read or not. A failed read stops further reads but not the appends, so unread transforms are all zeros.
                let mut t: RegTransform = [0.0; 7];
                for _ in 0..n {
                    if ok {
                        ok = t.iter_mut().all(|v| r.f32(v));
                    }
                    list.push(t);
                }
                i += 1;
                if !ok {
                    break;
                }
            }
        }
        ok.then_some(m)
    }

    /// Whether every primitive drawn by a kept mesh frame is readable: `first + count` does not overflow and, with an index array, stays inside it and covers only indices below the vertex count.
    fn draws_in_bounds(&self) -> bool {
        let mut seen = HashSet::new();
        self.meshes.iter().flat_map(|mesh| &mesh.frames).all(|e| {
            if !seen.insert((e.vertex, e.index, e.prim)) {
                return true;
            }
            let vertices = usize::from(self.vertex_arrays[e.vertex.wrap::<usize>()].count);
            let indices = self.index_arrays[e.index.wrap::<usize>()].as_deref();
            self.prim_arrays[e.prim.wrap::<usize>()].prims.iter().all(|p| {
                let first = p.first as usize;
                let Some(end) = first.checked_add(p.count as usize) else { return false };
                if p.count == 0 {
                    return true;
                }
                // Without an index array the draw itself skips a span past the vertices.
                indices.is_none_or(|ia| {
                    ia.indices.get(first..end).is_some_and(|s| s.iter().all(|&i| usize::from(i) < vertices))
                })
            })
        })
    }

    /// Answers the model interface (`0x9AD0E7E3`) with this, and the persist-resource interface (`0x456B8F1D`) with the base at offset 8; both add a reference, so the caller clones the `Rc`.
    /// Any other IID, even 1 (the base unknown interface), returns false: it does not fall back to the base's query.
    pub fn query_interface(&self, iid: u32) -> bool {
        iid == IID_IS3D_RES_MODEL || iid == IID_IGZPERSIST_RESOURCE
    }

    /// Creates a new mesh-and-material (with a reference) whose model data gets the frame through `get_model_frame`.
    /// On failure it is dropped and the out pointer is left untouched (`None`); otherwise it is handed out with that reference.
    pub fn get_mesh_and_material(
        &self,
        frame: u32,
        factory: &dyn TextureBindingFactoryInterface,
    ) -> Option<std::rc::Rc<crate::model::MeshAndMaterial>> {
        let mut mm = crate::model::MeshAndMaterial::new();
        mm.add_ref();
        if !self.get_model_frame(frame, &mut mm.data, factory) {
            mm.release();
            return None;
        }
        Some(std::rc::Rc::new(mm))
    }

    pub fn anim_info(&self) -> &AnimInfo {
        &self.anim
    }

    /// The union of the vertex-group boxes that every mesh uses in every frame; empty groups are skipped.
    pub fn model_bounds(&self) -> BoundingBox {
        let mut b = BoundingBox::EMPTY;
        for f in 0..self.anim.num_frames as usize {
            for mesh in &self.meshes {
                let va = &self.vertex_arrays[mesh.frames[f].vertex.wrap::<usize>()].bbox;
                if va.min[0] > va.max[0] {
                    continue;
                }
                if b.min[0] > b.max[0] {
                    b = *va;
                } else {
                    for k in 0..3 {
                        b.max[k] = maxss(b.max[k], va.max[k]);
                        b.min[k] = minss(b.min[k], va.min[k]);
                    }
                }
            }
        }
        b
    }

    /// Binds the material textures the frame needs on first use, through the texture-binding service (`0x1AC0E11A`): first by instance ID (group `0x1ABE787D`), then with the model's group, and finally the fallback texture `0x07F94200` (133775872). After that the layer's texture ID is cleared so the lookups are not repeated.
    /// Then copies the meshes and the materials.
    pub fn get_model_frame(
        &self,
        frame: u32,
        out: &mut ModelData,
        factory: &dyn TextureBindingFactoryInterface,
    ) -> bool {
        if frame >= u32::from(self.anim.num_frames) {
            return false;
        }
        let n = self.anim.num_meshes as usize;
        if out.meshes.len() != n {
            out.meshes.resize_with(n, ModelMesh::default);
            out.materials.resize_with(n, Material::default);
        }
        let mut mats = self.materials.borrow_mut();
        for (i, mesh) in self.meshes.iter().enumerate().take(n) {
            let e = mesh.frames[frame as usize];
            if e.material < 0 {
                out.materials[i].valid = 0;
            } else {
                let mat = &mut mats[e.material.wrap::<usize>()];
                for l in 0..(mat.layer_count as usize).min(2) {
                    let layer = &mut mat.layers[l];
                    if layer.binding.is_some() || layer.texture_id == 0 {
                        continue;
                    }
                    layer.binding = factory.get_binding_id(layer.texture_id);
                    if layer.binding.is_none() {
                        let key = TGI { type_id: TYPE_FSH, group_id: self.key.group_id, instance_id: layer.texture_id };
                        layer.binding = factory.get_binding_key(&key);
                        if layer.binding.is_none() {
                            layer.binding = factory.get_binding_id(FALLBACK_TEXTURE_ID);
                            layer.texture_id = 0;
                        }
                    }
                }
                let src = &mats[e.material.wrap::<usize>()];
                let dst = &mut out.materials[i];
                // memcpy of the 12-byte header, then per layer the ID, the binding and 12 more
                // bytes.
                dst.valid = src.valid;
                dst.flags = src.flags;
                dst.b6 = src.b6;
                dst.b7 = src.b7;
                dst.b8 = src.b8;
                dst.b9 = src.b9;
                dst.ba = src.ba;
                dst.layer_count = src.layer_count;
                for l in 0..2 {
                    dst.layers[l].texture_id = src.layers[l].texture_id;
                    dst.layers[l].binding = src.layers[l].binding.clone();
                    dst.layers[l].bytes = src.layers[l].bytes;
                    dst.layers[l].b14 = src.layers[l].b14;
                    dst.layers[l].b15 = src.layers[l].b15;
                    dst.layers[l].b16 = src.layers[l].b16;
                    dst.layers[l].scale = src.layers[l].scale;
                }
            }
            out.meshes[i] = ModelMesh {
                vertices: Some(self.vertex_arrays[e.vertex.wrap::<usize>()].clone()),
                indices: self.index_arrays[e.index.wrap::<usize>()].clone(),
                prims: Some(self.prim_arrays[e.prim.wrap::<usize>()].clone()),
            };
        }
        true
    }

    /// Warms into `factory`'s free pool the FSH textures the first [`Self::get_model_frame`] would bind for this model, in its lookup order: the texture id in the factory's constant group, then in the model's group, then the fallback `0x07F94200`. Only the layers of the materials the meshes' frames use and that have no binding yet. Nothing of the model changes (no layer gets a binding, no texture id is cleared), so the later `get_model_frame` makes exactly its own calls and finds each texture parked in the key map ([`TextureBindingFactory::port_prewarm_key`]).
    /// `seen` holds the `(texture id, model group)` pairs already warmed (the caller clears it when the pool may have dropped them); `more` is asked before each texture and ends the pass when it says no (the caller's time slice), leaving the rest for a later pass. With the factory's free pool off (the deterministic mode) nothing is loaded. Returns the textures resident after the pass that were not in `seen`.
    pub fn port_prewarm_textures(
        &self,
        factory: &TextureBindingFactory,
        seen: &mut HashSet<(u32, u32)>,
        more: &mut dyn FnMut() -> bool,
    ) -> u32 {
        let group = self.key.group_id;
        let ids: Vec<u32> = {
            let mats = self.materials.borrow();
            let mut used = vec![false; mats.len()];
            for mesh in self.meshes.iter().take(self.anim.num_meshes as usize) {
                for e in &mesh.frames {
                    if let Some(u) = usize::try_from(e.material).ok().and_then(|m| used.get_mut(m)) {
                        *u = true;
                    }
                }
            }
            let mut ids = Vec::new();
            for (mat, _) in mats.iter().zip(&used).filter(|&(_, &u)| u) {
                for layer in mat.layers.iter().take((mat.layer_count as usize).min(2)) {
                    if layer.binding.is_none() && layer.texture_id != 0 && !ids.contains(&layer.texture_id) {
                        ids.push(layer.texture_id);
                    }
                }
            }
            ids
        };
        let mut n = 0;
        for id in ids {
            if seen.contains(&(id, group)) {
                continue;
            }
            if !more() {
                break;
            }
            let fsh = |group_id, instance_id| TGI { type_id: TYPE_FSH, group_id, instance_id };
            let Some(mut hit) = factory.port_prewarm_key(&fsh(DEFAULT_RES_GROUP, id)) else { return n };
            if !hit {
                hit = factory.port_prewarm_key(&fsh(group, id)) == Some(true);
            }
            if !hit && seen.insert((FALLBACK_TEXTURE_ID, DEFAULT_RES_GROUP)) {
                hit = factory.port_prewarm_key(&fsh(DEFAULT_RES_GROUP, FALLBACK_TEXTURE_ID)) == Some(true);
            }
            seen.insert((id, group));
            n += u32::from(hit);
        }
        n
    }
}

/// The box computed for a vertex group while reading: the first vertex is copied bit for bit,
/// then the minimum and maximum are taken per coordinate.
/// Unlike the original game, a count of 0 gives the empty box rather than a crash on the null data;
/// with a stride below 12 the missing bytes are read as zeros rather than past the group.
/// The game data has none of these.
fn vertex_box(va: &VertexArray) -> BoundingBox {
    let mut b = BoundingBox::EMPTY;
    if va.count == 0 {
        return b;
    }
    let stride = va.stride as usize;
    let at = |i: usize, k: usize| -> f32 {
        let o = i * stride + 4 * k;
        va.data.get(o..o + 4).map_or(0.0, |s| f32::from_le_bytes(s.try_into().unwrap()))
    };
    // b.min.x (1.0) > b.max.x (0.0) always holds for the seed: take vertex 0.
    for k in 0..3 {
        b.min[k] = at(0, k);
        b.max[k] = at(0, k);
    }
    for i in 1..va.count as usize {
        for k in 0..3 {
            let v = at(i, k);
            b.max[k] = maxss(b.max[k], v);
            b.min[k] = minss(b.min[k], v);
        }
    }
    b
}

/// The model's factory: a persist-resource factory (reference count and lock) with no state of its own, class ID `0xFAD0F0B6`.
/// Creating an instance and reading are the model's ([`ResModel::serial_read`]).
#[derive(Debug, Default)]
pub struct ResModelFactory;

impl ResModelFactory {
    /// Models are never written; always returns false.
    pub fn serial_write(&self, _res: &ResModel) -> bool {
        false
    }
}

impl Drop for ResModelFactory {
    /// Only the base factory's cleanup runs (it releases its critical section); nothing to do here.
    fn drop(&mut self) {}
}

#[cfg(test)]
mod tests_bounds {
    use super::*;

    /// A version 1.0 model: one vertex group of 3, one index group, one primitive, one material and one mesh frame using them.
    struct Model {
        minor: u16,
        vertex_count: u16,
        index_groups: u32,
        indices: [u16; 3],
        first: u32,
        count: u32,
        prop_count: u32,
    }

    const OK: Model =
        Model { minor: 0, vertex_count: 3, index_groups: 1, indices: [0, 1, 2], first: 0, count: 3, prop_count: 0 };

    fn read(m: &Model) -> Option<ResModel> {
        let mut b = Vec::new();
        let u16s = |b: &mut Vec<u8>, v: &[u16]| v.iter().for_each(|x| b.extend_from_slice(&x.to_le_bytes()));
        let u32s = |b: &mut Vec<u8>, v: &[u32]| v.iter().for_each(|x| b.extend_from_slice(&x.to_le_bytes()));
        let chunk = |b: &mut Vec<u8>, tag: &[u8; 4]| {
            b.extend_from_slice(tag);
            b.extend_from_slice(&0u32.to_le_bytes());
        };
        chunk(&mut b, b"3DMD");
        chunk(&mut b, b"HEAD");
        u16s(&mut b, &[1, m.minor]);
        chunk(&mut b, b"VERT");
        u32s(&mut b, &[1]);
        u16s(&mut b, &[0, m.vertex_count, 2, 20]);
        b.extend_from_slice(&[0; 60]);
        chunk(&mut b, b"INDX");
        u32s(&mut b, &[m.index_groups]);
        u16s(&mut b, &[0, 2, 3]);
        u16s(&mut b, &m.indices);
        chunk(&mut b, b"PRIM");
        u32s(&mut b, &[1]);
        u16s(&mut b, &[1]);
        u32s(&mut b, &[0, m.first, m.count]);
        chunk(&mut b, b"MATS");
        u32s(&mut b, &[1]);
        b.extend_from_slice(&[0; 16]);
        chunk(&mut b, b"ANIM");
        u16s(&mut b, &[1, 0, 0]);
        u32s(&mut b, &[0, 0]);
        u16s(&mut b, &[1]);
        b.extend_from_slice(&[0; 10]);
        if m.minor >= 1 {
            chunk(&mut b, b"PROP");
            u32s(&mut b, &[m.prop_count]);
        }
        ResModel::read(TGI { type_id: TYPE_S3D, group_id: 1, instance_id: 2 }, &b)
    }

    #[test]
    fn well_formed_model_is_read() {
        assert_eq!(read(&OK).expect("a model").meshes.len(), 1);
        assert!(read(&Model { minor: 1, ..OK }).is_some());
    }

    #[test]
    fn prim_past_vertex_count_is_rejected() {
        assert!(read(&Model { indices: [0, 1, 3], ..OK }).is_none());
        assert!(read(&Model { count: 4, ..OK }).is_none());
        assert!(read(&Model { first: u32::MAX, ..OK }).is_none());
    }

    #[test]
    fn vertex_count_past_data_is_rejected() {
        assert!(read(&Model { vertex_count: u16::MAX, ..OK }).is_none());
    }

    #[test]
    fn index_group_count_ffffffff_is_rejected() {
        assert!(read(&Model { index_groups: u32::MAX, ..OK }).is_none());
    }

    #[test]
    fn prop_count_ffffffff_is_rejected() {
        assert!(read(&Model { minor: 1, prop_count: u32::MAX, ..OK }).is_none());
    }
}
