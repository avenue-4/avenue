//! The bulk colour and alpha fills of the surface drawing against the vertex-by-vertex loops they replace.
//!
//! Every test fills the same starting points twice, once with the loop the view used to run (each vertex read
//! through `vertex_record` with its seamless colour, or through `texture_alpha_at`) and once with the bulk fill on
//! one thread and on eight, and asserts every point equal bit for bit: position, all four colour bytes, texture
//! coordinates and scales. The last tests count the calling thread's heap allocations ([`CountingAllocator`]), which
//! a deterministic run must not change.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ops::Range;

use super::*;
use crate::terrain::{TVertex, Terrain, TerrainApron};

thread_local! {
    /// The heap allocations this thread has made so far ([`CountingAllocator`]).
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

/// The allocator of this crate's unit tests: the system's, counting each thread's allocations, as the test kernel's
/// arena fingerprints the game thread's ([`allocations_during`]).
struct CountingAllocator;

// SAFETY: every call goes to the system allocator unchanged; the counter is a const thread-local, which never
// allocates, and is skipped while the thread's locals are torn down.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
        // SAFETY: the caller keeps `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
        // SAFETY: the caller keeps `GlobalAlloc::alloc_zeroed`'s contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
        // SAFETY: `ptr` came from this allocator (so from `System`) with `layout`; the caller keeps the contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from this allocator (so from `System`) with `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// The heap allocations the calling thread makes while `f` runs (other threads' are not counted).
fn allocations_during(f: impl FnOnce()) -> usize {
    let before = ALLOCATIONS.with(Cell::get);
    f();
    ALLOCATIONS.with(Cell::get) - before
}

/// A well-mixed 64-bit value from `i` (splitmix64), for vertex data with no pattern a fill could get right by chance.
fn mix(i: u64) -> u64 {
    let mut z = i.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The texture ids the layers draw from: small ids, the highest id, and ids sharing low bits.
const LAYER_TEXTURES: [u16; 6] = [1, 2, 3, 7, 0x1234, 0xffff];

/// The three layers of vertex `i`: from none to three textures, sometimes one texture twice (with two ratios),
/// sometimes a texture after an empty layer (which the scan must not reach), ratios above one byte included.
fn layers(i: u64) -> [[u16; 2]; 3] {
    let h = mix(i ^ 0x5eed);
    let texture = |k: u32| LAYER_TEXTURES[((h >> (k * 4)) % 6) as usize];
    let ratio = |k: u32| ((h >> (16 + k * 12)) & 0x3ff).trunc::<u16>();
    let (a, b, c) = (texture(0), texture(1), texture(2));
    match (h >> 60) % 6 {
        0 => [[0, ratio(0)], [0, ratio(1)], [0, ratio(2)]],
        1 => [[a, ratio(0)], [0, ratio(1)], [0, 0]],
        2 => [[a, ratio(0)], [b, ratio(1)], [0, ratio(2)]],
        3 => [[a, ratio(0)], [b, ratio(1)], [c, ratio(2)]],
        4 => [[a, ratio(0)], [a, ratio(1)], [c, ratio(2)]],
        _ => [[a, ratio(0)], [0, ratio(1)], [c, ratio(2)]],
    }
}

/// A terrain of `vx` x `vz` vertices whose every record byte is mixed from the vertex index and `salt`.
fn terrain(vx: u32, vz: u32, salt: u64) -> Terrain {
    let t = Terrain::new();
    t.vert_count_x.set(vx);
    t.vert_count_z.set(vz);
    *t.vertices.borrow_mut() = (0..u64::from(vx) * u64::from(vz))
        .map(|i| {
            let h = mix(i ^ salt.rotate_left(17));
            TVertex {
                altitude: (h & 0xffff).trunc::<u16>().to_f32_lossy() * 0.25,
                normal_and_color: [
                    h.trunc::<u32>(),
                    (h >> 32).trunc::<u32>(),
                    mix(h).trunc::<u32>(),
                    (h >> 16).trunc::<u32>(),
                ],
                unknown_14: (h >> 48).trunc::<u16>(),
                land: layers(i ^ salt),
                flags: (h >> 7).trunc::<u16>(),
            }
        })
        .collect();
    t
}

/// Gives `t` seamless colours for every edge vertex but each seventh (corners always), and for a few interior vertices
/// (which no draw may show), and the apron that makes the open city's edge drawn with them while the horizon is.
fn add_seam(t: &Terrain) {
    let (vx, vz) = (t.vert_count_x.get() as usize, t.vert_count_z.get() as usize);
    let mut table = std::collections::BTreeMap::new();
    for i in 0..vx * vz {
        let (x, z) = (i % vx, i / vx);
        let edge = x == 0 || x + 1 == vx || z == 0 || z + 1 == vz;
        let corner = (x == 0 || x + 1 == vx) && (z == 0 || z + 1 == vz);
        if (edge && (i % 7 != 3 || corner)) || i % 97 == 50 {
            let b = mix(i as u64 ^ 0xc0_10a5).to_le_bytes();
            table.insert(i, [b[0], b[1], b[2], b[3], b[4], b[5]]);
        }
    }
    *t.seam_colours.borrow_mut() = Some(table);
    *t.seam_apron.borrow_mut() = Some(TerrainApron { east: vec![1.0; vz.max(1)], ..TerrainApron::default() });
    t.render_only.set(false);
}

/// `n` points whose every byte is distinct from the colours and alphas a fill writes, so a point a fill must leave
/// alone shows when it is touched.
fn points(n: usize) -> Vec<ViewPoint> {
    (0..n)
        .map(|i| {
            let h = mix(i as u64 ^ 0x9017);
            let b = h.to_le_bytes();
            ViewPoint {
                x: i.to_f32_lossy(),
                y: (h & 0xfff).to_f32_lossy(),
                z: -(i.to_f32_lossy()),
                color: [b[0], b[1], b[2], b[3]],
                u: (b[4]).to_f32_lossy() * 0.5,
                v: (b[5]).to_f32_lossy() * 0.25,
                scale_x: (h >> 32).trunc::<u32>(),
                scale_y: h.trunc::<u32>(),
            }
        })
        .collect()
}

/// The bits of every field of a point.
fn bits(p: &ViewPoint) -> [u32; 8] {
    [
        p.x.to_bits(),
        p.y.to_bits(),
        p.z.to_bits(),
        u32::from_le_bytes(p.color),
        p.u.to_bits(),
        p.v.to_bits(),
        p.scale_x,
        p.scale_y,
    ]
}

/// Asserts two point arrays equal bit for bit, naming the first point that differs.
fn assert_same(got: &[ViewPoint], want: &[ViewPoint], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}: point count");
    if let Some(i) = got.iter().zip(want).position(|(a, b)| bits(a) != bits(b)) {
        panic!("{what}: point {i} differs: got {:?}, want {:?}", got[i], want[i]);
    }
}

/// The view's colour copy as it was: every vertex of the draw rows and columns read through `vertex_record`, three
/// bytes from `off` copied into its point, the indices computed in `i32` from the view's vertex count along X.
fn legacy_copy_vertex_colors(
    terrain: &dyn TerrainRenderTerrain,
    vx: i32,
    (row_start, row_end): (i32, i32),
    (c0, c1): (i32, i32),
    off: usize,
    pts: &mut [ViewPoint],
) {
    let mut row = row_start;
    while row < row_end {
        let base = vx * row;
        if base + c0 < c1 + base {
            for i in (base + c0)..(base + c1) {
                let rec = terrain.vertex_record(i64::from(i));
                pts[i.wrap::<usize>()].color[0] = rec[off];
                pts[i.wrap::<usize>()].color[1] = rec[off + 1];
                pts[i.wrap::<usize>()].color[2] = rec[off + 2];
            }
        }
        row += 1;
    }
}

/// The surface drawing's span alpha loop as it was: the alpha of `tex` at vertices `c0 + base ..= c1 + base` and the
/// same columns one row up, vertex by vertex through `texture_alpha_at`.
fn legacy_span_alpha(
    terrain: &dyn TerrainViewTerrain,
    pts: &mut [ViewPoint],
    tex: u32,
    c0: i32,
    c1: i32,
    base: i32,
    vx: i32,
) {
    let mut i = c0 + base;
    let end = c1 + base;
    while i <= end {
        let j = i + vx;
        let a = texture_alpha_at(terrain, i64::from(i), tex);
        let b = texture_alpha_at(terrain, i64::from(j), tex);
        pts[i.wrap::<usize>()].color[3] = a;
        pts[j.wrap::<usize>()].color[3] = b;
        i += 1;
    }
}

/// Turns the open city's seamless edge on for the guards' life (a live run with the horizon drawn).
fn seam_drawn() -> (framework::clock::ThreadDeterministic, crate::horizon_rules::test_lock::Held) {
    (framework::clock::deterministic_on_this_thread(false), crate::horizon_rules::test_lock::horizon_on())
}

/// Fills `rect` of `t` with both colour sets through the old loop and through the bulk fill on one and eight threads
/// and through the trait's fill (the pool's own thread count), and asserts every point the same.
fn check_colours(t: &Terrain, rect: &PointRect, what: &str) {
    let n = t.vertices.borrow().len().max(rect.stride * rect.rows.end);
    let start = points(n);
    for colours in [VertexColours::Haze, VertexColours::Diffuse] {
        let mut want = start.clone();
        legacy_copy_vertex_colors(
            t,
            rect.stride.trunc::<i32>(),
            (rect.rows.start.trunc::<i32>(), rect.rows.end.trunc::<i32>()),
            (rect.cols.start.trunc::<i32>(), rect.cols.end.trunc::<i32>()),
            colours.record_offset(),
            &mut want,
        );
        for threads in [1, 8] {
            let mut got = start.clone();
            t.fill_vertex_colours_with(threads, colours, rect, &mut got);
            assert_same(&got, &want, &format!("{what} {colours:?} on {threads} threads"));
        }
        let mut got = start.clone();
        TerrainRenderTerrain::fill_vertex_colours(t, colours, rect, &mut got);
        assert_same(&got, &want, &format!("{what} {colours:?} through the trait"));
        let mut got = start.clone();
        fill_vertex_colours_per_vertex(t, colours, rect, &mut got);
        assert_same(&got, &want, &format!("{what} {colours:?} vertex by vertex"));
    }
}

/// The whole grid, an inner rectangle at an offset, one row, one column, the first and last rows, and the last
/// column, of a `vx` x `vz` grid.
fn rects(vx: usize, vz: usize) -> Vec<(PointRect, &'static str)> {
    let r = |rows: Range<usize>, cols: Range<usize>| PointRect { stride: vx, rows, cols };
    vec![
        (r(0..vz, 0..vx), "whole grid"),
        (r(vz / 5..vz - vz / 7, vx / 3..vx - 2), "inner rect"),
        (r(vz / 2..vz / 2 + 1, 0..vx), "one row"),
        (r(0..vz, vx / 2..vx / 2 + 1), "one column"),
        (r(0..1, 0..vx), "first row"),
        (r(vz - 1..vz, 1..vx), "last row"),
        (r(0..vz, vx - 1..vx), "last column"),
    ]
}

/// Behaviour: on the vanilla city sizes (64, 128 and 256 cells square), the bulk colour fill writes every point of
/// the whole grid and of offset rectangles exactly as the old vertex-by-vertex copy, seamless edge colours included,
/// on one thread and on eight. Why: the fill only moves the reads out of the per-vertex loop; a single byte of
/// difference would change what the original draws.
#[test]
fn colour_fill_matches_the_per_vertex_copy_on_vanilla_cities() {
    let _seam = seam_drawn();
    for cells in [64u32, 128, 256] {
        let t = terrain(cells + 1, cells + 1, u64::from(cells));
        add_seam(&t);
        for (rect, what) in rects(cells as usize + 1, cells as usize + 1) {
            check_colours(&t, &rect, &format!("{cells} cells, {what}"));
        }
    }
}

/// Behaviour: on a rectangular giant city (640 x 384 cells), the bulk colour fill writes every point exactly as the
/// old copy, for the whole grid and offset rectangles, with and without the seamless edge drawn. Why: a rectangular
/// grid is where a row/column mix-up in the banding or the edge test would show.
#[test]
fn colour_fill_matches_the_per_vertex_copy_on_a_rectangular_large_city() {
    let (vx, vz) = (641u32, 385u32);
    let t = terrain(vx, vz, 640);
    for (rect, what) in rects(vx as usize, vz as usize) {
        check_colours(&t, &rect, &format!("640x384 no seam, {what}"));
    }
    let _seam = seam_drawn();
    add_seam(&t);
    let offset = PointRect { stride: vx as usize, rows: 37..311, cols: 129..600 };
    check_colours(&t, &offset, "640x384 seam, offset sub-rect");
    for (rect, what) in rects(vx as usize, vz as usize) {
        check_colours(&t, &rect, &format!("640x384 seam, {what}"));
    }
}

/// Behaviour: on a whole region drawn as one city (1024 x 1024 cells), the bulk colour fill writes every point
/// exactly as the old copy, seamless edge included, for the whole grid and an offset rectangle. Why: this is the
/// size the bulk fill exists for, and the one most often split across threads.
#[test]
fn colour_fill_matches_the_per_vertex_copy_on_a_whole_region() {
    let _seam = seam_drawn();
    let v = 1025u32;
    let t = terrain(v, v, 1024);
    add_seam(&t);
    check_colours(&t, &PointRect { stride: v as usize, rows: 0..v as usize, cols: 0..v as usize }, "1024 whole grid");
    check_colours(&t, &PointRect { stride: v as usize, rows: 200..901, cols: 3..1000 }, "1024 offset sub-rect");
}

/// Behaviour: the seamless colour of a vertex in a fill is the one [`Terrain::drawn_seam_colour`] answers, for
/// every vertex of grids one vertex wide, one vertex deep, one vertex, two by two and seven by five: a corner (on both
/// an X and a Z edge) and every other edge vertex in the table take their seamless colour, an interior vertex never
/// does even when the table holds it. Out of the live horizon (deterministic run, thumbnail, mod off, an empty table)
/// every vertex draws its stored colour. Why: the seam only changes how the open city's edge is drawn beside its
/// neighbours; anywhere else the colours must be the original's.
#[test]
fn colour_fill_follows_the_seam_edge_and_corner_rules() {
    for (vx, vz) in [(1u32, 4u32), (4, 1), (1, 1), (2, 2), (7, 5), (3, 9)] {
        let t = terrain(vx, vz, u64::from(vx * 31 + vz));
        // Every vertex in the table, interior ones too.
        let table: std::collections::BTreeMap<usize, [u8; 6]> =
            (0..(vx * vz) as usize).map(|i| (i, [i.trunc(), 0x11, 0x22, 0x33, 0x44, i.trunc::<u8>() ^ 0xff])).collect();
        *t.seam_colours.borrow_mut() = Some(table.clone());
        *t.seam_apron.borrow_mut() = Some(TerrainApron { west: vec![0.0; vz as usize], ..TerrainApron::default() });
        let whole = PointRect { stride: vx as usize, rows: 0..vz as usize, cols: 0..vx as usize };
        {
            let _seam = seam_drawn();
            let seam_table = t.seam_colours.borrow();
            let seam = t.drawn_seam(seam_table.as_ref()).expect("the seam is drawn");
            let stepped: Vec<_> = seam.colours_from(0).take((vx * vz) as usize).collect();
            for i in 0..(vx * vz) as usize {
                let (x, z) = (i % vx as usize, i / vx as usize);
                let edge = x == 0 || x + 1 == vx as usize || z == 0 || z + 1 == vz as usize;
                assert_eq!(t.drawn_seam_colour(i), edge.then(|| table[&i]), "{vx}x{vz} vertex ({x}, {z})");
                assert_eq!(seam.colour(i), t.drawn_seam_colour(i), "{vx}x{vz} vertex ({x}, {z}) one by one");
                assert_eq!(stepped[i], t.drawn_seam_colour(i), "{vx}x{vz} vertex ({x}, {z}) stepped");
                // Stepping from any vertex lands on the same answers.
                assert_eq!(seam.colours_from(i).next().flatten(), t.drawn_seam_colour(i));
            }
            drop(seam_table);
            check_colours(&t, &whole, &format!("{vx}x{vz} seam drawn"));
        }
        for scope in ["deterministic", "thumbnail", "empty table"] {
            let _seam = seam_drawn();
            let _guard: Box<dyn std::any::Any> = match scope {
                "deterministic" => Box::new(framework::clock::deterministic_on_this_thread(true)),
                "thumbnail" => Box::new(framework::extension::render_scope::ThumbnailScope::enter()),
                _ => {
                    *t.seam_colours.borrow_mut() = Some(std::collections::BTreeMap::new());
                    Box::new(())
                }
            };
            assert!(t.drawn_seam(t.seam_colours.borrow().as_ref()).is_none(), "{vx}x{vz} {scope}: no seam is drawn");
            check_colours(&t, &whole, &format!("{vx}x{vz} {scope}"));
            let mut got = points(whole.len());
            t.fill_vertex_colours_with(8, VertexColours::Diffuse, &whole, &mut got);
            for (i, p) in got.iter().enumerate() {
                let stored = t.vertices.borrow()[i].colour_record();
                assert_eq!(p.color[..3], stored[..3], "{vx}x{vz} {scope}: vertex {i} draws its stored colour");
            }
            *t.seam_colours.borrow_mut() = Some(table.clone());
        }
    }
}

/// Behaviour: a view whose vertex count along X is not the terrain's reads vertex `row * stride + col` for point
/// `row * stride + col` and tests the seam edge on the terrain's own grid, exactly as the old copy; columns reaching
/// past the stride (rows overlapping) fill one row after the other with the same result. Empty rectangles touch
/// nothing. Why: the fill must keep the old copy's indexing in every case, not just the usual one.
#[test]
fn colour_fill_keeps_the_old_indexing_for_any_stride() {
    let _seam = seam_drawn();
    let t = terrain(65, 65, 9);
    add_seam(&t);
    check_colours(&t, &PointRect { stride: 64, rows: 0..60, cols: 0..64 }, "stride 64 on 65 wide");
    check_colours(&t, &PointRect { stride: 64, rows: 3..50, cols: 10..70 }, "columns past the stride");
    check_colours(&t, &PointRect { stride: 65, rows: 7..7, cols: 0..65 }, "no rows");
    check_colours(&t, &PointRect { stride: 65, rows: 0..65, cols: 9..9 }, "no columns");
    let start = points(65 * 65);
    let mut got = start.clone();
    t.fill_vertex_colours_with(
        8,
        VertexColours::Haze,
        &PointRect { stride: 65, rows: Range { start: 4, end: 2 }, cols: 0..65 },
        &mut got,
    );
    assert_same(&got, &start, "rows backwards");
}

/// Behaviour: the bulk alpha of every texture (absent ones, texture 0, ids past 16 bits included) at every vertex of
/// runs of every length (whole rows, parts of rows, one vertex, none, the whole grid at once) is the alpha
/// `texture_alpha_at` reads vertex by vertex, on one thread and on eight. Why: each span's alpha is drawn as written.
#[test]
fn alpha_fill_matches_texture_alpha_at() {
    let textures = [0u32, 1, 2, 3, 7, 0x1234, 0xffff, 0x1_0001, 0xdead_beef];
    for (vx, vz) in [(65usize, 65usize), (641, 385)] {
        let t = terrain(vx.trunc(), vz.trunc(), (vx * vz).wrap());
        let n = vx * vz;
        let start = points(n);
        let mut runs = vec![(0, n), (0, 0), (n - 1, 1), (n / 2, 0), (vx * (vz - 1), vx)];
        for row in (0..vz).step_by(vz / 9) {
            runs.extend([(row * vx, vx), (row * vx + 3, vx / 2), (row * vx + vx - 1, 1)]);
        }
        for &texture in &textures {
            for &(first, len) in &runs {
                let mut want = start.clone();
                for (i, p) in want[first..first + len].iter_mut().enumerate() {
                    p.color[3] = texture_alpha_at(&t, (first + i).wrap::<i64>(), texture);
                }
                let what = format!("{vx}x{vz} texture {texture:#x} run {first}+{len}");
                for threads in [1, 8] {
                    let mut got = start.clone();
                    t.fill_texture_alpha_with(threads, texture, first, &mut got[first..first + len]);
                    assert_same(&got, &want, &format!("{what} on {threads} threads"));
                }
                let mut got = start.clone();
                TerrainViewTerrain::fill_texture_alpha(&t, texture, first, &mut got[first..first + len]);
                assert_same(&got, &want, &format!("{what} through the trait"));
                let mut got = start.clone();
                fill_texture_alpha_per_vertex(&t, texture, first, &mut got[first..first + len]);
                assert_same(&got, &want, &format!("{what} vertex by vertex"));
            }
        }
    }
}

/// Behaviour: a vertex's texture alpha is the low byte of the ratio of the first layer holding the texture; the scan
/// stops after the first empty layer (so a texture after it is not found, and texture 0 finds that empty layer); a
/// texture held twice answers the first layer's ratio; a texture no layer holds, or an id past 16 bits, answers 0.
/// Why: these are the layer rules of the original's surface drawing loop the bulk alpha must keep.
#[test]
fn texture_alpha_follows_the_layer_scan() {
    let vertex = |land: [[u16; 2]; 3]| TVertex { land, ..TVertex::default() };
    let cases: [([[u16; 2]; 3], u32, u8); 12] = [
        ([[0, 0x1ab], [0, 0x22], [0, 0x33]], 0, 0xab),
        ([[0, 0x1ab], [0, 0x22], [0, 0x33]], 5, 0),
        ([[5, 0x10], [6, 0x20], [7, 0x30]], 7, 0x30),
        ([[5, 0x10], [5, 0x20], [7, 0x30]], 5, 0x10),
        ([[5, 0x10], [0, 0x20], [7, 0x30]], 7, 0),
        ([[5, 0x10], [0, 0x20], [7, 0x30]], 0, 0x20),
        ([[5, 0x10], [6, 0x20], [7, 0x30]], 0, 0),
        ([[0xffff, 0x2ff], [6, 0x20], [7, 0x30]], 0xffff, 0xff),
        ([[0xffff, 0x2ff], [6, 0x20], [7, 0x30]], 0x1_ffff, 0),
        ([[5, 0x10], [6, 0x20], [0, 0x30]], 0, 0x30),
        ([[5, 0x100], [6, 0x20], [0, 0x30]], 5, 0),
        ([[5, 0x10], [6, 0x20], [7, 0x30]], 8, 0),
    ];
    let t = Terrain::new();
    t.vert_count_x.set(cases.len().trunc());
    t.vert_count_z.set(1);
    *t.vertices.borrow_mut() = cases.iter().map(|&(land, _, _)| vertex(land)).collect();
    for (i, &(land, texture, alpha)) in cases.iter().enumerate() {
        assert_eq!(vertex(land).texture_alpha(texture), alpha, "case {i}: {land:?} texture {texture:#x}");
        assert_eq!(texture_alpha_at(&t, i.wrap::<i64>(), texture), alpha, "case {i}: the per-vertex scan");
        let mut out = [ViewPoint::default()];
        t.fill_texture_alpha_with(8, texture, i, &mut out);
        assert_eq!(out[0].color[3], alpha, "case {i}: the bulk fill");
    }
}

/// Behaviour: an empty run, on a terrain with no vertex at all or at the end of a grid, writes nothing and reads
/// nothing. Why: an empty span (its last column before its first) draws nothing and must not fail.
#[test]
fn empty_alpha_runs_write_nothing() {
    let empty = Terrain::new();
    let mut none: [ViewPoint; 0] = [];
    empty.fill_texture_alpha_with(8, 1, 0, &mut none);
    TerrainViewTerrain::fill_texture_alpha(&empty, 1, 0, &mut none);
    let t = terrain(5, 5, 1);
    let start = points(25);
    let mut got = start.clone();
    t.fill_texture_alpha_with(8, 1, 25, &mut got[25..]);
    assert_same(&got, &start, "an empty run at the end");
}

/// Behaviour: the surface drawing's span alpha writes, through the terrain's bulk fill, the same points as the old
/// span loop: both vertex rows of a span, for empty spans (last column before the first), one-column spans, whole
/// rows and the last row pair. Why: the alpha written for a span is what its draw reads.
#[test]
fn span_alpha_matches_the_old_span_loop() {
    let (vx, vz) = (257i32, 257i32);
    let t = terrain(vx.cast_unsigned(), vz.cast_unsigned(), 77);
    let start = points((vx * vz).wrap());
    let spans = [(0, vx - 1), (10, 9), (5, 5), (0, 0), (vx - 1, vx - 1), (100, 200), (3, vx - 4)];
    for row in [0, 1, vz / 2, vz - 2] {
        for &(c0, c1) in &spans {
            for tex in [0u32, 1, 7, 0xffff] {
                let base = row * vx;
                let mut want = start.clone();
                legacy_span_alpha(&t, &mut want, tex, c0, c1, base, vx);
                let mut got = start.clone();
                write_span_alpha(&t, &mut got, tex, c0 + base, c1 + base, vx);
                assert_same(&got, &want, &format!("row {row} span {c0}..={c1} texture {tex:#x}"));
            }
        }
    }
}

/// Behaviour: the view's colour copy of the draw rows and columns (through the terrain's bulk fill, the pool's thread
/// count) leaves the shared points exactly as the old copy, for both passes, and an empty column range (no rows
/// drawn: first column past the last) touches nothing. Why: this is the call the surface drawing makes twice a frame.
#[test]
fn view_colour_copy_matches_the_old_copy() {
    let _seam = seam_drawn();
    let (vx, vz) = (129u32, 129u32);
    let t = terrain(vx, vz, 5);
    add_seam(&t);
    with_view_statics(|s| s.geom.size.vertex_count_x = vx);
    let start = points((vx * vz) as usize);
    let mut view = TerrainView3D::new();
    for (rows, cols) in [((0, 129), (0, 129)), ((12, 100), (7, 120)), ((5, 6), (0, 129)), ((0, 129), (129, 0))] {
        view.draw_rows.terrain_start = rows.0;
        view.draw_rows.terrain_end = rows.1;
        view.draw_rows.col_min = cols.0;
        view.draw_rows.col_max = cols.1;
        for colours in [VertexColours::Haze, VertexColours::Diffuse] {
            let mut want = start.clone();
            legacy_copy_vertex_colors(&t, vx.cast_signed(), rows, cols, colours.record_offset(), &mut want);
            *lock_points(&POINTS) = start.clone();
            view.copy_vertex_colors(&t, colours);
            let got = std::mem::take(&mut *lock_points(&POINTS));
            assert_same(&got, &want, &format!("rows {rows:?} cols {cols:?} {colours:?}"));
        }
    }
}

/// Behaviour: the row bands and run parts tile their range exactly once whatever the thread count, so each point has
/// one writer: every point of a rectangle is written once, every point outside it never. Why: the bulk fills are
/// only race-free and bit-exact if no two threads write one point and no point is skipped.
#[test]
fn bands_write_each_point_once() {
    let n = 50 * 40;
    for threads in [1, 2, 3, 7, 8, 64] {
        for rect in [
            PointRect { stride: 50, rows: 0..40, cols: 0..50 },
            PointRect { stride: 50, rows: 3..37, cols: 11..49 },
            PointRect { stride: 50, rows: 39..40, cols: 0..1 },
            PointRect { stride: 40, rows: 2..9, cols: 30..55 },
        ] {
            let writes: Vec<std::sync::atomic::AtomicU32> =
                (0..n).map(|_| std::sync::atomic::AtomicU32::new(0)).collect();
            let mut pts = points(n);
            bulk_fill::fill_rows(threads, &mut pts, &rect, |first, out| {
                for (i, p) in (first..).zip(out.iter_mut()) {
                    writes[i].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    p.color[3] = p.color[3].wrapping_add(1);
                }
            });
            let mut want = vec![0u32; n];
            for row in rect.rows.clone() {
                for col in rect.cols.clone() {
                    want[row * rect.stride + col] += 1;
                }
            }
            let got: Vec<u32> = writes.iter().map(|w| w.load(std::sync::atomic::Ordering::Relaxed)).collect();
            assert_eq!(got, want, "{threads} threads, {rect:?}");
        }
        let writes: Vec<std::sync::atomic::AtomicU32> = (0..n).map(|_| std::sync::atomic::AtomicU32::new(0)).collect();
        let mut pts = points(n);
        bulk_fill::fill_run(threads, 100, &mut pts[100..1900], |first, out| {
            for w in &writes[first..first + out.len()] {
                w.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        });
        for (i, w) in writes.iter().enumerate() {
            let want = u32::from((100..1900).contains(&i));
            assert_eq!(w.load(std::sync::atomic::Ordering::Relaxed), want, "{threads} threads, run point {i}");
        }
    }
}

/// Behaviour: out of a deterministic run a large fill uses the whole job pool and a small one the calling thread; in
/// a deterministic run every fill stays on the calling thread, whatever its size and the pool's thread count.
/// Why: the job pool is a live-only speed-up. Splitting a fill allocates its bands on the calling thread (the game
/// thread), so with `AVENUE_THREADS=8` the game thread allocated blocks that `AVENUE_THREADS=1` never does, and every later
/// object of a deterministic run sat at another address (`av_test --test determinism`, `# alloc after load`).
#[test]
fn deterministic_fills_stay_on_the_calling_thread() {
    {
        let _live = framework::clock::deterministic_on_this_thread(false);
        assert_eq!(fill_threads(PARALLEL_FILL_MIN_POINTS - 1), 1, "a small fill stays on the calling thread");
        assert_eq!(fill_threads(PARALLEL_FILL_MIN_POINTS), framework::threads::count(), "a large fill uses the pool");
    }
    let _deterministic = framework::clock::deterministic_on_this_thread(true);
    for points in [0, 1, PARALLEL_FILL_MIN_POINTS - 1, PARALLEL_FILL_MIN_POINTS, 1025 * 1025] {
        assert_eq!(fill_threads(points), 1, "a deterministic fill of {points} points");
    }
}

/// Behaviour: a fill on one thread makes no heap allocation: the row fill and the run fill, and in a deterministic run
/// the terrain's colour fills (seamless edge set up) and alpha fill of a whole region (1024 x 1024 cells).
/// Why: the test kernel's arena hands the game thread's blocks out in order and fingerprints their sizes; the
/// vertex-by-vertex loops these fills replace allocated nothing, so a deterministic run must allocate exactly as it
/// did before them, with any `AVENUE_THREADS`.
#[test]
fn one_thread_fills_allocate_nothing() {
    let v = 1025usize;
    let rect = PointRect { stride: v, rows: 0..v, cols: 0..v };
    let mut pts = points(v * v);
    let rows = allocations_during(|| {
        bulk_fill::fill_rows(1, &mut pts, &rect, |_, out| out.iter_mut().for_each(|p| p.color[0] ^= 1));
    });
    assert_eq!(rows, 0, "row fill on one thread");
    let run = allocations_during(|| {
        bulk_fill::fill_run(1, 0, &mut pts, |_, out| out.iter_mut().for_each(|p| p.color[3] ^= 1))
    });
    assert_eq!(run, 0, "run fill on one thread");
    let t = terrain(v.trunc::<u32>(), v.trunc::<u32>(), 1024);
    add_seam(&t);
    let _deterministic = framework::clock::deterministic_on_this_thread(true);
    // The colour fills ask the published rules whether the seam apron is on. The process makes that snapshot once, at
    // its first read (at boot in the game, long before a terrain is drawn); read it here so that one-time setup is
    // not counted against the fill when this test happens to be the first reader of its process.
    framework::extension::rules::with_current(|_| ());
    for colours in [VertexColours::Haze, VertexColours::Diffuse] {
        let n = allocations_during(|| TerrainRenderTerrain::fill_vertex_colours(&t, colours, &rect, &mut pts));
        assert_eq!(n, 0, "deterministic {colours:?} fill of a whole region");
    }
    let n = allocations_during(|| TerrainViewTerrain::fill_texture_alpha(&t, 1, 0, &mut pts));
    assert_eq!(n, 0, "deterministic alpha fill of a whole region");
}
