//! Behaviour tests of the terrain's save and load (`Save`, `Load`, `SaveObliterated`, and the serializable Write/Read), through the facade only: the records go into a `av_testkit::RamSegment` and their bytes are checked field by field against the required layout (docs/CONTRACT-TESTS.md).

mod common;

use av_testkit::api::*;
use av_testkit::{RamSegment, original};
use common::*;
use std::rc::Rc;

/// A 4 x 4 terrain with a few edits: a hill, a hole below the sea, a locked vertex.
fn edited() -> Terrain {
    let t = terrain(4);
    t.t.set_altitude_at_vertex(1, 1, 412.25);
    t.t.set_altitude_at_vertex(3, 2, 180.0);
    t.t.set_altitude_at_vertex(4, 0, 333.5);
    t.t.lock_altitude(&mut rect(2, 3, 2, 3), true);
    t
}

/// Behaviour: Save writes seven records in group 0xe98f9525: the misc data (type 0x8a91e7e3, instance 3, version 2: vertex counts x and z, the terrain type, the min and max heights and kMaxNormalTerrainHeight of the size type), the altitudes (0xa9dd6ff4/1, version 2, one float per vertex, row by row), the vertex flags (0x8a91e7e0/2, version 1, one u16 per vertex) and the four edges (0xa9dd6ff4/100..103, version 1: the count, then the west column, north row, east column, south row).
/// `SaveObliterated` first clears every flag but 0x18 (so the saved flags lose the lock) and the live terrain is unlocked too.
/// Why: the save file and the region's edge matching read these records; a different layout breaks every saved city.
#[test]
fn save_writes_the_original_records() {
    let misc = original!(
        "cSTETerrain::SaveMiscTerrainData",
        "0x8a91e7e3/3 v2: u32 vx, u32 vz, i32 type, f32 min, max, max normal"
    );
    let alts = original!("cSTETerrain::SaveAltitudes", "0xa9dd6ff4/1 v2: f32 per vertex");
    let props = original!("cSTETerrain::SaveVertexProperties", "0x8a91e7e0/2 v1: u16 per vertex");
    let edges = original!("cSTETerrain::SaveEdgeAltitudes", "0xa9dd6ff4/100+e v1: count, then the edge");
    let obl = original!("cSTETerrain::SaveObliterated", "flags &= 0x18 over the city, then Save");
    let t = edited();
    if !t.has_game_data() {
        return;
    }
    let seg = RamSegment::new();
    assert!(t.t.save_obliterated(Some(&seg.segment())), "{obl}");
    let keys: Vec<_> = seg.records().keys().copied().collect();
    assert_eq!(
        keys,
        vec![
            (T_PROPS, GROUP, 2),
            (T_MISC, GROUP, 3),
            (T_ALT, GROUP, 1),
            (T_ALT, GROUP, 100),
            (T_ALT, GROUP, 101),
            (T_ALT, GROUP, 102),
            (T_ALT, GROUP, 103)
        ],
        "seven records"
    );
    let r = seg.record(T_MISC, GROUP, 3).unwrap();
    let mut f = Fields(&r, 0);
    assert_eq!((f.u16(), f.u32(), f.u32(), f.u32()), (2, 5, 5, 0), "{misc}");
    // The cached min and max height values are only updated by FindMinAndMaxHeights, which is
    // called from RedisplayTerrain because it needs the view.
    // So the vertex edits leave the values set by Create at 300.
    assert_eq!(
        (f.f32(), f.f32(), f.f32(), f.left()),
        (300.0, 300.0, 308.0, 0),
        "{misc}: min, max, kMaxNormalTerrainHeight[0] = 308"
    );
    let r = seg.record(T_ALT, GROUP, 1).unwrap();
    let mut f = Fields(&r, 0);
    assert_eq!(f.u16(), 2, "{alts}");
    let saved: Vec<f32> = (0..25).map(|_| f.f32()).collect();
    assert_eq!((saved, f.left()), (t.altitudes(), 0), "{alts}");
    let r = seg.record(T_PROPS, GROUP, 2).unwrap();
    let mut f = Fields(&r, 0);
    assert_eq!(f.u16(), 1, "{props}");
    let flags: Vec<u16> = (0..25).map(|_| f.u16()).collect();
    assert!(flags.iter().all(|&x| x & !0x18 == 0) && f.left() == 0, "{obl}: only 0x18 survives: {flags:?}");
    t.t.set_altitude_at_vertex(2, 3, 290.0);
    assert_eq!(t.alt(2, 3), 290.0, "{obl}: the live lock is gone too");
    let edge = |i: u32| {
        let r = seg.record(T_ALT, GROUP, 100 + i).unwrap();
        let mut f = Fields(&r, 0);
        assert_eq!((f.u16(), f.u32()), (1, 5), "{edges}");
        let v: Vec<f32> = (0..5).map(|_| f.f32()).collect();
        assert_eq!(f.left(), 0, "{edges}");
        v
    };
    let a = |x, z| t.alt(x, z);
    assert_eq!(edge(0), (0..5).map(|z| a(0, z)).collect::<Vec<_>>(), "{edges}: 0 the x = 0 column");
    assert_eq!(edge(1), (0..5).map(|x| a(x, 0)).collect::<Vec<_>>(), "{edges}: 1 the z = 0 row");
    assert_eq!(edge(2), [333.5, 300.0, 300.0, 300.0, 300.0], "{edges}: 2 the x = 4 column from z = 0");
    assert_eq!(edge(3), (0..5).map(|x| a(x, 4)).collect::<Vec<_>>(), "{edges}: 3 the z = 4 row");
}

/// Behaviour: a city created from an obliterated city's segment loads its terrain (`Create`'s first branch, `LoadObliterated`, which just calls `Load`) instead of making flat land: the heights come back bit for bit and saving again writes the same bytes.
/// `Create` passes the segment to `LoadObliterated` and then resets water to sea level. `Load` reads the misc data, the altitudes and the vertex properties, each only after the previous one loaded.
/// Why: rebuilding an obliterated city in the region keeps its land.
#[test]
fn the_terrain_round_trips_through_an_obliterated_city() {
    let create = original!("cSTETerrain::Create", "an obliterated segment is loaded instead of flat land");
    let load = original!("cSTETerrain::Load", "misc, altitudes, flags");
    let a = edited();
    if !a.has_game_data() {
        return;
    }
    let seg = RamSegment::new();
    a.t.save_obliterated(Some(&seg.segment()));
    let heights = a.altitudes();
    drop(a);
    let b = terrain_with(4, Some(seg.segment()));
    assert_eq!(
        b.altitudes().iter().map(|h| h.to_bits()).collect::<Vec<_>>(),
        heights.iter().map(|h| h.to_bits()).collect::<Vec<_>>(),
        "{create}"
    );
    assert_eq!((b.t.min_height(), b.t.max_height()), (300.0, 300.0), "{load}: the saved cached min and max");
    assert_eq!(b.depth(3, 2), 70.0, "{create}: the water reset to the sea level after the load");
    let again = RamSegment::new();
    b.t.save_obliterated(Some(&again.segment()));
    assert_eq!(again.records(), seg.records(), "{load}: saved again, bit for bit");
}

/// Behaviour: Load stops at the first record that fails: without the misc record nothing is read (the city then starts flat), and a misc record of version <= 1 resets a terrain type above 0 to 0.
/// The success result is kept in a field that makes Init skip Create.
/// Why: an old or damaged save falls back instead of reading garbage.
#[test]
fn load_stops_at_the_first_missing_record() {
    let load = original!("cSTETerrain::Load", "each record only after the previous one loaded");
    let misc = original!("cSTETerrain::LoadMiscTerrainData", "version <= 1 resets the terrain type");
    let a = edited();
    if !a.has_game_data() {
        return;
    }
    let seg = RamSegment::new();
    a.t.save_obliterated(Some(&seg.segment()));
    drop(a);
    let empty = RamSegment::new();
    for (t, g, i) in seg.records().keys().copied().filter(|k| k.0 != T_MISC) {
        empty.set_record(t, g, i, seg.record(t, g, i).unwrap());
    }
    let b = terrain_with(4, Some(empty.segment()));
    assert!(
        b.altitudes().iter().all(|&h| h == 0.0),
        "{load}: no misc record, no altitudes read (the vertices stay zeroed)"
    );
    drop(b);
    let mut r = seg.record(T_MISC, GROUP, 3).unwrap();
    r[0..2].copy_from_slice(&1u16.to_le_bytes());
    r[10..14].copy_from_slice(&2i32.to_le_bytes());
    seg.set_record(T_MISC, GROUP, 3, r);
    let c = terrain_with(4, Some(seg.segment()));
    assert_eq!(c.t.terrain_type(), 0, "{misc}");
    assert_eq!(c.alt(1, 1), 412.25, "{load}: the rest still loads");
}

/// Behaviour: the terrain view saves version 1 as a u16 and the display-grid switch as one byte; Read takes them back and refuses any version other than 1.
/// Why: the grid overlay the player switched on comes back with the city.
#[test]
fn the_terrain_view_saves_the_grid_switch() {
    let write = original!("cSTETerrainView3D::Write", "u16 1, u8 sbDisplayGrid");
    let read = original!("cSTETerrainView3D::Read", "version 1 only, then the grid byte");
    let t = terrain(4);
    let v = t.w.create::<dyn Serializable>(0xc9b8_4e10).expect("cSTETerrainView3D as cIGZSerializable");
    let seg = RamSegment::new();
    assert!(seg.write(&*v, 1, 2, 3), "{write}");
    let r = seg.record(1, 2, 3).unwrap();
    assert_eq!((r.len(), &r[..2]), (3, &1u16.to_le_bytes()[..]), "{write}");
    let grid = r[2];
    assert!(grid <= 1, "{write}: a bool byte");
    seg.set_record(1, 2, 3, vec![1, 0, grid ^ 1]);
    assert!(seg.read(&*v, 1, 2, 3), "{read}");
    assert!(seg.write(&*v, 1, 2, 4), "{write}");
    assert_eq!(seg.record(1, 2, 4).unwrap(), vec![1, 0, grid ^ 1], "{read}: the switch read back");
    seg.set_record(1, 2, 3, vec![2, 0, grid]);
    assert!(!seg.read(&*v, 1, 2, 3), "{read}: version 2 refused");
}

/// Behaviour: the serializable Write writes version 2 and the view (null here) to the stream, then saves the terrain into the stream's segment; Read takes the version (above 2 returns false), the view, and loads from the stream's segment.
/// Why: the city save reaches the terrain through the serializable interface; a newer version must be refused, not misread.
#[test]
fn write_and_read_go_through_the_stream_segment() {
    let write = original!("cSTETerrain::Write", "u16 2, the view, Save into the stream's segment");
    let read = original!("cSTETerrain::Read", "version > 2 refused, else Load from the stream's segment");
    let a = edited();
    if !a.has_game_data() {
        return;
    }
    let seg = RamSegment::new();
    assert!(seg.write(&*a.serializable(), 0x1234, GROUP, 0), "{write}");
    let main = seg.record(0x1234, GROUP, 0).unwrap();
    assert_eq!(&main[..2], &2u16.to_le_bytes(), "{write}: version 2 first");
    assert!(
        seg.record(T_ALT, GROUP, 1).is_some() && seg.record(T_MISC, GROUP, 3).is_some(),
        "{write}: Save into the segment"
    );
    let heights = a.altitudes();
    drop(a);
    let b = terrain(4);
    assert!(b.altitudes().iter().all(|&h| h == 300.0));
    assert!(seg.read(&*b.serializable(), 0x1234, GROUP, 0), "{read}");
    assert_eq!(b.altitudes(), heights, "{read}: loaded from the stream's segment");
    let mut newer_main = main.clone();
    newer_main[..2].copy_from_slice(&3u16.to_le_bytes());
    seg.set_record(0x1234, GROUP, 0, newer_main);
    let c = terrain(4);
    assert!(!seg.read(&*c.serializable(), 0x1234, GROUP, 0), "{read}: version 3 refused");
    assert!(c.altitudes().iter().all(|&h| h == 300.0), "{read}: nothing loaded");
}

/// The terrain records the converter writes for an unfounded giant tile of `vx` x `vz` vertices with altitude
/// `alt(x, z)` and no vertex flags: the misc data (version 2: the vertex counts, the terrain type, the lowest and
/// highest altitude and a float), the altitudes (version 2, row by row) and the vertex flags (version 1).
fn giant_tile_records(vx: u32, vz: u32, alt: impl Fn(u32, u32) -> f32) -> Rc<RamSegment> {
    let seg = RamSegment::new();
    let mut misc = Vec::new();
    misc.extend(2u16.to_le_bytes());
    for v in [vx, vz, 0] {
        misc.extend(v.to_le_bytes());
    }
    for v in [alt(0, 0), alt(vx - 1, vz - 1), 0.0] {
        misc.extend(v.to_le_bytes());
    }
    seg.set_record(T_MISC, GROUP, 3, misc);
    let mut altitudes = 2u16.to_le_bytes().to_vec();
    for z in 0..vz {
        for x in 0..vx {
            altitudes.extend(alt(x, z).to_le_bytes());
        }
    }
    seg.set_record(T_ALT, GROUP, 1, altitudes);
    let mut flags = 1u16.to_le_bytes().to_vec();
    flags.resize(2 + 2 * (vx * vz) as usize, 0);
    seg.set_record(T_PROPS, GROUP, 2, flags);
    seg
}

/// Behaviour: a giant city of 640x384 cells (a 10x6 block) or 1024x1024 cells (a whole 16x16 region), created from the
/// converter's terrain records the way an obliterated city is rebuilt, answers every vertex and every point between
/// vertices with the converted ground, past cell 512 as before it: neither wrapped to `x - 512` nor clamped to 512.
/// Why: port-only (a larger-than-original city); the original stops at 256 cells. The giant tile's ground is read back through
/// `Create`'s obliterated-segment branch (`LoadObliterated`, which calls `Load`), sized from the city as `Init` sizes it.
#[test]
fn a_giant_terrain_loads_its_whole_ground_past_cell_512() {
    let alt = |x: f32, z: f32| 250.0 + x * 0.5 + z * 0.25;
    for (cells_x, cells_z) in [(640, 384), (1024, 1024)] {
        let (vx, vz) = (cells_x as u32 + 1, cells_z as u32 + 1);
        let seg = giant_tile_records(vx, vz, |x, z| alt(x as f32, z as f32));
        let t = giant_terrain_with(cells_x, cells_z, Some(seg.segment()));
        for z in (0..=cells_z).step_by(16).chain([cells_z]) {
            for x in (504..=cells_x).step_by(8).chain([513, cells_x - 1, cells_x]) {
                let (fx, fz) = (x as f32, z as f32);
                assert_eq!(t.alt(x, z), alt(fx, fz), "{cells_x}x{cells_z}: vertex ({x}, {z})");
                assert_eq!(t.t.get_altitude(fx * 16.0, fz * 16.0), alt(fx, fz), "{cells_x}x{cells_z}: ({x}, {z})");
                if x < cells_x && z < cells_z {
                    let between = t.t.get_altitude(fx * 16.0 + 8.0, fz * 16.0 + 4.0);
                    let want = alt(fx + 0.5, fz + 0.25);
                    assert!(
                        (between - want).abs() < 1e-3,
                        "{cells_x}x{cells_z}: in cell ({x}, {z}) {between}, not {want}"
                    );
                }
            }
        }
    }
}
