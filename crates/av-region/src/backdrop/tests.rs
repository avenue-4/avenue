use std::path::{Path, PathBuf};
use std::time::Instant;

use super::*;
use crate::backdrop::extract::{APP_LOAD_SAVE_VERSION_NO_RECORD, decode_stream, object_header_len};
use crate::backdrop::{occupants as occ, terrain};

fn fixture() -> Option<PathBuf> {
    // cargo test runs from the package directory.
    let p = Path::new("../../scenarios/fixtures/E2E-Big-City-10y.sc4").to_path_buf();
    p.exists().then_some(p)
}

#[test]
fn real_city_terrain_is_129_by_129() {
    let Some(path) = fixture() else { return };
    let start = Instant::now();
    let snap = extract_neighbor(&path, ExtractOptions { props: true, flora: true }).expect("extract");
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    println!("backdrop extract (props+flora) of {}: {ms:.1} ms", path.display());
    let t = &snap.terrain;
    assert_eq!((t.vx, t.vz), (129, 129));
    assert_eq!(t.heights.len(), 129 * 129);
    assert!(t.max_height >= t.min_height);
    assert!(snap.rect.size_x >= 1 && snap.rect.size_y >= 1);
    println!(
        "rect {:?}, buildings {}, props {}, flora {}, net quads {}, prebuilt {}, lot textures {}, skipped {}, water {}",
        snap.rect,
        snap.buildings.len(),
        snap.props.len(),
        snap.flora.len(),
        snap.net_quads.len(),
        snap.net_prebuilt.len(),
        snap.lot_tex.len(),
        snap.skipped_objects,
        t.water_depth.len()
    );
    assert!(!snap.buildings.is_empty());
    assert!(!snap.net_quads.is_empty());
    assert!(!snap.props.is_empty());
    assert!(!snap.flora.is_empty());
    assert_eq!(snap.skipped_objects, 0, "every object of the fixture decodes");
    for b in &snap.buildings {
        assert!(b.pos.iter().all(|v| v.is_finite()));
        assert!(b.bbox_min[0] <= b.bbox_max[0] && b.bbox_min[2] <= b.bbox_max[2]);
        assert_ne!(b.exemplar, ExemplarKey::default());
    }
    for q in &snap.net_quads {
        assert!(q.vertices.iter().all(|v| v.pos.iter().all(|p| p.is_finite())));
    }
}

#[test]
fn real_city_edge_records_match_grid_borders() {
    let Some(path) = fixture() else { return };
    let snap = extract_neighbor(&path, ExtractOptions::default()).expect("extract");
    let t = &snap.terrain;
    let mut checked = 0;
    for e in 0..4 {
        if let Some(edge) = &t.edges[e] {
            assert_eq!(*edge, t.edge_from_grid(e), "edge {e} matches the grid border");
            checked += 1;
        }
    }
    assert!(checked > 0, "the fixture stores edge records");
}

#[test]
fn optional_layers_are_skipped_unless_requested() {
    let Some(path) = fixture() else { return };
    let snap = extract_neighbor(&path, ExtractOptions::default()).expect("extract");
    assert!(snap.props.is_empty() && snap.flora.is_empty());
    assert!(!snap.buildings.is_empty());
}

#[test]
fn extraction_time_is_reported_for_core_layers() {
    let Some(path) = fixture() else { return };
    let start = Instant::now();
    let snap = extract_neighbor(&path, ExtractOptions::default()).expect("extract");
    println!("backdrop extract (core layers): {:.1} ms", start.elapsed().as_secs_f64() * 1000.0);
    assert!(!snap.net_quads.is_empty());
}

#[test]
fn cache_returns_same_snapshot_until_file_changes() {
    let Some(path) = fixture() else { return };
    let a = extract_neighbor_cached(&path, ExtractOptions::default()).unwrap();
    let b = extract_neighbor_cached(&path, ExtractOptions::default()).unwrap();
    assert!(std::sync::Arc::ptr_eq(&a, &b));
    let c = extract_neighbor_cached(&path, ExtractOptions { props: true, flora: false }).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&a, &c));
}

fn city(name: &str, x: i32, y: i32, w: i32, h: i32) -> CityRect {
    CityRect { path: PathBuf::from(name), x, y, w, h }
}

#[test]
fn ring_selects_mixed_sizes_and_groups_into_eight_sectors() {
    // Active city: 2x2 cells at (10, 10).
    let active = (10, 10, 2, 2);
    let cities = vec![
        city("self", 10, 10, 2, 2),
        city("n", 10, 8, 1, 2),
        city("ne", 12, 9, 1, 1),
        city("e", 12, 10, 4, 2),
        city("se", 12, 12, 1, 1),
        city("s", 10, 12, 2, 1),
        city("sw", 9, 12, 1, 1),
        city("w", 9, 10, 1, 1),
        city("nw", 9, 9, 1, 1),
        city("far", 40, 40, 1, 1),
        city("giant", 13, 12, 8, 8),
    ];
    let picked = select_neighbors(active, 1, &cities);
    let names: Vec<_> = picked.iter().map(|p| p.city.path.to_str().unwrap()).collect();
    assert!(!names.contains(&"self") && !names.contains(&"far"));
    assert!(!names.contains(&"giant"), "starts 2 cells outside a ring of 1");
    assert_eq!(picked.len(), 8);
    let by = |n: &str| picked.iter().find(|p| p.city.path.to_str() == Some(n)).unwrap();
    assert_eq!(by("n").offset, [0.0, -2048.0]);
    assert_eq!(by("e").offset, [2048.0, 0.0]);
    assert_eq!(by("sw").offset, [-1024.0, 2048.0]);
    assert_eq!(by("n").sector, Sector::North);
    assert_eq!(by("ne").sector, Sector::NorthEast);
    assert_eq!(by("e").sector, Sector::East);
    assert_eq!(by("se").sector, Sector::SouthEast);
    assert_eq!(by("s").sector, Sector::South);
    assert_eq!(by("sw").sector, Sector::SouthWest);
    assert_eq!(by("w").sector, Sector::West);
    assert_eq!(by("nw").sector, Sector::NorthWest);
    let sectors = group_into_sectors(picked.clone());
    assert!(sectors.iter().all(|s| s.len() == 1));
    // A wider ring reaches the giant 8x8 tile.
    let wide = select_neighbors(active, 2, &cities);
    assert!(wide.iter().any(|p| p.city.path.to_str() == Some("giant")));
}

#[test]
fn eight_by_eight_region_selects_only_the_ring() {
    let mut cities = Vec::new();
    for y in 0..8 {
        for x in 0..8 {
            cities.push(city(&format!("c{x}_{y}"), x, y, 1, 1));
        }
    }
    let picked = select_neighbors((3, 3, 1, 1), 3, &cities);
    assert_eq!(picked.len(), 7 * 7 - 1);
    let sectors = group_into_sectors(picked);
    assert!(sectors.iter().all(|s| !s.is_empty()));
}

fn put_u16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn put_u32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn put_f32(v: &mut Vec<u8>, x: f32) {
    v.extend_from_slice(&x.to_bits().to_le_bytes());
}

#[test]
fn giant_513_vertex_terrain_has_no_257_assumption() {
    let n = 513usize;
    let mut misc = Vec::new();
    put_u16(&mut misc, 2);
    put_u32(&mut misc, n as u32);
    put_u32(&mut misc, n as u32);
    put_u32(&mut misc, 0);
    put_f32(&mut misc, 0.0);
    put_f32(&mut misc, 1000.0);
    put_f32(&mut misc, 0.0);
    let m = terrain::parse_terrain_misc(&misc).expect("misc");
    assert_eq!((m.0, m.1), (513, 513));

    let mut alt = Vec::new();
    put_u16(&mut alt, 2);
    for z in 0..n {
        for x in 0..n {
            put_f32(&mut alt, (z * 1000 + x) as f32);
        }
    }
    let heights = terrain::parse_altitudes(&alt, n, n).expect("altitudes");
    assert_eq!(heights.len(), n * n);
    let grid = terrain::build_grid(m, heights, Default::default(), Vec::new());
    assert_eq!(grid.edge_from_grid(0).len(), 513);
    assert_eq!(grid.edge_from_grid(1)[512], 512.0);
    assert_eq!(grid.edge_from_grid(2)[1], 1000.0 + 512.0);
    assert_eq!(grid.edge_from_grid(3)[0], 512_000.0);

    let mut edge = Vec::new();
    put_u16(&mut edge, 1);
    put_u32(&mut edge, 513);
    for v in grid.edge_from_grid(1) {
        put_f32(&mut edge, v);
    }
    assert_eq!(terrain::parse_edge(&edge).expect("edge"), grid.edge_from_grid(1));

    let mut header = Vec::new();
    put_u16(&mut header, 0);
    put_u16(&mut header, 13);
    for v in [4i32, 5, 8, 8] {
        put_u32(&mut header, v as u32);
    }
    let rect = terrain::parse_regional_header(&header).expect("header");
    assert_eq!((rect.size_x, rect.size_y), (8, 8));

    // An 8x8 cell giant neighbour is placed 1024 m per cell away.
    let picked = select_neighbors((0, 0, 1, 1), 1, &[city("giant", 1, 0, rect.size_x, rect.size_y)]);
    assert_eq!(picked[0].offset, [1024.0, 0.0]);
}

#[test]
fn corrupt_terrain_counts_are_rejected() {
    let mut misc = Vec::new();
    put_u16(&mut misc, 2);
    put_u32(&mut misc, u32::MAX);
    put_u32(&mut misc, 129);
    put_u32(&mut misc, 0);
    put_f32(&mut misc, 0.0);
    put_f32(&mut misc, 1.0);
    assert!(terrain::parse_terrain_misc(&misc).is_none());
    assert!(terrain::parse_altitudes(&[2, 0, 1, 2], 129, 129).is_none());
}

/// A minimal lot-base-texture object body: occupant base, bounding box, one flag byte and one texture entry.
fn lot_texture_body() -> Vec<u8> {
    let mut b = Vec::new();
    put_u16(&mut b, 2);
    // Occupant base: version, 4 bytes of padding, type word, 4 bytes of padding.
    put_u16(&mut b, 4);
    b.extend_from_slice(&[0; 4]);
    put_u32(&mut b, 0);
    b.extend_from_slice(&[0; 4]);
    // Exemplar holder wrapping an empty property holder, then the exemplar key.
    put_u16(&mut b, 2);
    put_u16(&mut b, 2);
    put_u32(&mut b, 0);
    for v in [7u32, 8, 9] {
        put_u32(&mut b, v);
    }
    for v in [0.0f32, 0.0, 0.0, 16.0, 0.0, 16.0] {
        put_f32(&mut b, v);
    }
    b.push(0);
    put_u32(&mut b, 1);
    put_u32(&mut b, 42);
    b.extend_from_slice(&[0; 10]);
    b
}

/// Wraps object bodies in a class stream whose per-object header is `header_len` bytes (`size, crc, id`).
fn class_stream(bodies: &[Vec<u8>], header_len: usize) -> Vec<u8> {
    let mut s = Vec::new();
    for body in bodies {
        put_u32(&mut s, (header_len + body.len()) as u32);
        put_u32(&mut s, 0);
        s.extend(std::iter::repeat_n(0u8, header_len - 8));
        s.extend_from_slice(body);
    }
    s
}

#[test]
fn object_header_is_12_bytes_up_to_version_65_and_16_after() {
    assert_eq!(object_header_len(0x3e), 12);
    assert_eq!(object_header_len(65), 12);
    assert_eq!(object_header_len(66), 16);
    assert_eq!(object_header_len(APP_LOAD_SAVE_VERSION_NO_RECORD), 16);
}

#[test]
fn class_streams_decode_with_32_and_64_bit_object_headers() {
    for (version, header_len) in [(65u32, 12usize), (66, 16)] {
        let stream = class_stream(&[lot_texture_body(), lot_texture_body()], header_len);
        let mut snap = NeighborSnapshot::default();
        decode_stream(&mut snap, occ::CLASS_LOT_BASE_TEXTURE, &stream, object_header_len(version));
        assert_eq!(snap.lot_tex.len(), 2, "version {version}");
        assert_eq!(snap.skipped_objects, 0, "version {version}");
        assert_eq!(snap.lot_tex[0].texture_ids, vec![42]);
    }
}

#[test]
fn original_32_bit_save_decodes_without_skipped_objects() {
    let Some(home) = std::env::var_os("HOME") else { return };
    let path = PathBuf::from(home).join("Documents/SimCity 4/Regions/Timbuktu/City - Big City Tutorial.sc4");
    if !path.exists() {
        return;
    }
    let snap = extract_neighbor(&path, ExtractOptions { props: true, flora: true }).expect("extract");
    assert!(!snap.buildings.is_empty());
    assert!(!snap.net_quads.is_empty());
    assert!(!snap.lot_tex.is_empty());
    assert!(!snap.props.is_empty());
    assert!(!snap.flora.is_empty());
    assert_eq!(snap.skipped_objects, 0);
}
