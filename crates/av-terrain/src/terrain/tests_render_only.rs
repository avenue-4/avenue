//! The render-only terrain (a neighbouring city of the region, only drawn): built from a city's saved records, it
//! textures as the open city's terrain does after a load, without a city, a weather simulator or any game service,
//! and without moving the shared random generator the open city's textures and brushes draw from.

use super::*;
use crate::surface_water::{SurfaceWater, TWaterInfo};
use av_testkit::RamSegment;

/// The moisture type (0 to 15) of the test cities at a world position, a pattern over the cells.
pub(crate) fn moisture_at(x: f32, z: f32) -> i32 {
    ((x / 16.0).trunc_sat::<i32>() * 3 + (z / 16.0).trunc_sat::<i32>()) % 16
}

/// The texture tuning every terrain reads: the randomisation grid sizes and the family grids built from them, a
/// surface cover entry for every id, a cover map that gives ids 1 to 7, and texture bindings of 1 to 4 textures at
/// every zoom (so the family member a vertex gets shows in its texture).
pub(crate) fn texture_tuning() {
    set_tunables(TerrainTunables::default());
    let point = |x: f32, y: f32| av_iface::ResponseCurve_ResponseCurveData { x, y, ..Default::default() };
    let curve = ResponseCurve { data: vec![point(0.0, 1.0), point(48.0, 0.0)], count: 2 };
    with_statics(|s| {
        s.texture_randomization_grid_size = vec![4, 8, 16, 32, 64];
        s.surface_cover_textures.clear();
        for id in 0..32 {
            let info = TSurfaceCoverInfo {
                extent: 0.75,
                reserved: 0,
                curves: std::array::from_fn(|_| curve.clone()),
                spread: [3; 5],
                last_x: [48.0; 5],
            };
            s.surface_cover_textures.insert(id, info);
        }
    });
    with_s_rand(|r| Terrain::determine_texture_family_members_for_grid_cells_sized(r, 257));
    with_surface_cover_map(|m| {
        for (i, id) in m.iter_mut().enumerate() {
            *id = 1 + (i % 7).trunc::<u32>();
        }
    });
    crate::terrain_view3_d::with_view_statics(|s| {
        s.cur_terrain_type = 0;
        s.terrain_textures_loaded = [true; 5];
        for zoom in 0..5 {
            s.terrain_texture_binding[zoom] = (0..64)
                .map(|i| Some(Rc::new(av_api::s3dlib::TextureBindingRef::standalone(vec![0; 1 + i % 4]))))
                .collect();
        }
    });
}

/// A city's terrain records: `cells_x` x `cells_z` cells of rolling hills around `base` metres, the low ground under
/// water, a few vertices flagged as cliffs, and the test moisture.
pub(crate) fn records(cells_x: u32, cells_z: u32, base: f32) -> RenderTerrainRecords {
    let sea = read_statics_19d().k_sea_level;
    let (vx, vz) = (cells_x + 1, cells_z + 1);
    let mut altitudes = Vec::new();
    let mut flags = Vec::new();
    let mut water = Vec::new();
    for z in 0..vz {
        for x in 0..vx {
            let (xf, zf) = (x.to_f32_lossy(), z.to_f32_lossy());
            let altitude = base + 12.0 * (xf * 0.7).sin() * (zf * 0.45).cos() + xf * 0.6;
            altitudes.push(altitude);
            flags.push(if (x * 7 + z * 3) % 29 == 0 { 8 } else { 0 });
            water.push(TWaterInfo { depth: (sea - altitude).max(0.0), ..TWaterInfo::default() });
        }
    }
    let min_height = altitudes.iter().copied().fold(f32::MAX, f32::min);
    let max_height = altitudes.iter().copied().fold(f32::MIN, f32::max);
    RenderTerrainRecords {
        vertex_count_x: vx,
        vertex_count_z: vz,
        min_height,
        max_height,
        misc_value: 1.5,
        size_type: 0,
        altitudes,
        flags,
        sea_level: sea,
        water: Some(water),
        zoom: 2,
        moisture: Some(Rc::new(moisture_at)),
        apron: None,
    }
}

/// A weather simulator that answers the test moisture.
struct Weather;
impl Object for Weather {}
impl FakeWeatherSimulatorInterface for Weather {
    fn update_moisture(&self, _: &GridRect<i32>) {}
    fn get_moisture_type(&self, x: f32, z: f32) -> i32 {
        moisture_at(x, z)
    }
}

/// The open city's terrain from the same records, built the way the game builds it: `init` sizes the terrain from
/// the city, `load` reads the misc, altitude and vertex property records of the save, the surface water reads its
/// record, and the post-city init textures the whole terrain with the moisture of the weather simulator.
fn live_load(r: &RenderTerrainRecords) -> Rc<Terrain> {
    let t = Terrain::new_rc();
    // What `init` derives from the city's cell counts and the terrain tuning.
    let (cx, cz) = (r.vertex_count_x - 1, r.vertex_count_z - 1);
    let (vx, vz) = (r.vertex_count_x, r.vertex_count_z);
    t.cell_count_x.set(cx.cast_signed());
    t.cell_count_z.set(cz.cast_signed());
    t.last_cell_x.set(cx - 1);
    t.last_cell_z.set(cz - 1);
    t.vert_count_x.set(vx);
    t.vert_count_z.set(vz);
    t.vertex_count.set(vx * vz);
    t.double_cell_count_x.set(cx << 1);
    t.double_cell_count_x_minus_1.set((cx << 1).cast_signed() - 1);
    t.terrain_rect.set(GridRect { x1: 0, y1: 0, x2: cx.cast_signed(), y2: cz.cast_signed() });
    t.world_size_x.set(cx.to_f32_lossy() * 16.0);
    t.world_size_z.set(cz.to_f32_lossy() * 16.0);
    t.city_size_type.set(r.size_type);
    let range = (read_statics_19d().k_water_proximity_range_factor * 64.0).trunc_sat::<i32>();
    t.water_proximity_range.set(range.clamp(0, 255).trunc::<u8>());
    *t.water_proximity.borrow_mut() = vec![vec![0; vx as usize]; vz as usize];
    t.triangle_grid_iterator.set([1, 16]);
    t.sea_level.set(r.sea_level);
    let w = vx.cast_signed();
    t.neighbor_offsets.set([-1, !w, -w, 1 - w, 1, w + 1, w, w - 1]);
    *t.vertices.borrow_mut() = vec![TVertex::default(); (vx * vz) as usize];
    t.normals_a.borrow_mut().resize((cx << 1) as usize, Vector3::default());
    t.normals_b.borrow_mut().resize((cx << 1) as usize, Vector3::default());
    *t.water_levels_temp.borrow_mut() = vec![0.0; (vx * vz) as usize];
    // What `load` reads from the save.
    let seg = RamSegment::new();
    let mut misc = 2u16.to_le_bytes().to_vec();
    misc.extend(vx.to_le_bytes());
    misc.extend(vz.to_le_bytes());
    misc.extend(0i32.to_le_bytes());
    for f in [r.min_height, r.max_height, r.misc_value] {
        misc.extend(f.to_le_bytes());
    }
    seg.set_record(TERRAIN_MISC_TYPE, TERRAIN_RECORD_GROUP, 3, misc);
    let mut altitudes = 2u16.to_le_bytes().to_vec();
    r.altitudes.iter().for_each(|a| altitudes.extend(a.to_le_bytes()));
    seg.set_record(TERRAIN_ALTITUDES_TYPE, TERRAIN_RECORD_GROUP, 1, altitudes);
    let mut flags = 1u16.to_le_bytes().to_vec();
    r.flags.iter().for_each(|f| flags.extend(f.to_le_bytes()));
    seg.set_record(TERRAIN_VERTEX_PROPERTIES_TYPE, TERRAIN_RECORD_GROUP, 2, flags);
    assert!(t.load(Some(&seg.segment())) && t.loaded.get(), "the records load");
    let water = SurfaceWater::new();
    *water.water.borrow_mut() = r.water.clone().expect("the test records carry water");
    *t.surface_water.borrow_mut() = Some(water);
    // The post-city init: the view's zoom, then the texturing of the whole terrain.
    *t.weather_sim.borrow_mut() = Some(Rc::new(Weather));
    t.brush_index.set(r.zoom);
    let whole = t.terrain_rect.get();
    t.calculate_normals_and_assign_cliff_textures(&whole);
    let mut whole = t.terrain_rect.get();
    t.assign_surface_textures_and_colors(&mut whole);
    t
}

fn vertex_bytes(t: &Terrain) -> Vec<[u8; 36]> {
    t.vertices.borrow().iter().map(TVertex::to_bytes).collect()
}

/// Behaviour: a render-only terrain built from a city's records has, byte for byte, the vertices (altitudes, flags,
/// normals, colours and the three texture layers), the water proximity and the water of the same city loaded as the
/// open city and textured by its post-city init; and building it leaves the shared random generator where it was.
/// Why: the neighbouring cities of the region are drawn with the open city's renderer, so their ground must look as
/// it would when the player opens them; the open city's later textures and brushes draw from the same generator, so
/// a neighbour must not shift them.
#[test]
fn render_only_terrain_matches_live_load() {
    texture_tuning();
    let live = live_load(&records(24, 20, 300.0));
    let before = with_s_rand(|r| r.raw_state());
    let neighbour = Terrain::new_render_only(records(24, 20, 300.0));
    assert_eq!(with_s_rand(|r| r.raw_state()), before, "the shared generator did not move");
    let textured = vertex_bytes(&live).iter().filter(|v| v[0x16..0x22] != [0; 12]).count();
    assert!(textured > 0, "the test terrain gets surface textures");
    assert_eq!(vertex_bytes(&neighbour), vertex_bytes(&live));
    assert_eq!(*neighbour.water_proximity.borrow(), *live.water_proximity.borrow());
    assert_eq!(*neighbour.water().water.borrow(), *live.water().water.borrow());
    assert_eq!(neighbour.terrain_rect.get(), live.terrain_rect.get());
    assert_eq!(
        (neighbour.min_height.get(), neighbour.max_height.get(), neighbour.misc_terrain_value.get()),
        (live.min_height.get(), live.max_height.get(), live.misc_terrain_value.get())
    );
}

/// Behaviour: a city saved without a water record gets the water the game gives a city that has never simulated
/// its water: every vertex at sea level, its depth the sea level less its altitude and every other field zero.
/// Why: the live surface water resets the whole city to sea level when it starts and only a saved record overrides
/// that, so an unfounded neighbour's rivers and coast are full; reading the missing record as dry ground drew the
/// neighbour's riverbeds empty right where the open city's river crosses into it.
#[test]
fn render_only_without_water_record_fills_to_sea_level() {
    texture_tuning();
    // Centre the hills just above the sea level so part of the ground lies below it whatever the sea level is.
    let mut r = records(16, 12, read_statics_19d().k_sea_level + 4.0);
    r.water = None;
    let sea = r.sea_level;
    let altitudes = r.altitudes.clone();
    let t = Terrain::new_render_only(r);
    let water = t.water();
    let water = water.water.borrow();
    assert_eq!(water.len(), altitudes.len());
    assert!(altitudes.iter().any(|&a| a < sea), "the test terrain has ground under the sea level");
    for (w, &a) in water.iter().zip(&altitudes) {
        assert_eq!(*w, TWaterInfo { depth: sea - a, ..TWaterInfo::default() });
    }
}

/// Behaviour: a render-only terrain, its water and its overlay manager are built with no game context at all (no
/// city, weather simulator, message server or simulator), and none of them is published where the game looks up
/// its own terrain, water or overlay managers. Without moisture in the records it reads moisture type 0.
/// Why: the neighbours are loaded from their saves while another city is open; nothing of theirs may reach the open
/// city's game objects.
#[test]
fn render_only_needs_no_city() {
    texture_tuning();
    assert!(ctx().try_city().is_none(), "no city is open on this thread");
    let mut r = records(16, 16, 300.0);
    r.moisture = None;
    r.water = None;
    let t = Terrain::new_render_only(r);
    assert!(t.render_only.get() && t.loaded.get() && !t.initialized.get());
    assert!(t.city.borrow().is_none() && t.weather_sim.borrow().is_none() && t.simulator.borrow().is_none());
    let water = t.water();
    assert_eq!(water.water.borrow().len(), 17 * 17, "the water is sized to the terrain");
    let as_water = Rc::clone(&water) as Rc<dyn SurfaceWaterInterface>;
    assert!(SurfaceWater::concrete(&as_water).is_none(), "the water is not published");
    let as_terrain = Rc::clone(&t) as Rc<dyn av_iface::TerrainInterface>;
    assert!(Terrain::concrete(&as_terrain).is_none(), "the terrain is not published");
    let overlays = crate::overlay_manager::OverlayManager::new_render_only(16, 16);
    let as_overlay = overlays as Rc<dyn OverlayManagerInterface>;
    assert!(crate::overlay_manager::OverlayManager::concrete(&as_overlay).is_none());
}
