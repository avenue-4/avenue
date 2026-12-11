//! The seam apron: two cities of a region drawn side by side light their shared edge as one terrain where their
//! saves agree, and leave a real step between two saves exactly as saved.

use super::tests_render_only::{records, texture_tuning};
use super::*;

/// A render-only terrain of `vx` x `vz` vertices with altitudes `altitude(x, z)` and `apron`.
fn terrain(vx: u32, vz: u32, altitude: &dyn Fn(u32, u32) -> f32, apron: Option<TerrainApron>) -> Rc<Terrain> {
    let mut r = records(vx - 1, vz - 1, 0.0);
    r.altitudes = (0..vz).flat_map(|z| (0..vx).map(move |x| (x, z))).map(|(x, z)| altitude(x, z)).collect();
    r.min_height = r.altitudes.iter().copied().fold(f32::MAX, f32::min);
    r.max_height = r.altitudes.iter().copied().fold(f32::MIN, f32::max);
    r.water = None;
    r.apron = apron;
    Terrain::new_render_only(r)
}

/// Rolling hills, steep enough that the edge normals lean visibly.
fn hills(x: u32, z: u32) -> f32 {
    let (xf, zf) = (x.to_f32_lossy(), z.to_f32_lossy());
    300.0 + 14.0 * (xf * 0.6).sin() * (zf * 0.4).cos() + xf * 0.8 - zf * 0.3
}

fn normal_bits(t: &Terrain, x: u32, z: u32) -> [u32; 3] {
    let i = (z * t.vert_count_x.get() + x) as usize;
    let v = t.vertices.borrow()[i];
    [v.normal_and_color[0], v.normal_and_color[1], v.normal_and_color[2]]
}

fn all_normals(t: &Terrain) -> Vec<[u32; 3]> {
    t.vertices.borrow().iter().map(|v| [v.normal_and_color[0], v.normal_and_color[1], v.normal_and_color[2]]).collect()
}

/// Behaviour: without an apron, or with one that holds nothing usable, every normal, flag and colour of the terrain
/// is the normal pass's own, bit for bit. Why: deterministic runs, thumbnails and every city drawn without the
/// region around it must light exactly as the original does.
#[test]
fn apron_none_is_bit_exact() {
    texture_tuning();
    let lone = terrain(17, 13, &hills, None);
    let nan =
        TerrainApron { west: vec![f32::NAN; 13], north: vec![f32::NAN; 17], east: vec![], south: vec![f32::NAN; 3] };
    let unusable = terrain(17, 13, &hills, Some(nan));
    let bytes = |t: &Terrain| t.vertices.borrow().iter().map(TVertex::to_bytes).collect::<Vec<_>>();
    assert_eq!(bytes(&unusable), bytes(&lone));
    assert!(unusable.seam_apron().is_none(), "an apron with nothing usable is not kept");
    let whole = lone.terrain_rect.get();
    let before = bytes(&lone);
    lone.calculate_normals_and_assign_cliff_textures_with_apron(&whole, None);
    assert_eq!(bytes(&lone), before, "the pass with no apron is the plain pass");
}

/// Behaviour: two cities cut from one landscape, each lit with the other's first vertex column as its apron, give
/// their shared edge vertices the same normal on both sides of the seam, bit for bit, the very normal one terrain
/// spanning both gives them (but on its last row, which that terrain leaves unlit), and leave every other vertex as a
/// lone city's. Why: a seam lit from one side only creased the landscape into a V of light along every internal edge
/// of the region.
#[test]
fn seam_normals_match() {
    texture_tuning();
    let (vx, vz, seam) = (33u32, 13u32, 16u32);
    let whole = terrain(vx, vz, &hills, None);
    let left_alt = |x: u32, z: u32| hills(x, z);
    let right_alt = |x: u32, z: u32| hills(x + seam, z);
    let column = |x: u32| (0..vz).map(|z| hills(x, z)).collect::<Vec<_>>();
    let left_apron = TerrainApron {
        east: connected_beyond_row(&column(seam), &column(seam), &column(seam + 1)),
        ..TerrainApron::default()
    };
    let right_apron = TerrainApron {
        west: connected_beyond_row(&column(seam), &column(seam), &column(seam - 1)),
        ..TerrainApron::default()
    };
    let left = terrain(seam + 1, vz, &left_alt, Some(left_apron));
    let right = terrain(vx - seam, vz, &right_alt, Some(right_apron));
    let lone_left = terrain(seam + 1, vz, &left_alt, None);
    for z in 0..vz {
        assert_eq!(normal_bits(&left, seam, z), normal_bits(&right, 0, z), "edge vertex z={z} lights alike");
        // The whole terrain's last row has no cell above it, so the normal pass leaves it unlit.
        if z + 1 < vz {
            assert_eq!(normal_bits(&left, seam, z), normal_bits(&whole, seam, z), "edge vertex z={z} is the whole's");
        }
    }
    assert_ne!(normal_bits(&left, seam, 5), normal_bits(&lone_left, seam, 5), "the apron changes the edge");
    let (with, lone) = (all_normals(&left), all_normals(&lone_left));
    for z in 0..vz {
        for x in 0..seam {
            let i = (z * (seam + 1) + x) as usize;
            assert_eq!(with[i], lone[i], "vertex ({x}, {z}) off the seam is untouched");
        }
    }
}

/// Behaviour: two cities cut from one landscape along a row, the north one lit with the south one's second vertex
/// row as its south apron and the south one with the north one's as its north apron, give every shared seam vertex
/// the very normal one terrain spanning both gives it, bit for bit, on both sides, including the north city's last
/// vertex row and both seam corners.
/// Why: the north city's last vertex row was never given its apron normal: it kept the zero normal the normal pass
/// leaves there, which the lighting turned into the darkest tone, a dark crease two or three pixels wide along the
/// seam.
#[test]
fn south_seam_last_row_normals_match() {
    texture_tuning();
    let (vx, vz, seam) = (17u32, 25u32, 12u32);
    let whole = terrain(vx, vz, &hills, None);
    let row = |z: u32| (0..vx).map(|x| hills(x, z)).collect::<Vec<_>>();
    let north_apron =
        TerrainApron { south: connected_beyond_row(&row(seam), &row(seam), &row(seam + 1)), ..TerrainApron::default() };
    let south_apron =
        TerrainApron { north: connected_beyond_row(&row(seam), &row(seam), &row(seam - 1)), ..TerrainApron::default() };
    let north = terrain(vx, seam + 1, &hills, Some(north_apron));
    let south = terrain(vx, vz - seam, &|x, z| hills(x, z + seam), Some(south_apron));
    for x in 0..vx {
        let n = normal_bits(&north, x, seam);
        assert_eq!(n, normal_bits(&south, x, 0), "seam vertex x={x}: both sides light alike");
        assert_ne!(n, [0; 3], "seam vertex x={x} has a normal");
        if (1..vx - 1).contains(&x) {
            assert_eq!(n, normal_bits(&whole, x, seam), "seam vertex x={x} is the whole terrain's");
        }
    }
}

/// Behaviour: a seam vertex takes the owner's altitude only where the two cities' copies agree within the seam
/// tolerance; a real step stays as saved, and the owner's missing values are skipped. Why: copies that agree are one
/// vertex and must meet exactly, or the seam shows pinholes and spikes; copies that disagree are two different saves,
/// and bending one to meet the other would invent landscape neither city has.
#[test]
fn border_altitude_owner_rule() {
    let mut own = [100.0, 100.05, 112.0, 100.0, 99.95];
    let owner = [100.02, 100.0, 100.0, f32::NAN, 100.0];
    assert_eq!(register_seam_to_owner(&mut own, &owner), 3);
    assert_eq!(own, [100.02, 100.0, 112.0, 100.0, 100.0]);
    assert!(seam_connects(10.0, 10.0 + 0.5 * SEAM_MATCH_EPS_M));
    assert!(!seam_connects(10.0, 10.0 + 2.0 * SEAM_MATCH_EPS_M));
}

/// Behaviour: where two saves disagree along their shared edge, the apron holds nothing there, the edge normals are
/// a lone city's bit for bit and no altitude moves; where they agree on part of the edge only that part blends.
/// Why: two legacy cities terraformed apart must show their real step cleanly, never a warped or smoothed border.
#[test]
fn disconnected_border_is_never_warped() {
    texture_tuning();
    let (vz, seam) = (13u32, 16u32);
    let left_alt = |x: u32, z: u32| hills(x, z);
    let mine = (0..vz).map(|z| hills(seam, z)).collect::<Vec<_>>();
    let theirs_seam = mine.iter().map(|h| h + 6.0).collect::<Vec<_>>();
    let theirs_beyond = (0..vz).map(|z| hills(seam + 1, z) + 6.0).collect::<Vec<_>>();
    let east = connected_beyond_row(&mine, &theirs_seam, &theirs_beyond);
    assert!(east.iter().all(|h| h.is_nan()), "a step connects nowhere");
    let stepped = terrain(seam + 1, vz, &left_alt, Some(TerrainApron { east, ..TerrainApron::default() }));
    let lone = terrain(seam + 1, vz, &left_alt, None);
    assert_eq!(all_normals(&stepped), all_normals(&lone));
    let alts = |t: &Terrain| t.vertices.borrow().iter().map(|v| v.altitude.to_bits()).collect::<Vec<_>>();
    assert_eq!(alts(&stepped), alts(&lone), "no altitude moved");

    // The edge agrees from z = 6 on: only the vertices whose cells lie wholly in the agreeing part blend.
    let partly_seam =
        (0..vz).map(|z| if z < 6 { mine[z as usize] + 6.0 } else { mine[z as usize] }).collect::<Vec<_>>();
    let partly_beyond = (0..vz).map(|z| hills(seam + 1, z) + if z < 6 { 6.0 } else { 0.0 }).collect::<Vec<_>>();
    let east = connected_beyond_row(&mine, &partly_seam, &partly_beyond);
    let partly = terrain(seam + 1, vz, &left_alt, Some(TerrainApron { east, ..TerrainApron::default() }));
    for z in 0..6 {
        assert_eq!(normal_bits(&partly, seam, z), normal_bits(&lone, seam, z), "stepped vertex z={z}");
    }
    assert_ne!(normal_bits(&partly, seam, 8), normal_bits(&lone, seam, 8), "an agreeing vertex blends");
}

/// Behaviour: setting an apron on a terrain recomputes its edge normals and answers the rectangle to relight;
/// setting the same apron again, or clearing an apron that was never set, answers nothing. Why: the open city's
/// edges are relit once when a neighbour arrives, not every frame.
#[test]
fn setting_an_apron_relights_once() {
    texture_tuning();
    let t = terrain(17, 13, &hills, None);
    let lone = all_normals(&t);
    assert_eq!(t.set_seam_apron(None), None);
    let apron = TerrainApron { west: (0..13).map(|z| hills(0, z) - 3.0).collect(), ..TerrainApron::default() };
    assert_eq!(t.set_seam_apron(Some(apron.clone())), Some(t.terrain_rect.get()));
    assert_ne!(all_normals(&t), lone);
    assert_eq!(t.set_seam_apron(Some(apron)), None);
    assert_eq!(t.set_seam_apron(None), Some(t.terrain_rect.get()));
    assert_eq!(all_normals(&t), lone, "clearing the apron gives the lone city's normals back");
}

/// Behaviour: the open city keeps its stored normals bit for bit when it gets an apron; only its seam lighting reads
/// the apron normals, for the edge vertices next to a neighbour's cell (the last row's too, which the normal pass
/// leaves unlit), and they are exactly the normals a render-only terrain with the same apron stores.
/// Why: the weather simulator reads the open city's normals, so drawing the region around the city must not change
/// the simulation, while the city's edge must still light as the neighbour's side of the seam does.
#[test]
fn live_city_apron_reaches_lighting_only() {
    texture_tuning();
    let (vx, vz) = (17u32, 13u32);
    let apron = TerrainApron { east: (0..vz).map(|z| hills(vx, z)).collect(), ..TerrainApron::default() };
    let live = terrain(vx, vz, &hills, None);
    live.render_only.set(false);
    let stored = all_normals(&live);
    assert_eq!(live.set_seam_apron(Some(apron.clone())), Some(live.terrain_rect.get()));
    assert_eq!(all_normals(&live), stored, "the open city's stored normals never move");
    let drawn = terrain(vx, vz, &hills, Some(apron));
    let edge = live.seam_edge_normals(&live.terrain_rect.get());
    let seam: Vec<usize> = edge.iter().map(|&(i, _)| i).collect();
    let east: Vec<usize> = (0..vz).map(|z| (z * vx + vx - 1) as usize).collect();
    assert_eq!(seam, east, "the whole east edge, its last vertex too");
    for (i, n) in edge {
        let (x, z) = (i as u32 % vx, i as u32 / vx);
        assert_eq!(n.map(f32::to_bits), normal_bits(&drawn, x, z), "vertex ({x}, {z})");
    }
    for (i, n) in all_normals(&drawn).iter().enumerate() {
        if !seam.contains(&i) {
            assert_eq!(*n, stored[i], "vertex {i} away from the seam keeps its own normal");
        }
    }
    let inner = GridRect { x1: 2, y1: 5, x2: 5, y2: 5 };
    assert!(live.seam_edge_normals(&inner).is_empty(), "a row part away from the edge has no seam vertex");
}

/// A lighting manager that reads the terrain's altitudes while lighting, as the atmospheric haze does.
struct HazeLighting {
    terrain: Rc<Terrain>,
}
impl Object for HazeLighting {}
impl av_iface::FakeLightingManagerInterface for HazeLighting {
    fn get_terrain_vertex_colors(
        &self,
        _: i32,
        x1: i32,
        count: i32,
        _: *const Vector3,
        _: i32,
        out: *mut u8,
        stride: i32,
    ) {
        let mut alt = vec![0.0f32; count as usize];
        self.terrain.get_altitudes(&GridRect { x1, y1: 0, x2: x1 + count - 1, y2: 0 }, &mut alt, 0, 1);
        for i in 0..count as usize {
            // SAFETY: the caller hands `count` colour slots `stride` bytes apart.
            unsafe { out.add(i * stride as usize).cast::<u32>().write_unaligned(0xFF00_0000 | i as u32) };
        }
    }
}

/// Behaviour: lighting a rectangle while the lighting manager reads the terrain's altitudes neither panics nor
/// loses the colours it wrote. Why: the haze looks up altitudes during lighting, and holding the vertex borrow across
/// that call crashed every city.
#[test]
fn lighting_may_read_altitudes() {
    texture_tuning();
    let t = terrain(9, 5, &hills, None);
    let lm = HazeLighting { terrain: t.clone() };
    t.do_lighting_with(&lm, &GridRect { x1: 0, y1: 1, x2: 8, y2: 2 });
    let v = t.vertices.borrow();
    assert_eq!(v[9 + 3].normal_and_color[3], 0xFF00_0003);
    assert_eq!(v[18 + 8].normal_and_color[3], 0xFF00_0008);
}

/// The bytes of a vertex's colour record (record offsets 0x10 to 0x15): the diffuse colour and the haze colour.
fn colour_records(t: &Terrain) -> Vec<[u8; 6]> {
    t.vertices.borrow().iter().map(|v| v.to_bytes()[0x10..0x16].try_into().expect("six bytes")).collect()
}

/// The colour records the terrain's view draws ([`TerrainRenderTerrain::vertex_record`]).
fn drawn_records(t: &Terrain) -> Vec<[u8; 6]> {
    use crate::terrain_view3_d::TerrainRenderTerrain as _;
    let n = t.vertices.borrow().len();
    (0..n).map(|i| t.vertex_record(i as i64)[0x10..0x16].try_into().expect("six bytes")).collect()
}

/// A lighting manager writing each vertex's whole six-byte colour record (diffuse and haze colours) from the normal
/// it is handed, the vertex's column and a salt standing for the lighting state (the time of day, the view).
struct RecordLighting(u32);
impl Object for RecordLighting {}
impl av_iface::FakeLightingManagerInterface for RecordLighting {
    fn get_terrain_vertex_colors(
        &self,
        _: i32,
        x1: i32,
        count: i32,
        normals: *const Vector3,
        normal_stride: i32,
        out: *mut u8,
        stride: i32,
    ) {
        assert!(stride >= 6, "a colour slot holds the six bytes of a colour record, not {stride}");
        for i in 0..count as usize {
            // SAFETY: the caller hands `count` normals `normal_stride` bytes apart and as many six-byte colour slots
            // `stride` bytes apart.
            unsafe {
                let n = normals.cast::<u8>().add(i * normal_stride as usize).cast::<Vector3>().read_unaligned();
                let column = (x1 + i as i32).cast_unsigned();
                let h = n.x.to_bits() ^ n.y.to_bits().rotate_left(11) ^ n.z.to_bits().rotate_left(22);
                let h = h ^ self.0.wrapping_mul(0x9e37_79b9) ^ column.wrapping_mul(0x85eb_ca6b);
                let b = h.to_le_bytes();
                let record = [b[0], b[1], b[2], b[3], b[1] ^ 0x5a, b[2] ^ 0xa5];
                out.add(i * stride as usize).cast::<[u8; 6]>().write_unaligned(record);
            }
        }
    }
}

/// The colour record `lm` gives one vertex at column `x` of row `z` with normal `n`.
fn lit_record(lm: &RecordLighting, x: u32, z: u32, n: Vector3) -> [u8; 6] {
    let mut record = [0u8; 6];
    av_iface::FakeLightingManagerInterface::get_terrain_vertex_colors(
        lm,
        z.cast_signed(),
        x.cast_signed(),
        1,
        &n,
        12,
        record.as_mut_ptr(),
        6,
    );
    record
}

/// Behaviour: lighting writes each vertex's whole colour record, six bytes from record offset 0x10: the diffuse
/// colour and the haze colour the untextured pass draws (offsets 0x13 to 0x15), exactly as the lighting manager
/// computes them, and nothing else of the record.
/// Why: the original hands the lighting manager the vertex records themselves, 36 bytes apart, and the manager
/// writes six bytes into each; lighting through four-byte slots lost the haze colour's green and blue (the untextured
/// pass drew them stale) and wrote two bytes past the last slot.
#[test]
fn lighting_writes_the_whole_colour_record() {
    texture_tuning();
    let (vx, vz) = (9u32, 5u32);
    let t = terrain(vx, vz, &hills, None);
    let before = t.vertices.borrow().iter().map(TVertex::to_bytes).collect::<Vec<_>>();
    t.do_lighting_with(
        &RecordLighting(1),
        &GridRect { x1: 0, y1: 0, x2: vx.cast_signed() - 1, y2: vz.cast_signed() - 1 },
    );
    let after = t.vertices.borrow().iter().map(TVertex::to_bytes).collect::<Vec<_>>();
    for (i, (b, a)) in before.iter().zip(&after).enumerate() {
        let (x, z) = (i as u32 % vx, i as u32 / vx);
        let n = Vector3 {
            x: f32::from_le_bytes(b[4..8].try_into().unwrap()),
            y: f32::from_le_bytes(b[8..12].try_into().unwrap()),
            z: f32::from_le_bytes(b[12..16].try_into().unwrap()),
        };
        assert_eq!(a[0x10..0x16], lit_record(&RecordLighting(1), x, z, n), "vertex ({x}, {z}): the colour record");
        assert_eq!((&a[..0x10], &a[0x16..]), (&b[..0x10], &b[0x16..]), "vertex ({x}, {z}): the rest of the record");
    }
}

/// Behaviour: the open city's stored colour records are always those the same city with no apron gets from the same
/// lighting, bit for bit, while the horizon is drawn and in every scope. Only the records its view draws for the
/// edge vertices next to a neighbour show the apron's lighting, and only while the horizon is drawn. Entering or
/// leaving a thumbnail, a readback, the mod off or a deterministic run needs no relight: the drawn records are at
/// once the original's, under the lighting the city was last lit with, and the seamless ones once the scope ends.
/// Why: the original relights its terrain only when its lighting or view changes. A thumbnail whose noon light lies
/// within the update threshold of the current light relights nothing and saves the colours of the last relight;
/// relighting the whole terrain to take the seamless edges away drew those thumbnails with other colours than the
/// original's.
#[test]
fn horizon_changes_leave_the_original_colours_with_no_relight() {
    texture_tuning();
    let (vx, vz) = (17u32, 13u32);
    let whole = GridRect { x1: 0, y1: 0, x2: vx.cast_signed() - 1, y2: vz.cast_signed() - 1 };
    let vanilla = terrain(vx, vz, &hills, None);
    vanilla.render_only.set(false);
    vanilla.do_lighting_with(&RecordLighting(1), &whole);
    let original = colour_records(&vanilla);
    assert_eq!(drawn_records(&vanilla), original);

    let _live = framework::clock::deterministic_on_this_thread(false);
    let _on = crate::horizon_rules::test_lock::horizon_on();
    let live = terrain(vx, vz, &hills, None);
    live.render_only.set(false);
    let apron = TerrainApron { east: (0..vz).map(|z| hills(vx, z)).collect(), ..TerrainApron::default() };
    assert!(live.set_seam_apron(Some(apron)).is_some());
    live.do_lighting_with(&RecordLighting(1), &whole);
    assert_eq!(colour_records(&live), original, "the stored colours are the original's");
    let seamless = drawn_records(&live);
    for (i, (s, o)) in seamless.iter().zip(&original).enumerate() {
        let (x, z) = (i as u32 % vx, i as u32 / vx);
        if x + 1 != vx {
            assert_eq!(s, o, "vertex ({x}, {z}) away from the seam draws the original's colours");
        }
    }
    assert_ne!(seamless, original, "the apron lights the drawn edge");

    for scope in ["thumbnail", "readback", "deterministic"] {
        let guard: Box<dyn std::any::Any> = match scope {
            "thumbnail" => Box::new(framework::extension::render_scope::ThumbnailScope::enter()),
            "readback" => Box::new(framework::extension::render_scope::ReadbackScope::enter()),
            _ => Box::new(framework::clock::deterministic_on_this_thread(true)),
        };
        assert!(!crate::horizon_rules::seam_apron());
        assert_eq!(drawn_records(&live), original, "{scope}: the original's colours are drawn with no relight");
        assert_eq!(colour_records(&live), original, "{scope}: the stored colours are the original's");
        drop(guard);
        assert_eq!(drawn_records(&live), seamless, "{scope}: the seamless edge is drawn again once the scope ends");
    }
    assert!(live.set_seam_apron(None).is_some());
    assert_eq!(drawn_records(&live), original, "with the apron cleared the original's colours are drawn");
    assert_eq!(colour_records(&live), original);
}

/// Behaviour: a new apron's seamless edge colours are lit once, by the first draw that wants them, never inside a
/// thumbnail or readback, and nothing is drawn differently before. A relight of part of the terrain lights the
/// seamless colours of its rows with the same lighting as their stored colours, and leaves the other rows' as they
/// were; a relight of part of the terrain before the first seam lighting lights no seam. The stored colours are only
/// ever the lighting of the city's own normals.
/// Why: the seamless edge must follow the city's lighting as the rest of the terrain does (terraforming, the time of
/// day), with no relight the original would not do.
#[test]
fn seamless_edges_are_lit_once_and_follow_relights() {
    texture_tuning();
    let (vx, vz) = (17u32, 13u32);
    let whole = GridRect { x1: 0, y1: 0, x2: vx.cast_signed() - 1, y2: vz.cast_signed() - 1 };
    let rows = GridRect { x1: 0, y1: 2, x2: vx.cast_signed() - 1, y2: 4 };
    let _live = framework::clock::deterministic_on_this_thread(false);
    let _on = crate::horizon_rules::test_lock::horizon_on();
    let live = terrain(vx, vz, &hills, None);
    live.render_only.set(false);
    live.do_lighting_with(&RecordLighting(1), &whole);
    let original = colour_records(&live);
    assert!(!live.seam_colours_due(), "a city with no apron has no seam to light");

    let apron = TerrainApron { east: (0..vz).map(|z| hills(vx, z)).collect(), ..TerrainApron::default() };
    assert!(live.set_seam_apron(Some(apron.clone())).is_some());
    assert_eq!(drawn_records(&live), original, "the original's colours are drawn until the seam is lit");
    live.do_lighting_with(&RecordLighting(1), &rows);
    assert!(live.seam_colours.borrow().is_none(), "a part relit first lights no seam");
    for scope in ["thumbnail", "readback"] {
        let _guard: Box<dyn std::any::Any> = match scope {
            "thumbnail" => Box::new(framework::extension::render_scope::ThumbnailScope::enter()),
            _ => Box::new(framework::extension::render_scope::ReadbackScope::enter()),
        };
        assert!(!live.seam_colours_due(), "{scope}: the seam is not wanted");
        live.light_seam_if_due(&RecordLighting(1));
        assert!(live.seam_colours.borrow().is_none(), "{scope}: nothing is lit");
    }
    assert!(live.seam_colours_due(), "the live view wants the new apron's seam");
    live.light_seam_if_due(&RecordLighting(1));
    assert!(!live.seam_colours_due(), "the seam is lit once");
    assert_eq!(colour_records(&live), original, "lighting the seam leaves the stored colours");

    let seam = live.seam_edge_normals(&whole);
    let seamless = drawn_records(&live);
    let lit_with = |salt: u32, in_rows: &dyn Fn(u32) -> bool| {
        let mut want = colour_records(&live);
        for &(i, [x, y, z]) in &seam {
            let (vxi, vzi) = (i as u32 % vx, i as u32 / vx);
            let salt = if in_rows(vzi) { salt } else { 1 };
            want[i] = lit_record(&RecordLighting(salt), vxi, vzi, Vector3 { x, y, z });
        }
        want
    };
    assert_eq!(seamless, lit_with(1, &|_| true), "every seam vertex is lit with its seamless normal");

    live.do_lighting_with(&RecordLighting(2), &rows);
    assert_ne!(colour_records(&live), original, "the stored colours of the rows relit change");
    assert_eq!(
        drawn_records(&live),
        lit_with(2, &|z| (2..=4).contains(&z)),
        "the rows relit draw their seam with the new lighting, the others keep theirs"
    );

    assert!(live.set_seam_apron(None).is_some());
    assert!(live.seam_colours.borrow().is_none());
    assert_eq!(drawn_records(&live), colour_records(&live), "with no apron the stored colours are drawn");
    assert!(live.set_seam_apron(Some(apron)).is_some());
    assert!(live.seam_colours_due(), "an apron set again is lit again");
}
