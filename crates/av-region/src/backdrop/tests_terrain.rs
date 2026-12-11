//! Boundary tests for the terrain record decoders that turn a neighbouring city's save into the backdrop's height
//! field: the regional header, the terrain size and height range, the altitude grid, the stored border strips and
//! the surface water. Every decoder must refuse a damaged record instead of panicking or allocating what a corrupt
//! count asks for, because the backdrop reads whatever save sits next to the active city.

use super::snapshot::{RegionRect, TerrainGrid};
use super::terrain::{build_grid, parse_altitudes, parse_edge, parse_regional_header, parse_terrain_misc, parse_water};

/// A little-endian record under construction.
#[derive(Default, Clone)]
struct Rec(Vec<u8>);

impl Rec {
    fn u16(mut self, v: u16) -> Rec {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn u32(mut self, v: u32) -> Rec {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn i32(mut self, v: i32) -> Rec {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn f32(mut self, v: f32) -> Rec {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn f32s(self, vs: &[f32]) -> Rec {
        vs.iter().fold(self, |r, v| r.f32(*v))
    }
    fn bytes(mut self, b: &[u8]) -> Rec {
        self.0.extend_from_slice(b);
        self
    }
}

/// A regional header record: a leading u16, the version, then the rectangle.
fn header(version: u16, rect: [i32; 4]) -> Vec<u8> {
    Rec::default().u16(1).u16(version).i32(rect[0]).i32(rect[1]).i32(rect[2]).i32(rect[3]).0
}

/// A terrain misc record: version 2, the vertex counts, an unused i32 and the height range.
fn misc(vx: u32, vz: u32, min: f32, max: f32) -> Vec<u8> {
    Rec::default().u16(2).u32(vx).u32(vz).i32(-1).f32(min).f32(max).0
}

/// A water record of `depths.len()` 32-byte entries whose first float is the depth.
fn water(version: u16, depths: &[f32]) -> Vec<u8> {
    let mut r = Rec::default().u16(version).u32(u32::try_from(depths.len()).unwrap());
    for d in depths {
        r = r.f32(*d).bytes(&[0xab; 28]);
    }
    r.0
}

/// Behaviour: every regional header version from 0 to 13 is read; 14 and above are refused.
/// Why: version 13 is the newest the game writes; a later one has a layout this decoder does not know.
#[test]
fn regional_header_accepts_versions_up_to_13() {
    let want = RegionRect { tile_x: 2, tile_y: 3, size_x: 1, size_y: 4 };
    for v in 0..=13 {
        assert_eq!(parse_regional_header(&header(v, [2, 3, 1, 4])), Some(want), "version {v}");
    }
    for v in [14, 15, 0x100, u16::MAX] {
        assert_eq!(parse_regional_header(&header(v, [2, 3, 1, 4])), None, "version {v}");
    }
}

/// Behaviour: a rectangle with a zero or negative width or height is refused, a negative position is kept, and the
/// giant 16x16 rectangle is read as is.
/// Why: the backdrop sizes its mesh from the rectangle; an empty one would divide by zero, while a city above or
/// left of the region origin is legal and a giant city covers the whole region.
#[test]
fn regional_header_rejects_empty_rectangles_and_keeps_negative_positions() {
    for rect in [[0, 0, 0, 1], [0, 0, 1, 0], [0, 0, -1, 4], [0, 0, 4, -1], [0, 0, i32::MIN, i32::MIN]] {
        assert_eq!(parse_regional_header(&header(13, rect)), None, "{rect:?}");
    }
    assert_eq!(
        parse_regional_header(&header(13, [-3, -7, 1, 1])),
        Some(RegionRect { tile_x: -3, tile_y: -7, size_x: 1, size_y: 1 })
    );
    assert_eq!(
        parse_regional_header(&header(13, [0, 0, 16, 16])),
        Some(RegionRect { tile_x: 0, tile_y: 0, size_x: 16, size_y: 16 })
    );
}

/// Behaviour: every truncation of a regional header is refused; bytes after the rectangle are ignored.
/// Why: the decoder reads only the head of the record, so the rest of a long record must not matter, but a short
/// one must never be read past its end.
#[test]
fn regional_header_rejects_truncation_and_ignores_trailing_bytes() {
    let full = header(13, [1, 1, 2, 2]);
    for n in 0..full.len() {
        assert_eq!(parse_regional_header(&full[..n]), None, "{n} bytes");
    }
    let mut long = full.clone();
    long.extend_from_slice(&[0xff; 64]);
    assert_eq!(parse_regional_header(&long), parse_regional_header(&full));
}

/// Behaviour: the terrain misc record must be version 2.
/// Why: other versions store different fields; reading them as vertex counts would size the grid from garbage.
#[test]
fn terrain_misc_requires_version_2() {
    let mut b = misc(65, 65, 0.0, 10.0);
    assert!(parse_terrain_misc(&b).is_some());
    for v in [0u16, 1, 3, u16::MAX] {
        b[..2].copy_from_slice(&v.to_le_bytes());
        assert_eq!(parse_terrain_misc(&b), None, "version {v}");
    }
}

/// Behaviour: vertex counts from 2 to 4097 a side are accepted; 0, 1, 4098 and `u32::MAX` are refused, on either
/// side independently.
/// Why: a terrain needs at least one quad, and the upper bound stops a corrupt count from driving a huge
/// allocation while staying far above a 512-cell giant city (513 vertices).
#[test]
fn terrain_misc_vertex_count_bounds() {
    for ok in [2u32, 65, 129, 257, 513, 4097] {
        assert_eq!(parse_terrain_misc(&misc(ok, ok, 0.0, 1.0)).map(|m| (m.0, m.1)), Some((ok as usize, ok as usize)));
        assert!(parse_terrain_misc(&misc(ok, 2, 0.0, 1.0)).is_some());
        assert!(parse_terrain_misc(&misc(2, ok, 0.0, 1.0)).is_some());
    }
    for bad in [0u32, 1, 4098, 0x8000_0000, u32::MAX] {
        assert_eq!(parse_terrain_misc(&misc(bad, 65, 0.0, 1.0)), None, "vx {bad}");
        assert_eq!(parse_terrain_misc(&misc(65, bad, 0.0, 1.0)), None, "vz {bad}");
    }
}

/// Behaviour: the height range comes back exactly as stored, including heights below sea level and a range whose
/// minimum is above its maximum; the unused i32 between the counts and the range is skipped.
/// Why: the decoder does not reinterpret the range; the backdrop shader takes it as stored.
#[test]
fn terrain_misc_keeps_the_stored_height_range() {
    assert_eq!(parse_terrain_misc(&misc(129, 65, -40.5, 1200.25)), Some((129, 65, -40.5, 1200.25)));
    assert_eq!(parse_terrain_misc(&misc(2, 2, 300.0, 100.0)), Some((2, 2, 300.0, 100.0)));
    let full = misc(129, 129, 1.0, 2.0);
    for n in 0..full.len() {
        assert_eq!(parse_terrain_misc(&full[..n]), None, "{n} bytes");
    }
}

/// Behaviour: the altitude record must be version 2 and hold at least `vx * vz` floats, read in row-major order;
/// extra bytes after the grid are ignored.
/// Why: the grid is indexed `vx * z + x`; a record one float short must be refused rather than read past its end.
#[test]
fn altitudes_require_version_2_and_a_full_grid() {
    let heights: Vec<f32> = (0..6).map(|i| i as f32 * 10.0 - 5.0).collect();
    let b = Rec::default().u16(2).f32s(&heights).0;
    assert_eq!(parse_altitudes(&b, 3, 2), Some(heights.clone()));
    assert_eq!(parse_altitudes(&b, 2, 3), Some(heights.clone()), "only the product matters");
    assert_eq!(parse_altitudes(&b[..b.len() - 1], 3, 2), None);
    assert_eq!(parse_altitudes(&b[..b.len() - 4], 3, 2), None);
    let mut long = b.clone();
    long.extend_from_slice(&[0; 8]);
    assert_eq!(parse_altitudes(&long, 3, 2), Some(heights));
    let mut v1 = b.clone();
    v1[..2].copy_from_slice(&1u16.to_le_bytes());
    assert_eq!(parse_altitudes(&v1, 3, 2), None);
    assert_eq!(parse_altitudes(&[], 2, 2), None);
}

/// Behaviour: the largest grid the misc record allows (4097 x 4097) over a short record fails at once.
/// Why: the decoder checks the length before it collects the floats, so a damaged save never allocates the
/// 67 MB the counts ask for.
#[test]
fn altitudes_of_the_largest_grid_over_a_short_record_fail_fast() {
    let b = Rec::default().u16(2).f32s(&[1.0; 16]).0;
    assert_eq!(parse_altitudes(&b, 4097, 4097), None);
}

/// Behaviour: an edge record is version 1, a count and that many floats; a zero count gives an empty strip, a count
/// past the data or a huge count is refused, and any other version is refused.
/// Why: the edge strips stitch a neighbour's border to the active city; a bad strip must be dropped, not invented.
#[test]
fn edge_record_bounds() {
    assert_eq!(parse_edge(&Rec::default().u16(1).u32(0).0), Some(Vec::new()));
    assert_eq!(parse_edge(&Rec::default().u16(1).u32(3).f32s(&[1.0, -2.0, 3.5]).0), Some(vec![1.0, -2.0, 3.5]));
    assert_eq!(parse_edge(&Rec::default().u16(1).u32(4).f32s(&[1.0, 2.0, 3.0]).0), None);
    assert_eq!(parse_edge(&Rec::default().u16(1).u32(u32::MAX).f32s(&[1.0]).0), None);
    for v in [0u16, 2, u16::MAX] {
        assert_eq!(parse_edge(&Rec::default().u16(v).u32(1).f32(1.0).0), None, "version {v}");
    }
    assert_eq!(parse_edge(&Rec::default().u16(1).0), None, "no count");
    assert_eq!(parse_edge(&[]), None);
}

/// Behaviour: water records of version 0 and 1 are read, version 2 and above are refused; each 32-byte entry gives
/// its first float as the depth and the other 28 bytes are skipped.
/// Why: the backdrop only draws the depth; the rest of each entry is the game's own water bookkeeping.
#[test]
fn water_record_versions_and_entry_layout() {
    let depths = [0.0, 3.5, -1.0, 12.25];
    assert_eq!(parse_water(&water(0, &depths)), Some(depths.to_vec()));
    assert_eq!(parse_water(&water(1, &depths)), Some(depths.to_vec()));
    assert_eq!(parse_water(&water(1, &[])), Some(Vec::new()));
    for v in [2u16, 3, u16::MAX] {
        assert_eq!(parse_water(&water(v, &depths)), None, "version {v}");
    }
}

/// Behaviour: a water record whose count asks for more entries than it holds is refused, including a huge count
/// and a record one byte short; extra bytes after the entries are ignored.
/// Why: the count is checked against the remaining bytes before the depth list is allocated.
#[test]
fn water_record_count_is_checked_before_allocating() {
    let full = water(1, &[1.0, 2.0]);
    assert_eq!(parse_water(&full[..full.len() - 1]), None);
    let mut huge = full.clone();
    huge[2..6].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(parse_water(&huge), None);
    let mut three = full.clone();
    three[2..6].copy_from_slice(&3u32.to_le_bytes());
    assert_eq!(parse_water(&three), None);
    let mut long = full.clone();
    long.extend_from_slice(&[0; 31]);
    assert_eq!(parse_water(&long), Some(vec![1.0, 2.0]));
    assert_eq!(parse_water(&[1, 0]), None, "no count");
}

/// Behaviour: the assembled grid carries the counts, the height range, the heights, the four strips and the water
/// exactly as decoded.
/// Why: `build_grid` is the only place the decoded records meet; nothing may be reordered there.
#[test]
fn build_grid_carries_every_decoded_record() {
    let edges = [Some(vec![1.0]), None, Some(vec![2.0, 3.0]), None];
    let g = build_grid((3, 2, -1.0, 9.0), vec![0.0; 6], edges.clone(), vec![0.5]);
    assert_eq!(
        g,
        TerrainGrid {
            vx: 3,
            vz: 2,
            min_height: -1.0,
            max_height: 9.0,
            heights: vec![0.0; 6],
            edges,
            water_depth: vec![0.5]
        }
    );
}

/// Behaviour: on a rectangular grid (4 x 3 vertices) the four border strips come from column 0 (west), row 0
/// (north), the last column (east) and the last row (south).
/// Why: rectangular giant cities have unequal sides; a strip taken from the wrong axis would have the wrong
/// length and stitch the neighbour's border to the wrong edge.
#[test]
fn rectangular_grid_border_strips_follow_their_edges() {
    // heights[vx * z + x] = 10 * z + x.
    let heights: Vec<f32> = (0..3).flat_map(|z| (0..4).map(move |x| (10 * z + x) as f32)).collect();
    let b = Rec::default().u16(2).f32s(&heights).0;
    let m = parse_terrain_misc(&misc(4, 3, 0.0, 23.0)).unwrap();
    let g = build_grid(m, parse_altitudes(&b, m.0, m.1).unwrap(), Default::default(), Vec::new());
    assert_eq!(g.edge_from_grid(0), vec![0.0, 10.0, 20.0]);
    assert_eq!(g.edge_from_grid(1), vec![0.0, 1.0, 2.0, 3.0]);
    assert_eq!(g.edge_from_grid(2), vec![3.0, 13.0, 23.0]);
    assert_eq!(g.edge_from_grid(3), vec![20.0, 21.0, 22.0, 23.0]);
    // A stored strip for the north edge reads back equal to the grid's own border.
    let north = Rec::default().u16(1).u32(4).f32s(&g.edge_from_grid(1)).0;
    assert_eq!(parse_edge(&north).unwrap(), g.edge_from_grid(1));
}
