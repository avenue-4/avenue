//! `PolygonClipper<T>` clips the triangles of a network model against a box (Cohen-Sutherland outcodes, then Sutherland-Hodgman per axis) and rebuilds the vertex and index arrays. It is generic over the vertex format (`VfV3fT2f`, `VfV3fC4ubT2f`) through
//! [`ClipVertex`].
//! The struct holds the clip box, the source vertex bytes and stride, the output vertices, the output indices, a map from original index to new index, and a flag for clipping Y only.
//! Unlike the original game, the source vertex bytes are owned by the clipper ([`PolygonClipper::src`]) rather than borrowed. The caller moves them in, and `move_to` writes the result back into the same buffer.
//! Unlike the original game, the clip functions use `Vec`s instead of fixed 16-entry stack arrays. Only triangles reach them, so they never need more.
//! Unlike the original game, the static cache is per thread.
use av_iface::prelude::ctx;
use core::ffi::c_void;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::thread::LocalKey;

use ::av_scene3d::res_model::PrimitiveData;
use ::framework::libcxx::UnorderedMap;
use av_iface::types::BoundingBox;
use av_iface::*;

/// `sVF_V3F_T2F` (20 bytes): position and texture coordinate.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct VfV3fT2f {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub u: f32,
    pub v: f32,
}

/// `VfV3fC4ubT2f` (24 bytes): position, four color bytes (offsets 0xc..0xf), then the texture coordinate.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct VfV3fC4ubT2f {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: [u8; 4],
    pub u: f32,
    pub v: f32,
}

fn rd(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

/// What the template needs from its vertex format.
pub trait ClipVertex: Copy + Default + 'static {
    /// sizeof(T): the bytes `TranslateOriginalVertIndex` copies and `MoveTo` writes per vertex.
    const SIZE: usize;
    /// Reads one vertex from `SIZE` bytes of the VertexArray data.
    fn read(b: &[u8]) -> Self;
    /// Writes the vertex as `SIZE` bytes.
    fn write(&self, out: &mut [u8]);
    /// x, y, z.
    fn pos(&self) -> [f32; 3];
    /// The Interpolate overload of this format (the template calls it with `(a, b, t)`).
    fn interpolate(a: &Self, b: &Self, t: f32) -> Self;
}

impl ClipVertex for VfV3fT2f {
    const SIZE: usize = 20;
    fn read(b: &[u8]) -> Self {
        Self { x: rd(b, 0), y: rd(b, 4), z: rd(b, 8), u: rd(b, 12), v: rd(b, 16) }
    }
    fn write(&self, out: &mut [u8]) {
        for (k, f) in [self.x, self.y, self.z, self.u, self.v].iter().enumerate() {
            out[4 * k..4 * k + 4].copy_from_slice(&f.to_le_bytes());
        }
    }
    fn pos(&self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
    fn interpolate(a: &Self, b: &Self, t: f32) -> Self {
        PolygonClipperCommon::interpolate_v3f_t2f(a, b, t)
    }
}

impl ClipVertex for VfV3fC4ubT2f {
    const SIZE: usize = 24;
    fn read(b: &[u8]) -> Self {
        Self { x: rd(b, 0), y: rd(b, 4), z: rd(b, 8), color: [b[12], b[13], b[14], b[15]], u: rd(b, 16), v: rd(b, 20) }
    }
    fn write(&self, out: &mut [u8]) {
        for (k, f) in [self.x, self.y, self.z].iter().enumerate() {
            out[4 * k..4 * k + 4].copy_from_slice(&f.to_le_bytes());
        }
        out[12..16].copy_from_slice(&self.color);
        out[16..20].copy_from_slice(&self.u.to_le_bytes());
        out[20..24].copy_from_slice(&self.v.to_le_bytes());
    }
    fn pos(&self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
    fn interpolate(a: &Self, b: &Self, t: f32) -> Self {
        PolygonClipperCommon::interpolate_v3f_c4ub_t2f(a, b, t)
    }
}

use framework::cast::*;
use framework::x86::cvttss2si;

/// `PolygonClipperCommon`: no members, holds the two Interpolate overloads (static: the result
/// goes to the sret in rdi, the vertices come in rsi/rdx and `t` in xmm0).
///
/// Every float is `(b - a) * t + a` in f32, without fusing. A NaN that the arithmetic creates (inf - inf,
/// 0 * inf) is negative on x86 and positive on ARM; it is not emulated: it takes inf/NaN vertices or
/// `t`, and the clipper only passes crossings of finite edges with the box.
pub struct PolygonClipperCommon;

impl PolygonClipperCommon {
    /// Linearly interpolates between `a` and `b` by `t`, one float at a time: `a + (b - a) * t` for x, y, z, u and v.
    pub fn interpolate_v3f_t2f(a: &VfV3fT2f, b: &VfV3fT2f, t: f32) -> VfV3fT2f {
        let l = |p: f32, q: f32| (q - p) * t + p;
        VfV3fT2f { x: l(a.x, b.x), y: l(a.y, b.y), z: l(a.z, b.z), u: l(a.u, b.u), v: l(a.v, b.v) }
    }

    /// Position and texture coordinates interpolate as in the T2F version. Each color byte is computed as `(b - a) * t + a` in float, truncated toward zero to an integer, and its low byte kept. Each byte uses only its own inputs, so the write order does not matter.
    pub fn interpolate_v3f_c4ub_t2f(a: &VfV3fC4ubT2f, b: &VfV3fC4ubT2f, t: f32) -> VfV3fC4ubT2f {
        let l = |p: f32, q: f32| (q - p) * t + p;
        let c = |p: u8, q: u8| {
            cvttss2si((i32::from(q) - i32::from(p)).to_f32_lossy() * t + i32::from(p).to_f32_lossy()).trunc::<u8>()
        };
        let (ca, cb) = (&a.color, &b.color);
        VfV3fC4ubT2f {
            x: l(a.x, b.x),
            y: l(a.y, b.y),
            z: l(a.z, b.z),
            color: [c(ca[0], cb[0]), c(ca[1], cb[1]), c(ca[2], cb[2]), c(ca[3], cb[3])],
            u: l(a.u, b.u),
            v: l(a.v, b.v),
        }
    }
}

/// The static members of one instantiation: `sbInited` and `spCachedClipper`.
pub struct ClipperStatics<V> {
    inited: Cell<bool>,
    cached: RefCell<Option<Box<PolygonClipper<V>>>>,
}

impl<V> ClipperStatics<V> {
    pub const fn new() -> Self {
        Self { inited: Cell::new(false), cached: RefCell::new(None) }
    }
}

impl<V> Default for ClipperStatics<V> {
    fn default() -> Self {
        Self::new()
    }
}

thread_local! {
    static STATICS_T2F: ClipperStatics<VfV3fT2f> = const { ClipperStatics::new() };
    static STATICS_C4UB_T2F: ClipperStatics<VfV3fC4ubT2f> = const { ClipperStatics::new() };
}

/// The instantiations that have the static cache (Rust has no generic statics).
pub trait ClipperStatic: ClipVertex {
    fn statics() -> &'static LocalKey<ClipperStatics<Self>>;
}

impl ClipperStatic for VfV3fT2f {
    fn statics() -> &'static LocalKey<ClipperStatics<Self>> {
        &STATICS_T2F
    }
}

impl ClipperStatic for VfV3fC4ubT2f {
    fn statics() -> &'static LocalKey<ClipperStatics<Self>> {
        &STATICS_C4UB_T2F
    }
}

/// One corner of the polygon between the X pass and the Z pass of `ClipPolygonXZ` (16 bytes on the
/// stack at -0x270: vertex pointer, outcode, original index or -1 for a new vertex).
#[derive(Clone, Copy)]
struct XzCorner<V> {
    v: V,
    oc: u32,
    idx: i32,
}

/// `PolygonClipper<T>`.
pub struct PolygonClipper<V> {
    /// The clip box (min and max corners). Allocate leaves it as the allocator returns it.
    pub bbox: BoundingBox,
    /// The source vertices (see the module notes on differences from the original game).
    pub src: Vec<u8>,
    /// Bytes between source vertices.
    pub stride: usize,
    /// Output vertices.
    pub verts: Vec<V>,
    /// Output indices (triangle list).
    pub indices: Vec<u16>,
    /// Original vertex index -> index in `verts`.
    pub index_map: UnorderedMap<u32, u16>,
    /// True: clip only against the Y planes (`ClipPolygonY`), false: X and Z (`ClipPolygonXZ`).
    pub clip_y_only: bool,
}

impl<V: ClipVertex> Default for PolygonClipper<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V: ClipVertex> PolygonClipper<V> {
    /// Starts with empty vectors and an empty index map, with a max load factor of 1.0.
    pub fn new() -> Self {
        Self {
            bbox: BoundingBox::default(),
            src: Vec::new(),
            stride: 0,
            verts: Vec::new(),
            indices: Vec::new(),
            index_map: UnorderedMap::new(),
            clip_y_only: false,
        }
    }

    fn src_vertex(&self, i: usize) -> V {
        let o = i * self.stride;
        V::read(&self.src[o..o + V::SIZE])
    }

    /// Outcode bits: 1 if x < min, 2 if z < min, 4 if x > max, 8 if z > max, 0x10 if y < min, 0x20 if y > max. A NaN coordinate sets no bit.
    fn outcode(&self, p: [f32; 3]) -> u32 {
        let (mn, mx) = (&self.bbox.min, &self.bbox.max);
        let mut c = u32::from(mn.x > p[0]);
        if mn.y > p[1] {
            c += 0x10;
        }
        if mn.z > p[2] {
            c |= 0x2;
        }
        if p[0] > mx.x {
            c |= 0x4;
        }
        if p[1] > mx.y {
            c += 0x20;
        }
        if p[2] > mx.z {
            c += 0x8;
        }
        c
    }

    /// For an edge with both ends outside on opposite planes of one axis, returns both crossing parameters, nearer first. With NaN the order is kept.
    fn crossings(lo: f32, hi: f32, p0: f32, p1: f32) -> (f32, f32) {
        let d = p1 - p0;
        let t_lo = (lo - p0) / d;
        let t_hi = (hi - p0) / d;
        if t_lo > t_hi { (t_hi, t_lo) } else { (t_lo, t_hi) }
    }

    /// Appends the clipped polygon's corners as a triangle fan.
    fn emit_fan(&mut self, out: &[u16]) {
        for k in 2..out.len() {
            self.indices.push(out[0]);
            self.indices.push(out[k - 1]);
            self.indices.push(out[k]);
        }
    }

    /// On first sight of an original index, copies its vertex into `verts`. Returns the new index, the current vertex count as a u16.
    pub fn translate_original_vert_index(&mut self, i: u16) -> u16 {
        if let Some(&n) = self.index_map.get(&(u32::from(i))) {
            return n;
        }
        let n = self.verts.len().trunc::<u16>();
        self.index_map.insert(u32::from(i), n);
        let v = self.src_vertex(i as usize);
        self.verts.push(v);
        n
    }

    /// Intersects segment `a`-`b` with the box planes in `oc`. `t` is the largest crossing among those planes, checked in the order 1, 0x10, 2, 4, 0x20, 8; a NaN crossing keeps the previous `t`. Returns `interpolate(a, b, t)`.
    pub fn compute_line_to_rect_intersection(&self, oc: u32, a: &V, b: &V) -> V {
        let (pa, pb) = (a.pos(), b.pos());
        let (mn, mx) = (&self.bbox.min, &self.bbox.max);
        let planes = [(1, mn.x, 0), (0x10, mn.y, 1), (2, mn.z, 2), (4, mx.x, 0), (0x20, mx.y, 1), (8, mx.z, 2)];
        let mut t = 0.0f32;
        for (bit, plane, k) in planes {
            if oc & bit != 0 {
                let tk = (plane - pa[k]) / (pb[k] - pa[k]);
                t = if t <= tk { tk } else { t };
            }
        }
        V::interpolate(a, b, t)
    }

    /// Clips the polygon `idx` (outcodes `oc`, `n` corners) against the min and max Y planes and appends the result as a fan.
    pub fn clip_polygon_y(&mut self, idx: &[u16], oc: &[u32], n: i32) {
        let mut out: Vec<u16> = Vec::with_capacity(16);
        let n = n.max(0).wrap::<usize>();
        for i in 0..n {
            let j = if i == n - 1 { 0 } else { i + 1 };
            let cur = self.src_vertex(idx[i] as usize);
            let next = self.src_vertex(idx[j] as usize);
            let cur_y = oc[i] & 0x30;
            let next_y = oc[j] & 0x30;
            if cur_y == 0 {
                out.push(self.translate_original_vert_index(idx[i]));
                if next_y != 0 {
                    out.push(self.verts.len().trunc::<u16>());
                    let v = self.compute_line_to_rect_intersection(next_y, &next, &cur);
                    self.verts.push(v);
                }
            } else if next_y == 0 {
                out.push(self.verts.len().trunc::<u16>());
                let v = self.compute_line_to_rect_intersection(cur_y, &cur, &next);
                self.verts.push(v);
            } else if cur_y & oc[j] == 0 {
                let (t0, t1) = Self::crossings(self.bbox.min.y, self.bbox.max.y, cur.pos()[1], next.pos()[1]);
                out.push(self.verts.len().trunc::<u16>());
                let v = V::interpolate(&cur, &next, t0);
                self.verts.push(v);
                out.push(self.verts.len().trunc::<u16>());
                let v = V::interpolate(&cur, &next, t1);
                self.verts.push(v);
            }
        }
        self.emit_fan(&out);
    }

    /// Clips against the min and max X planes (outcode bits 0x5) into a corner list, then clips that list against the min and max Z planes (bits 0xa), and appends the result as a fan.
    pub fn clip_polygon_xz(&mut self, idx: &[u16], oc: &[u32], n: i32) {
        let mut corners: Vec<XzCorner<V>> = Vec::with_capacity(16);
        let n = n.max(0).wrap::<usize>();
        for i in 0..n {
            let j = if i == n - 1 { 0 } else { i + 1 };
            let cur = self.src_vertex(idx[i] as usize);
            let next = self.src_vertex(idx[j] as usize);
            let cur_x = oc[i] & 0x5;
            let next_x = oc[j] & 0x5;
            if cur_x == 0 {
                corners.push(XzCorner { v: cur, oc: oc[i], idx: i32::from(idx[i]) });
                if next_x != 0 {
                    let v = self.compute_line_to_rect_intersection(next_x, &next, &cur);
                    corners.push(XzCorner { v, oc: self.outcode(v.pos()), idx: -1 });
                }
            } else if next_x == 0 {
                let v = self.compute_line_to_rect_intersection(cur_x, &cur, &next);
                corners.push(XzCorner { v, oc: self.outcode(v.pos()), idx: -1 });
            } else if cur_x & oc[j] == 0 {
                let (t0, t1) = Self::crossings(self.bbox.min.x, self.bbox.max.x, cur.pos()[0], next.pos()[0]);
                let v = V::interpolate(&cur, &next, t0);
                corners.push(XzCorner { v, oc: self.outcode(v.pos()), idx: -1 });
                let v = V::interpolate(&cur, &next, t1);
                corners.push(XzCorner { v, oc: self.outcode(v.pos()), idx: -1 });
            }
        }
        let mut out: Vec<u16> = Vec::with_capacity(16);
        let m = corners.len();
        for i in 0..m {
            let j = if i == m - 1 { 0 } else { i + 1 };
            let (cur, next) = (corners[i], corners[j]);
            let cur_z = cur.oc & 0xa;
            let next_z = next.oc & 0xa;
            if cur_z == 0 {
                if cur.idx < 0 {
                    out.push(self.verts.len().trunc::<u16>());
                    self.verts.push(cur.v);
                } else {
                    out.push(self.translate_original_vert_index(cur.idx.trunc::<u16>()));
                }
                if next_z != 0 {
                    out.push(self.verts.len().trunc::<u16>());
                    let v = self.compute_line_to_rect_intersection(next_z, &next.v, &cur.v);
                    self.verts.push(v);
                }
            } else if next_z == 0 {
                out.push(self.verts.len().trunc::<u16>());
                let v = self.compute_line_to_rect_intersection(cur_z, &cur.v, &next.v);
                self.verts.push(v);
            } else if cur_z & next.oc == 0 {
                let (t0, t1) = Self::crossings(self.bbox.min.z, self.bbox.max.z, cur.v.pos()[2], next.v.pos()[2]);
                out.push(self.verts.len().trunc::<u16>());
                let v = V::interpolate(&cur.v, &next.v, t0);
                self.verts.push(v);
                out.push(self.verts.len().trunc::<u16>());
                let v = V::interpolate(&cur.v, &next.v, t1);
                self.verts.push(v);
            }
        }
        self.emit_fan(&out);
    }

    /// Processes a triangle list taken from `indices`, or from `start` onward when there are none. A triangle is dropped when all its corners lie outside one shared plane, copied when all are inside, and otherwise clipped.
    pub fn add_primitive(&mut self, indices: Option<&[u16]>, start: i32, count: i32) {
        if count < 3 {
            return;
        }
        let mut i = 0i32;
        while i < count - 2 {
            let tri: [u16; 3] = match indices {
                Some(s) => {
                    let b = (start + i).wrap::<usize>();
                    [s[b], s[b + 1], s[b + 2]]
                }
                None => [(start + i).trunc::<u16>(), (start + i + 1).trunc::<u16>(), (start + i + 2).trunc::<u16>()],
            };
            let oc = tri.map(|k| self.outcode(self.src_vertex(k as usize).pos()));
            if oc[1] & oc[0] & oc[2] == 0 {
                if oc[0] | oc[1] | oc[2] == 0 {
                    for k in tri {
                        let n = self.translate_original_vert_index(k);
                        self.indices.push(n);
                    }
                } else if self.clip_y_only {
                    self.clip_polygon_y(&tri, &oc, 3);
                } else {
                    self.clip_polygon_xz(&tri, &oc, 3);
                }
            }
            i += 3;
        }
    }

    /// Clips each primitive and keeps those that still have indices, packed at the front. Returns how many were kept.
    /// Known quirk kept: the start passed to `add_primitive` is the primitive's new first index (the current output size), not its original one.
    pub fn add_primitives(&mut self, prims: &mut [PrimitiveData], indices: Option<&[u16]>, count: i32) -> i32 {
        let mut out = 0usize;
        for k in 0..count.max(0).wrap::<usize>() {
            prims[k].first = self.indices.len().trunc::<u32>();
            self.add_primitive(indices, prims[k].first.cast_signed(), prims[k].count.cast_signed());
            prims[k].count = (self.indices.len().trunc::<u32>()).wrapping_sub(prims[k].first);
            if prims[k].count != 0 {
                if out != k {
                    prims[out] = prims[k];
                }
                out += 1;
            }
        }
        out.trunc::<i32>()
    }

    /// Writes the vertices into `vbytes` (resized to fit) and swaps the index vector with `indices`. Returns the vertex count, the byte length divided by the vertex size.
    pub fn move_to(&mut self, vbytes: &mut Vec<u8>, indices: &mut Vec<u16>) -> i32 {
        let n = self.verts.len() * V::SIZE;
        vbytes.resize(n, 0);
        for (k, v) in self.verts.iter().enumerate() {
            v.write(&mut vbytes[k * V::SIZE..(k + 1) * V::SIZE]);
        }
        std::mem::swap(&mut self.indices, indices);
        self.verts.len().trunc::<i32>()
    }
}

impl<V: ClipperStatic> PolygonClipper<V> {
    /// Deletes the cached clipper. The initialised flag stays set.
    pub fn static_shutdown(_data: *mut c_void) -> bool {
        let old = V::statics().with(|s| s.cached.borrow_mut().take());
        drop(old);
        true
    }

    /// The first call fills the cache and registers the shutdown hook with the app, so the cache is freed at shutdown. Every call takes the cached clipper, or creates a new one when the cache is empty. The registration is skipped when there is no app (tests).
    pub fn allocate() -> Box<Self> {
        let first = V::statics().with(|s| !s.inited.replace(true));
        if first {
            V::statics().with(|s| *s.cached.borrow_mut() = Some(Box::new(Self::new())));
            if let Some(app) = ctx().try_sc4() {
                app.register_shutdown_callback_function(Some(Self::static_shutdown), core::ptr::null_mut());
            }
        }
        V::statics().with(|s| s.cached.borrow_mut().take()).unwrap_or_else(|| Box::new(Self::new()))
    }

    /// If the cache is empty, the clipper is emptied and cached for reuse. Otherwise it is dropped.
    pub fn free(mut p: Box<Self>) {
        V::statics().with(|s| {
            let mut c = s.cached.borrow_mut();
            if c.is_none() {
                p.verts.clear();
                p.indices.clear();
                p.index_map.clear();
                *c = Some(p);
            }
        });
    }
}

// `NetworkOccupantModelInstance` wraps av_scene3d's `ModelInstance` as `base` and adds a model processor. `MeshCount` and `Mesh(i)` come from the base's mesh container, which nothing overrides: the meshes vector.
// Unlike the original game, the mesh arrays are `Arc`s. Clip and FlipAndLight build new arrays and assign them. Deform writes vertices in place through `Arc::make_mut`, which copies an array that someone else still holds. In practice Prelight has already given
// the instance its own arrays.
// Unlike the original game, `init` takes the texture binding factory that the model-frame lookup needs, which the resource does not supply itself.

/// NetworkOccupantModelInstance.
pub struct NetworkOccupantModelInstance {
    /// The base model instance (av_scene3d's `ModelInstance`).
    pub base: ::av_scene3d::model::ModelInstance,
    /// The frame Init asked for (a u16 field of the base instance that av_scene3d does not model).
    pub frame: u16,
    pub processor: ::av_scene3d::model_processor::ModelProcessor,
}

/// Clips one mesh's vertices of format `V`: allocates a clipper, sets the box and source, reserves capacity 12 in the output vectors, and runs `add_primitives` on a copy of the primitives (resized to the count kept) when there are any. Then `move_to` writes into the new arrays and the clipper is freed.
#[allow(clippy::too_many_arguments)]
fn clip_mesh<V: ClipperStatic>(
    lo: &Vector3,
    hi: &Vector3,
    y_only: bool,
    src: &::av_scene3d::res_model::VertexArray,
    indices: Option<&[u16]>,
    prims: &mut Vec<PrimitiveData>,
    out_v: &mut ::av_scene3d::res_model::VertexArray,
    out_i: &mut Vec<u16>,
) {
    let mut c = PolygonClipper::<V>::allocate();
    c.bbox = BoundingBox { min: *lo, max: *hi };
    c.clip_y_only = y_only;
    c.src = src.data.clone();
    c.stride = src.stride as usize;
    c.indices.reserve(12);
    c.verts.reserve(12);
    if !prims.is_empty() {
        let n = prims.len().trunc::<i32>();
        let kept = c.add_primitives(prims, indices, n);
        prims.truncate(i64::from(kept).wrap::<usize>());
    }
    out_v.count = c.move_to(&mut out_v.data, out_i).trunc::<u16>();
    PolygonClipper::<V>::free(c);
}

/// `a > b ? a : b` (`maxss`).
fn maxss(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}
/// `a < b ? a : b` (`minss`).
fn minss(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

fn rd_f32(d: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}

impl Default for NetworkOccupantModelInstance {
    fn default() -> Self {
        Self::new()
    }
}

impl NetworkOccupantModelInstance {
    /// Builds a blank base instance (no resource, no frame), then the processor.
    pub fn new() -> Self {
        Self::blank()
    }

    /// Destroys the object by dropping its fields. `base` is dropped before `processor` (declaration order). Neither destructor looks at the other field.
    pub fn destroy(self) {
        drop(self);
    }

    /// A blank instance with no frame and no resource.
    pub fn blank() -> Self {
        Self {
            base: ::av_scene3d::model::ModelInstance::with_data(::av_scene3d::res_model::ModelData::default()),
            frame: 0,
            processor: ::av_scene3d::model_processor::ModelProcessor::new(),
        }
    }

    /// Sets the resource when it changes (the new one is held, the old one released), stores the frame, and looks up the model frame into the base (returns false if that fails). Then recalculates the bounds. A null resource is not handled.
    pub fn init(
        &mut self,
        res: Option<Rc<::av_scene3d::res_model::ResModel>>,
        frame: u32,
        factory: &dyn ::av_scene3d::texture_binding::TextureBindingFactoryInterface,
    ) -> bool {
        let same = match (&self.base.res_model, &res) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.base.res_model = res.clone();
        }
        self.frame = frame.trunc::<u16>();
        let r = res.expect("cIS3DResModel (null call in the original)");
        if !r.get_model_frame(frame, &mut self.base.data, factory) {
            return false;
        }
        self.base.recalculate_bounds();
        true
    }

    /// Clips the instance to the box `lo`..`hi`. A `None` `lo` does nothing.
    /// First the cached bounds (seeded with the empty box) are tested. If only Y is requested and `bmin.y >= lo.y && hi.y >= bmax.y`, it returns. Otherwise the same test runs on x and z, and a NaN comparison counts as needing a clip.
    /// Each mesh gets a new vertex array (same format, standard stride, starting as the empty box (1,1,1)-(0,0,0)), a new index array, and a copy of its primitives. The clipper for its format fills them: format codes 0x80004001 or 2 use `VfV3fT2f`, 10 uses `VfV3fC4ubT2f`, and any other format is left empty. The three are then assigned to the mesh.
    /// Finally the cached bounds are clamped to the box on each axis where they exceed it (`lo[i] > min[i]`, `max[i] > hi[i]`).
    pub fn clip(&mut self, lo: Option<&Vector3>, hi: &Vector3, y_only: bool) {
        let Some(lo) = lo else { return };
        let b = self.base.bounds();
        if y_only {
            if b.min[1] >= lo.y && hi.y >= b.max[1] {
                return;
            }
        } else if b.min[0] >= lo.x && b.min[2] >= lo.z && hi.x >= b.max[0] && hi.z >= b.max[2] {
            return;
        }
        let n = self.base.data.meshes.len().trunc::<u32>();
        for i in 0..n as usize {
            let mesh = &mut self.base.data.meshes[i];
            let mut prims =
                mesh.prims.as_ref().expect("cS3DPrimitiveArray (null in the original: crash)").prims.clone();
            let src = mesh.vertices.clone().expect("cS3DVertexArray (null in the original: crash)");
            let mut out_v = ::av_scene3d::res_model::VertexArray {
                format: src.format,
                stride: (::graphic::simgl_help::vertex_format::standard_vf_stride(src.format)).trunc::<u16>(),
                count: 0,
                data: Vec::new(),
                bbox: ::av_scene3d::res_model::BoundingBox::EMPTY,
            };
            let mut out_i: Vec<u16> = Vec::new();
            let old_idx = mesh.indices.clone();
            let idx = old_idx.as_ref().map(|a| &a.indices[..]).filter(|s| !s.is_empty());
            if src.format == 0x8000_4001 || src.format == 2 {
                clip_mesh::<VfV3fT2f>(lo, hi, y_only, &src, idx, &mut prims, &mut out_v, &mut out_i);
            } else if src.format == 10 {
                clip_mesh::<VfV3fC4ubT2f>(lo, hi, y_only, &src, idx, &mut prims, &mut out_v, &mut out_i);
            }
            mesh.vertices = Some(std::sync::Arc::new(out_v));
            mesh.indices = Some(std::sync::Arc::new(::av_scene3d::res_model::IndexArray { indices: out_i }));
            mesh.prims = Some(std::sync::Arc::new(::av_scene3d::res_model::PrimitiveArray { prims }));
        }
        let (mut cb, dirty) = self.base.cached_bounds();
        let (l, h) = ([lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z]);
        for k in 0..3 {
            if l[k] > cb.min[k] {
                cb.min[k] = l[k];
            }
            if cb.max[k] > h[k] {
                cb.max[k] = h[k];
            }
        }
        self.base.set_cached_bounds(cb, dirty);
    }

    /// Hands the processor this instance as its model view with `set_model`. The instance is not an av_scene3d model instance, so the caller passes that view of this object.
    pub fn prelight(&mut self, this: &Rc<dyn ModelInstanceInterface>) -> bool {
        self.processor.set_model(Some(this))
    }

    /// For each mesh: a new index array holding the old indices reversed, and a copy of the primitives with `first = n - first - count`. Here n is the old index count, or the vertex count when there are no indices.
    /// The smallest-first tracker starts at 0x7fffffff and keeps the larger value. So the non-indexed rebuild (firsts shifted, descending indices from max - 1) runs only when `max(n - first) >= max(0x7fffffff, new firsts)`, compared as unsigned. Both results are then assigned.
    // The index loops run to the stored count, which is not always the vector length.
    pub fn flip_meshes(&mut self) {
        let n = self.base.data.meshes.len().trunc::<u32>();
        for i in 0..n as usize {
            let mesh = &mut self.base.data.meshes[i];
            let old_idx = mesh.indices.clone();
            let mut idx: Vec<u16> = Vec::new();
            if let Some(a) = &old_idx {
                let k = (a.indices.len().trunc::<u32>()).cast_signed();
                idx.resize(i64::from(k).wrap::<usize>(), 0);
                for (j, x) in idx[..k.max(0).wrap::<usize>()].iter_mut().enumerate() {
                    *x = a.indices[k.wrap::<usize>() - 1 - j];
                }
            }
            let mut prims =
                mesh.prims.as_ref().expect("cS3DPrimitiveArray (null in the original: crash)").prims.clone();
            let base_n: u32 = match &old_idx {
                Some(a) => a.indices.len().trunc::<u32>(),
                None => u32::from(mesh.vertices.as_ref().expect("cS3DVertexArray (null in the original: crash)").count),
            };
            if !prims.is_empty() {
                let mut lo: u32 = 0x7fff_ffff;
                let mut hi: u32 = 0;
                for p in &mut prims {
                    let a = base_n.wrapping_sub(p.first);
                    let f = a.wrapping_sub(p.count);
                    p.first = f;
                    if lo < f {
                        lo = f;
                    }
                    if hi < a {
                        hi = a;
                    }
                }
                if hi >= lo && old_idx.is_none() {
                    let len = hi.wrapping_sub(lo);
                    for p in &mut prims {
                        p.first = p.first.wrapping_sub(lo);
                    }
                    idx.resize(i64::from(len.cast_signed()).wrap::<usize>(), 0);
                    let cnt = (idx.len().trunc::<u32>()).cast_signed();
                    let mut v = hi.wrapping_sub(1);
                    for x in &mut idx[..cnt.max(0).wrap::<usize>()] {
                        *x = v.trunc::<u16>();
                        v = v.wrapping_sub(1);
                    }
                }
            }
            mesh.indices = Some(std::sync::Arc::new(::av_scene3d::res_model::IndexArray { indices: idx }));
            mesh.prims = Some(std::sync::Arc::new(::av_scene3d::res_model::PrimitiveArray { prims }));
        }
    }

    /// If `flip`, the meshes are flipped first ([`Self::flip_meshes`]). The processor then always lights the model with `lm` and `flip`, and the model is released.
    /// The lighting manager is a parameter because the interface layer has no slot for it yet.
    pub fn flip_and_light(&mut self, flip: bool, lm: &dyn LightingManagerInterface) {
        if flip {
            self.flip_meshes();
        }
        self.processor.light_model(lm, flip);
        self.processor.release_model();
    }

    /// Resets the cached bounds to empty ((1,1,1)-(0,0,0)).
    /// For every vertex: rotates (x, z) by `rot` (1: (-z, x), 2: (-x, -z), 3: (z, -x), otherwise unchanged) and negates x when `flip`. Then d = (x - origin.x, z - origin.z). The plane is `lo` when `(if swap { dz } else { -dz }) + dx < 0`, and `hi` otherwise (NaN picks `hi`). y = ((dz * p.y + dx * p.x) + p.z) + y, where p is the chosen plane.
    /// Each mesh's vertices widen the bounds. The first vertex seeds the bounds while they are still empty (`min.x > max.x`).
    pub fn deform(&mut self, rot: i32, flip: bool, lo: &Vector3, hi: &Vector3, origin: &Vector3, swap: bool) {
        let (_, dirty) = self.base.cached_bounds();
        let mut bmin = [1.0f32, 1.0, 1.0];
        let mut bmax = [0.0f32, 0.0, 0.0];
        self.base.set_cached_bounds(::av_scene3d::res_model::BoundingBox { min: bmin, max: bmax }, dirty);
        let n = self.base.data.meshes.len().trunc::<u32>();
        for i in 0..n as usize {
            let mesh = &mut self.base.data.meshes[i];
            let va = std::sync::Arc::make_mut(
                mesh.vertices.as_mut().expect("cS3DVertexArray (null in the original: crash)"),
            );
            let count = va.count as usize;
            if count == 0 {
                continue;
            }
            let stride = va.stride as usize;
            for k in 0..count {
                let o = k * stride;
                let (mut x, mut z) = (rd_f32(&va.data, o), rd_f32(&va.data, o + 8));
                match rot {
                    1 => {
                        let t = x;
                        x = -z;
                        z = t;
                    }
                    2 => {
                        x = -x;
                        z = -z;
                    }
                    3 => {
                        let t = -x;
                        x = z;
                        z = t;
                    }
                    _ => {}
                }
                if flip {
                    x = -x;
                }
                let dx = x - origin.x;
                let dz = z - origin.z;
                let t = if swap { dz } else { -dz };
                let p = if t + dx < 0.0 { lo } else { hi };
                let y = rd_f32(&va.data, o + 4);
                let ny = ((dz * p.y + dx * p.x) + p.z) + y;
                va.data[o + 4..o + 8].copy_from_slice(&ny.to_le_bytes());
            }
            let mut start = 0;
            if bmin[0] > bmax[0] {
                let seed = [rd_f32(&va.data, 0), rd_f32(&va.data, 4), rd_f32(&va.data, 8)];
                bmin = seed;
                bmax = seed;
                start = 1;
            }
            for k in start..count {
                let o = k * stride;
                let p = [rd_f32(&va.data, o), rd_f32(&va.data, o + 4), rd_f32(&va.data, o + 8)];
                for a in 0..3 {
                    bmax[a] = maxss(bmax[a], p[a]);
                    bmin[a] = minss(bmin[a], p[a]);
                }
            }
            self.base.set_cached_bounds(::av_scene3d::res_model::BoundingBox { min: bmin, max: bmax }, dirty);
        }
    }
}

// As a COM object, `NetworkOccupantModelInstance` answers the instance interfaces with the same slots as av_scene3d's `ModelInstance`, so its faces delegate to `inst.base`.
// Structural divergences, all intentional:
// - The mesh views (`Mesh(i)`, three pointers) are the meshes of `inst.base.data`. Each pointer holds a counted `Arc` reference, since the processor swaps vertex arrays with `assign_vertex_array`. The views are rebuilt after every call that replaces arrays (init, clip, deform, flip). After prelight, the vertex arrays the processor put in them are adopted back into the meshes, so data and views stay one.
// - The processor calls back into this object (the interface lookup, Mesh, Material, GetTransform), so prelight and flip-and-light move it out of `inst` before running it. No RefCell borrow is held while it runs. The interface lookup for the mesh-and-material interface returns the object's own `Rc`.
// - Dropping the object drops the processor without restoring saved arrays into the meshes, since those meshes are being destroyed anyway.

/// NetworkOccupantModelInstance as a COM object (ModelInstanceInterface, MeshAndMaterialInterface and
/// the non-virtual members `GetModelInstances` calls, [`PreBuiltModelInstance`]).
///
/// [`PreBuiltModelInstance`]: crate::network_occupant_with_pre_built_model::PreBuiltModelInstance
pub struct NetworkOccupantModelInstanceCom {
    /// Self handle: `pick`, `draw`, `prelight`, `as_model_instance` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: std::rc::Weak<NetworkOccupantModelInstanceCom>,
    pub inst: RefCell<NetworkOccupantModelInstance>,
    /// The model resource (the `ResModelInterface` interface), stored by Init and returned by
    /// `GetResModel`.
    res: RefCell<Option<Rc<dyn ResModelInterface>>>,
    /// The `Mesh(i)` views of `inst.base.data.meshes` (see the module notes).
    views: RefCell<Vec<av_iface::ModelMesh>>,
}

impl NetworkOccupantModelInstanceCom {
    /// Creates a blank instance with its processor, returned as a shared `Rc`.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| NetworkOccupantModelInstanceCom {
            me: me.clone(),
            inst: RefCell::new(NetworkOccupantModelInstance::new()),
            res: RefCell::new(None),
            views: RefCell::new(Vec::new()),
        })
    }

    /// The views from the meshes (the old references released). Each non-null pointer owns one
    /// strong count (the `av_iface::ModelMesh` contract, B0304): the vertex one because the
    /// processor swaps it, the index and primitive ones so no view outlives its array.
    fn refresh_views(&self) {
        fn owned<T>(a: Option<&std::sync::Arc<T>>) -> *mut c_void {
            a.map_or(std::ptr::null_mut(), |a| std::sync::Arc::into_raw(a.clone()) as *mut c_void)
        }
        let inst = self.inst.borrow();
        let new: Vec<av_iface::ModelMesh> = inst
            .base
            .data
            .meshes
            .iter()
            .map(|m| av_iface::ModelMesh {
                vertices: owned(m.vertices.as_ref()),
                indices: owned(m.indices.as_ref()),
                primitives: owned(m.prims.as_ref()),
            })
            .collect();
        let old = std::mem::replace(&mut *self.views.borrow_mut(), new);
        Self::release_views(old);
    }

    fn release_views(views: Vec<av_iface::ModelMesh>) {
        unsafe fn release<T>(p: *mut c_void) {
            if !p.is_null() {
                // SAFETY: the caller guarantees `p` is the `Arc::into_raw` of a `T` whose count it owns.
                unsafe { std::sync::Arc::decrement_strong_count(p as *const T) };
            }
        }
        for v in views {
            // SAFETY: each pointer holds one strong count (refresh_views, or the processor's
            // assign_vertex_array for f0).
            unsafe { release::<::av_scene3d::res_model::VertexArray>(v.vertices) };
            // SAFETY: as above, f8 is an index array.
            unsafe { release::<::av_scene3d::res_model::IndexArray>(v.indices) };
            // SAFETY: as above, f10 is a primitive array.
            unsafe { release::<::av_scene3d::res_model::PrimitiveArray>(v.primitives) };
        }
    }

    /// After the processor swapped vertex arrays in the views: the meshes take them.
    fn adopt_views(&self) {
        let views = self.views.borrow();
        let mut inst = self.inst.borrow_mut();
        for (m, v) in inst.base.data.meshes.iter_mut().zip(views.iter()) {
            let cur = m.vertices.as_ref().map_or(std::ptr::null(), std::sync::Arc::as_ptr);
            if std::ptr::eq(cur.cast::<c_void>(), v.vertices) {
                continue;
            }
            m.vertices = (!v.vertices.is_null()).then(|| {
                let raw = v.vertices as *const ::av_scene3d::res_model::VertexArray;
                // SAFETY: the view holds a strong count of this Arc; the mesh takes one more.
                unsafe { std::sync::Arc::increment_strong_count(raw) };
                // SAFETY: the count was raised on the line above, so the new Arc owns its own count.
                unsafe { std::sync::Arc::from_raw(raw) }
            });
        }
    }

    /// Runs `f` on the processor moved out of `inst` (it calls back into this object).
    fn with_processor<R>(&self, f: impl FnOnce(&mut ::av_scene3d::model_processor::ModelProcessor) -> R) -> R {
        let mut p = std::mem::replace(
            &mut self.inst.borrow_mut().processor,
            ::av_scene3d::model_processor::ModelProcessor::new(),
        );
        let r = f(&mut p);
        let tmp = std::mem::replace(&mut self.inst.borrow_mut().processor, p);
        drop(tmp);
        r
    }

    /// Init through the `ResModelInterface` interface. The resource is replaced when it changes (new one held, old one released), the frame is stored, and the model frame is looked up into the base (returns false if that fails). Then the bounds are recalculated from the model's bounds and marked clean.
    /// The `ResModel` behind the interface, when there is one, becomes the base's resource.
    pub fn init_res(&self, res: &Rc<dyn ResModelInterface>, frame: u32) -> bool {
        let same = self.res.borrow().as_ref().is_some_and(|o| std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(res)));
        if !same {
            let old = self.res.replace(Some(res.clone()));
            self.inst.borrow_mut().base.res_model =
                ::av_scene3d::res_com::ResModelRes::concrete(res).map(|r| r.model());
            drop(old);
        }
        self.inst.borrow_mut().frame = frame.trunc::<u16>();
        let mut data = std::mem::take(&mut self.inst.borrow_mut().base.data);
        let ok = res.get_model_frame(frame, &mut data);
        self.inst.borrow_mut().base.data = data;
        self.refresh_views();
        if !ok {
            return false;
        }
        let mut bb = av_iface::BoundingBox::default();
        res.get_model_bounds(&mut bb);
        let b = ::av_scene3d::res_model::BoundingBox {
            min: [bb.min.x, bb.min.y, bb.min.z],
            max: [bb.max.x, bb.max.y, bb.max.z],
        };
        self.inst.borrow_mut().base.set_cached_bounds(b, false);
        true
    }
}

impl Drop for NetworkOccupantModelInstanceCom {
    /// Drops the processor and the base. The processor's restore step is skipped (see the module notes).
    fn drop(&mut self) {
        let inst = self.inst.get_mut();
        inst.processor.model = None;
        inst.processor.mesh = None;
        inst.processor.released_mesh = None;
        Self::release_views(std::mem::take(self.views.get_mut()));
    }
}

impl Object for NetworkOccupantModelInstanceCom {
    // Faces exposed by this object: interface IDs 0x26a68448 and 1. 0x26a68449 is not a game interface, so it gets no face.
    // The class itself answers the mesh-and-material and model-instance interfaces.
    framework::interfaces! { NetworkOccupantModelInstanceCom {
        dyn ModelInstanceInterface,
        dyn MeshAndMaterialInterface,
        dyn Object,
    } }
    // Reference counting comes from the `Rc` (the Object defaults).
}

impl ModelInstanceInterface for NetworkOccupantModelInstanceCom {
    fn as_mesh_and_material(&self) -> Option<std::rc::Rc<dyn av_iface::MeshAndMaterialInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::MeshAndMaterialInterface>)
    }
    /// Returns the owner set on the instance, if any.
    fn get_owner(&self) -> Option<Rc<dyn Object>> {
        self.inst.borrow().base.get_owner()
    }
    /// Sets the owner. `None` clears it.
    fn set_owner(&self, new_owner: Option<&Rc<dyn Object>>) {
        self.inst.borrow_mut().base.set_owner(new_owner);
    }
    /// Returns the custom data pointer.
    fn get_custom_data(&self) -> *mut c_void {
        self.inst.borrow().base.get_custom_data() as *mut c_void
    }
    /// Sets the custom data pointer.
    fn set_custom_data(&self, data_ptr: *mut c_void) {
        self.inst.borrow_mut().base.set_custom_data(data_ptr as usize);
    }
    /// Writes the instance's bounding box into the given value.
    fn get_bounds(&self, out_bounds: &mut av_iface::BoundingBox) {
        let b = self.inst.borrow_mut().base.bounds();
        out_bounds.min = Vector3 { x: b.min[0], y: b.min[1], z: b.min[2] };
        out_bounds.max = Vector3 { x: b.max[0], y: b.max[1], z: b.max[2] };
    }
    fn get_world_bounds(&self, out_bounds: &mut av_iface::BoundingBox) {
        self.inst.borrow_mut().base.get_world_bounds(out_bounds);
    }
    fn get_transform(&self, out_transform: &mut av_iface::Transform) {
        let mut x = ::av_scene3d::camera::Xform { counter: 0, flags: 0, rot: [0.0; 9], trans: [0.0; 3], scale: 0.0 };
        ::av_scene3d::animated_model::transform_to_xform(out_transform, &mut x);
        self.inst.borrow().base.get_transform(&mut x);
        *out_transform = ::av_scene3d::animated_model::xform_to_transform(&x);
    }
    fn set_transform(&self, transform: &av_iface::Transform) {
        let mut x = ::av_scene3d::camera::Xform { counter: 0, flags: 0, rot: [0.0; 9], trans: [0.0; 3], scale: 0.0 };
        ::av_scene3d::animated_model::transform_to_xform(transform, &mut x);
        self.inst.borrow_mut().base.set_transform(&x);
    }
    /// Runs the model pick over both faces. No borrow is held during the pick because it calls back into the model.
    fn pick(&self, pick_context: &mut av_iface::PickContext) -> bool {
        let Some(me) = self.me.upgrade() else { return false };
        let (i, m) = (me.clone() as Rc<dyn ModelInstanceInterface>, me as Rc<dyn MeshAndMaterialInterface>);
        ctx().view_utility_statics().model_pick(pick_context, Some(&i), Some(&m))
    }
    /// Renders the instance with its draw attributes copied out and written back, so no borrow is held during the render call. The flag is passed through as the force argument.
    fn draw(&self, draw_context: &av_iface::DrawContext, force_flag: bool) -> bool {
        let Some(me) = self.me.upgrade() else { return false };
        let (i, m) = (me.clone() as Rc<dyn ModelInstanceInterface>, me as Rc<dyn MeshAndMaterialInterface>);
        let dc: &::av_iface::DrawContext = draw_context;
        let mut attrs = self.inst.borrow().base.draw_attributes;
        ::av_scene3d::model::DrawContextModel::render_model_instance(dc, Some(&i), Some(&m), &mut attrs, force_flag);
        self.inst.borrow_mut().base.draw_attributes = attrs;
        true
    }
    fn get_properties(&self) -> i32 {
        self.inst.borrow().base.get_properties()
    }
    fn set_properties(&self, properties: i32) {
        self.inst.borrow_mut().base.set_properties(properties);
    }
    fn get_draw_attributes(&self) -> [u32; 5] {
        self.inst.borrow().base.get_draw_attributes()
    }
    fn set_draw_attributes(&self, out_draw_attributes: &mut av_iface::DrawAttributeWords) {
        self.inst.borrow_mut().base.set_draw_attributes(out_draw_attributes);
    }
    fn get_sort_value(&self, out_sort_value: &mut u32) {
        *out_sort_value = self.inst.borrow().base.sort_value();
    }
    fn get_res_model(&self) -> Option<Rc<dyn ResModelInterface>> {
        self.res.borrow().clone()
    }
}

impl MeshAndMaterialInterface for NetworkOccupantModelInstanceCom {
    fn mesh_count(&self) -> i32 {
        self.views.borrow().len().trunc::<i32>()
    }
    /// Returns the mesh at the given index without a bounds check.
    fn mesh(&self, index: u32) -> *const av_iface::ModelMesh {
        &raw const self.views.borrow()[index as usize]
    }
    fn mesh_mut(&self, index: u32) -> *mut av_iface::ModelMesh {
        &raw mut self.views.borrow_mut()[index as usize]
    }
    fn material(&self, index: u32) -> *const av_iface::Material {
        self.material_mut(index)
    }
    /// Returns a mutable pointer to the material at the given index. Materials are 80 bytes apart, so the index is scaled by 80.
    fn material_mut(&self, index: u32) -> *mut av_iface::Material {
        // SAFETY: an interior pointer into the instance's frame, as the original's; no borrow of
        // `inst` is held while the processor or the renderer uses it (module notes).
        let inst = unsafe { &mut *self.inst.as_ptr() };
        &raw mut inst.base.data.materials[index as usize]
    }
}

impl crate::network_occupant_with_pre_built_model::PreBuiltModelInstance for NetworkOccupantModelInstanceCom {
    /// Initialises the instance from the model resource it was given ([`Self::init_res`]).
    fn init(&self, res: &Rc<dyn ResModelInterface>, frame: u32) -> bool {
        self.init_res(res, frame)
    }
    /// Points the lighting processor at this model, so the processor's vertex arrays become the meshes' vertex arrays.
    fn prelight(&self) {
        let me: Rc<dyn ModelInstanceInterface> = self.me.upgrade().expect("Prelight on a dead instance");
        self.with_processor(|p| p.set_model(Some(&me)));
        self.adopt_views();
    }
    fn deform(&self, rotation: i32, flip: bool, lo: &Vector3, hi: &Vector3, origin: &Vector3, swap: bool) {
        self.inst.borrow_mut().deform(rotation, flip, lo, hi, origin, swap);
        self.refresh_views();
    }
    /// When `flip` is set, the meshes are flipped first ([`NetworkOccupantModelInstance::flip_meshes`]).
    /// The model is then lit with the lighting manager and `flip`, without a null check on the lighting manager, and released.
    fn flip_and_light(&self, flip: bool) {
        if flip {
            self.inst.borrow_mut().flip_meshes();
            self.refresh_views();
        }
        let lm = ctx().lighting_manager();
        self.with_processor(|p| {
            p.light_model(&*lm, flip);
            p.release_model();
        });
    }
    fn clip(&self, lo: &Vector3, hi: &Vector3, y_only: bool) {
        self.inst.borrow_mut().clip(Some(lo), hi, y_only);
        self.refresh_views();
    }
    fn as_model_instance(&self) -> Rc<dyn ModelInstanceInterface> {
        self.me.upgrade().expect("cSC4NetworkOccupantModelInstance used after its last Release")
    }
}

#[cfg(test)]
mod tests_model_instance_com;
