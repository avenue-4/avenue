//! The per-array index bound `render_mesh` keeps between draws. It must always equal a fresh scan
//! of the array, whatever happened to the array in between, and the primitives it lets through
//! must be exactly the ones a full scan of each primitive's indices accepts: drawing must not
//! change, only the work spent deciding it.

use super::index_bounds::{IndexBoundsCache, indexed_prim_indices};
use super::*;
use crate::s3dlib::model_data::{BoundingBox, IndexArray, ModelMesh, PrimitiveArray, PrimitiveData, VertexArray};
use std::sync::Arc;

/// The bound recomputed from scratch: the largest index, `None` for an empty array.
fn scan(indices: &[u16]) -> Option<u16> {
    indices.iter().copied().max()
}

/// The selection `render_mesh` makes without a bound: the primitive's range of the index array,
/// kept only when it fits inside the array and every index in it names an existing vertex.
fn reference_prim<'a>(indices: &'a [u16], p: &PrimitiveData, vertices: usize) -> Option<&'a [u16]> {
    let first = p.first as usize;
    let range = first.checked_add(p.count as usize).and_then(|end| indices.get(first..end));
    range.filter(|r| r.iter().all(|&i| usize::from(i) < vertices))
}

/// A slice by identity (start and length), so two selections compare as the same memory.
fn ident(s: Option<&[u16]>) -> Option<(*const u16, usize)> {
    s.map(|s| (s.as_ptr(), s.len()))
}

/// A small deterministic generator (64-bit LCG), so every case is reproducible.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32
    }

    fn below(&mut self, n: u32) -> u32 {
        if n == 0 { 0 } else { self.next() % n }
    }

    /// `len` indices below `limit` (any u16 when `limit` is 0).
    fn indices(&mut self, len: usize, limit: u32) -> Vec<u16> {
        (0..len).map(|_| if limit == 0 { self.next() } else { self.below(limit) }.trunc::<u16>()).collect()
    }
}

/// Index arrays of every shape the bound has to handle.
fn sample_arrays() -> Vec<Vec<u16>> {
    let mut g = Lcg(0x5eed);
    let mut v = vec![vec![], vec![0], vec![u16::MAX], vec![5, 3, 9, 1], vec![7; 64], vec![0, u16::MAX, 0]];
    for len in [1, 2, 3, 15, 16, 17, 31, 33, 255, 1000, 4099] {
        for limit in [0, 3, 300, 60_000] {
            v.push(g.indices(len, limit));
        }
    }
    v
}

#[test]
fn bound_matches_a_fresh_scan() {
    let mut cache = IndexBoundsCache::default();
    let arrays: Vec<_> = sample_arrays().into_iter().map(|indices| Arc::new(IndexArray { indices })).collect();
    for _ in 0..3 {
        for a in &arrays {
            assert_eq!(cache.max_index(a), scan(&a.indices), "len {}", a.indices.len());
        }
    }
}

/// The point of the bound: an array drawn again is not scanned again.
#[test]
fn repeated_lookup_does_not_rescan() {
    let mut cache = IndexBoundsCache::default();
    let a = Arc::new(IndexArray { indices: vec![4, 2, 8, 6] });
    for _ in 0..100 {
        assert_eq!(cache.max_index(&a), Some(8));
    }
    assert_eq!(cache.misses(), 1);
    // A second handle on the same array shares its bound.
    let b = a.clone();
    assert_eq!(cache.max_index(&b), Some(8));
    assert_eq!(cache.misses(), 1);
    // An equal array elsewhere in memory is a different array: it gets its own scan.
    let c = Arc::new(IndexArray { indices: vec![4, 2, 8, 6] });
    assert_eq!(cache.max_index(&c), Some(8));
    assert_eq!(cache.misses(), 2);
}

/// Every way safe code can change a shared index array goes through `Arc::make_mut`; each one
/// must show up in the next bound.
#[test]
fn every_write_is_seen_by_the_next_lookup() {
    type Write = fn(&mut Vec<u16>);
    let writes: [(&str, Write); 9] = [
        ("push", |v| v.push(60_000)),
        ("clear", Vec::clear),
        ("truncate", |v| v.truncate(1)),
        ("set element", |v| v[0] = 65_000),
        ("lower the max", |v| v.iter_mut().for_each(|i| *i = 1)),
        ("resize up", |v| v.resize(300, 40_000)),
        ("remove", |v| {
            v.remove(2);
        }),
        ("pop", |v| {
            v.pop();
        }),
        ("replace", |v| *v = vec![123, 45]),
    ];
    for (name, write) in writes {
        let mut cache = IndexBoundsCache::default();
        // Shared: the write copies the array.
        let a = Arc::new(IndexArray { indices: vec![10, 20, 900, 30] });
        let mut b = a.clone();
        assert_eq!(cache.max_index(&b), Some(900));
        write(&mut Arc::make_mut(&mut b).indices);
        assert_eq!(cache.max_index(&b), scan(&b.indices), "shared, {name}");
        assert_eq!(cache.max_index(&a), Some(900), "shared original, {name}");
        // Sole owner: the bound's handle stops an in-place write, so the write moves the array.
        let mut c = Arc::new(IndexArray { indices: vec![10, 20, 900, 30] });
        assert_eq!(cache.max_index(&c), Some(900));
        assert!(Arc::get_mut(&mut c).is_none(), "{name}: a remembered array cannot be written in place");
        write(&mut Arc::make_mut(&mut c).indices);
        assert_eq!(cache.max_index(&c), scan(&c.indices), "sole owner, {name}");
    }
}

/// A dropped array's memory is not handed to a new array while its bound is remembered, so a new
/// array can never be mistaken for it.
#[test]
fn a_freed_array_is_never_confused_with_a_new_one() {
    let mut cache = IndexBoundsCache::default();
    let mut g = Lcg(7);
    let mut seen = Vec::new();
    for round in 0..500 {
        let a = Arc::new(IndexArray { indices: g.indices(1 + (round % 7), 0) });
        assert_eq!(cache.max_index(&a), scan(&a.indices));
        seen.push(Arc::as_ptr(&a));
        drop(a);
        let b = Arc::new(IndexArray { indices: g.indices(1 + (round % 5), 50) });
        assert_eq!(cache.max_index(&b), scan(&b.indices), "round {round}");
    }
}

/// More arrays than the cache has room for: evicted ones are scanned again, never misread.
#[test]
fn colliding_arrays_keep_their_own_bounds() {
    let mut cache = IndexBoundsCache::default();
    let mut g = Lcg(99);
    let arrays: Vec<_> = (0..10_000)
        .map(|i| Arc::new(IndexArray { indices: g.indices(1 + i % 9, 1 + (i % 4000).trunc::<u32>()) }))
        .collect();
    for _ in 0..2 {
        for a in &arrays {
            assert_eq!(cache.max_index(a), scan(&a.indices));
        }
    }
}

/// With the bound, the primitives drawn (and the exact index slices handed to the driver) are the
/// same as with a full scan of each primitive, for every vertex count, including primitives that
/// leave the array, overflow, are empty, or name a missing vertex.
#[test]
fn prim_selection_matches_the_full_scan() {
    let mut cache = IndexBoundsCache::default();
    let mut g = Lcg(0xbeef);
    for indices in sample_arrays() {
        let a = Arc::new(IndexArray { indices });
        let len = a.indices.len().try_into().unwrap_or(u32::MAX);
        let max = scan(&a.indices).map_or(0, usize::from);
        let mut prims = vec![
            PrimitiveData { prim_type: 0, first: 0, count: len },
            PrimitiveData { prim_type: 0, first: 0, count: 0 },
            PrimitiveData { prim_type: 0, first: len, count: 0 },
            PrimitiveData { prim_type: 0, first: len, count: 1 },
            PrimitiveData { prim_type: 0, first: u32::MAX, count: u32::MAX },
            PrimitiveData { prim_type: 0, first: 1, count: u32::MAX },
            PrimitiveData { prim_type: 0, first: 0, count: len.saturating_add(1) },
        ];
        for _ in 0..40 {
            let first = g.below(len.saturating_add(2));
            let count = g.below(len.saturating_add(2) - first.min(len));
            prims.push(PrimitiveData { prim_type: 4, first, count });
        }
        for vertices in [0, 1, 2, 3, 300, max, max + 1, max + 2, 65_535, 65_536, usize::MAX] {
            let bound = cache.max_index(&a);
            for p in &prims {
                assert_eq!(
                    ident(indexed_prim_indices(&a.indices, p, vertices, bound)),
                    ident(reference_prim(&a.indices, p, vertices)),
                    "len {len}, vertices {vertices}, prim {p:?}"
                );
            }
        }
    }
}

fn mesh_with(indices: Vec<u16>, vertices: u16) -> ModelMesh {
    let stride = graphic::simgl_help::vertex_format::standard_vf_stride(2).cast_unsigned() as usize;
    let count = u32::try_from(indices.len()).unwrap();
    ModelMesh {
        vertices: Some(Arc::new(VertexArray {
            format: 2,
            stride: u16::try_from(stride).unwrap(),
            count: vertices,
            data: vec![0; stride * usize::from(vertices)],
            bbox: BoundingBox::EMPTY,
        })),
        indices: Some(Arc::new(IndexArray { indices })),
        prims: Some(Arc::new(PrimitiveArray {
            prims: vec![
                PrimitiveData { prim_type: 4, first: 0, count },
                PrimitiveData { prim_type: 4, first: 0, count: count / 2 },
            ],
        })),
    }
}

/// `render_mesh` scans a mesh's index array on its first draw only, and still records the
/// array as the current index buffer on every draw.
#[test]
fn render_mesh_scans_each_index_array_once() {
    let c = DrawContext::new();
    *c.driver.borrow_mut() = Some(graphic::wgpu_driver::WgpuDriver::new_null_ready(64, 64));
    let good = mesh_with(vec![0, 1, 2, 2, 1, 0], 3);
    let bad = mesh_with(vec![0, 1, 2, 2, 1, 7], 3);
    for _ in 0..10 {
        c.render_mesh(&good);
        assert_eq!(c.index_buffer.get(), good.indices.as_ref().unwrap().indices.as_ptr());
        c.render_mesh(&bad);
        assert_eq!(c.index_buffer.get(), bad.indices.as_ref().unwrap().indices.as_ptr());
    }
    assert_eq!(c.index_bounds.borrow().misses(), 2);
}
