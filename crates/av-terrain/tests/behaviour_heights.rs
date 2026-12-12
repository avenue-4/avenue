//! Behaviour tests of Terrain's height map: Init and Create, the vertex edits (`SetAltitude`,
//! `SetAltitudeAtVertex`, Raise/LowerVertex through them, `LockAltitude`, `ChangeTerrainLevel`), the
//! sea level and the queries, through the facade only (docs/CONTRACT-TESTS.md). The tunables
//! are the shipped ones (`SimCity_1.dat`, exemplar 0x6534284a/0x88cd66e9/1): kSeaLevel 250
//! (0x48cd7b21), kDefaultTerrainHeight 300 (0x48cd7b2a), kMaxTerrainHeight 2500 (0x48cd7b26),
//! kMinTerrainHeight 20 (0x48cd7b27); a test that needs them skips without the game.

mod common;

use av_testkit::original;
use common::*;

/// Init sizes the grid from the city (cells + 1 vertices per side) and, nothing being loaded, Create makes it flat at kDefaultTerrainHeight with the water reset to the sea level (kSeaLevel): every depth is sea level - altitude (-50: negative is dry land).
/// The terrain and the surface water join the simulator as agents 6 (terrain) and 4 (surface water), both registered with 2, the terrain first.
/// Why: a new city starts from this flat land; the sea level decides which vertices are water.
#[test]
fn a_new_city_is_flat_at_the_default_height_above_the_sea() {
    let init = original!("cSTETerrain::Init", "cells + 1 vertices, sea level kSeaLevel, AddAgent 6 cSTETerrain 2");
    let create = original!("cSTETerrain::Create", "flat at kDefaultTerrainHeight, water reset to sea level");
    let reset = original!("cSTESurfaceWater::ResetWaterToSeaLevel", "depth = sea level - altitude");
    let t = terrain(8);
    if !t.has_game_data() {
        return;
    }
    assert_eq!(t.t.cell_count_x(), 8, "{init}");
    assert_eq!(t.t.cell_count_z(), 8, "{init}");
    assert_eq!(t.t.get_vert_index(8, 8), 80, "{init}: 9 vertices per row");
    assert_eq!(t.t.get_sea_level(), 250.0, "{init}");
    assert!(t.altitudes().iter().all(|&a| a == 300.0), "{create}");
    assert_eq!((t.t.min_height(), t.t.max_height()), (300.0, 300.0), "{create}");
    assert!((0..9).all(|z| (0..9).all(|x| t.depth(x, z) == -50.0 && t.t.is_land_vertex(x.cast_unsigned(), z.cast_unsigned()))), "{reset}");
    assert_eq!(t.t.number_of_water_vertices_rect(&rect(0, 0, 8, 8)), 0, "{create}");
    assert_eq!(
        *t.sim.agents.borrow(),
        vec![(6, "cSTETerrain".to_string(), 2), (4, "cSTESurfaceWater".to_string(), 2)],
        "{init}: the terrain's AddAgent comes before the surface water's Init"
    );
}

/// SetAltitude(i, h) keeps the water level of a wet vertex (depth = old altitude + old depth - h); a dry vertex gets water only when the sea is above the new height (depth = sea - h), and otherwise keeps its old depth (a stale value, not sea - h).
/// Locked vertices are left untouched.
/// Why: the level brush and the lot leveller call it; a dug vertex below the sea fills with water, a lake keeps its surface while its bed moves.
#[test]
fn set_altitude_keeps_the_water_level_and_floods_below_the_sea() {
    let f = original!("cSTETerrain::SetAltitude", "wet: level kept; dry: sea - h only when the sea is above h");
    let t = terrain(4);
    if !t.has_game_data() {
        return;
    }
    let i = t.t.get_vert_index(2, 2);
    t.t.set_altitude_by_index(i, 260.0);
    assert_eq!((t.alt(2, 2), t.depth(2, 2)), (260.0, -50.0), "{f}: dry and above the sea: the old depth stays");
    t.t.set_altitude_by_index(i, 200.0);
    assert_eq!((t.alt(2, 2), t.depth(2, 2)), (200.0, 50.0), "{f}: below the sea: depth = 250 - 200");
    assert!(t.t.is_water_vertex(2, 2) && !t.t.is_land_vertex(2, 2), "{f}");
    t.t.set_altitude_by_index(i, 230.0);
    assert_eq!(t.depth(2, 2), 20.0, "{f}: wet: the level 250 stays, depth = 250 - 230");
    t.t.set_altitude_by_index(i, 300.0);
    assert_eq!(t.depth(2, 2), -50.0, "{f}: wet raised above its level: depth = 250 - 300");
    assert_eq!(t.alt(1, 2), 300.0, "{f}: one vertex only");
}

/// SetAltitudeAtVertex(x, z, h) raises or lowers the vertex by the difference (`RaiseVertex` / `LowerVertex`), which clamp to [kMinTerrainHeight, kMaxTerrainHeight] (20 and 2500 in the shipped tunables) and set the depth to sea level - altitude.
/// Why: the terraform brushes move vertices through these; the clamps are the game's height limits.
#[test]
fn vertex_edits_clamp_to_the_terrain_height_limits() {
    let at = original!("cSTETerrain::SetAltitudeAtVertex", "raise or lower by the difference");
    let raise = original!("cSTETerrain::RaiseVertex", "capped at kMaxTerrainHeight, depth = sea - alt");
    let lower = original!("cSTETerrain::LowerVertex", "floored at kMinTerrainHeight, depth = sea - alt");
    let t = terrain(4);
    if !t.has_game_data() {
        return;
    }
    t.t.set_altitude_at_vertex(1, 3, 512.5);
    assert_eq!((t.alt(1, 3), t.depth(1, 3)), (512.5, 250.0 - 512.5), "{at}");
    t.t.set_altitude_at_vertex(1, 3, 9000.0);
    assert_eq!((t.alt(1, 3), t.depth(1, 3)), (2500.0, -2250.0), "{raise}");
    t.t.set_altitude_at_vertex(1, 3, -40.0);
    assert_eq!((t.alt(1, 3), t.depth(1, 3)), (20.0, 230.0), "{lower}");
    assert!(t.t.is_water_vertex(1, 3), "{lower}: 230 deep");
}

/// LockAltitude(rect, true) freezes the vertices of the rect (inclusive): `SetAltitude`, `SetAltitudeAtVertex` and `ChangeTerrainLevel` leave them; LockAltitude(rect, false) frees them.
/// Why: a lot or a network locks the ground under it; terraforming must not move it.
#[test]
fn locked_vertices_ignore_every_edit() {
    let lock = original!("cSTETerrain::LockAltitude", "flag 0x4000 over the inclusive rect");
    let t = terrain(4);
    if !t.has_game_data() {
        return;
    }
    t.t.lock_altitude(&mut rect(1, 1, 2, 2), true);
    t.t.set_altitude_by_index(t.t.get_vert_index(1, 1), 100.0);
    t.t.set_altitude_at_vertex(2, 2, 700.0);
    t.t.change_terrain_level(true, 40.0);
    assert_eq!(
        [t.alt(1, 1), t.alt(2, 1), t.alt(1, 2), t.alt(2, 2)],
        [300.0; 4],
        "{lock}: the four locked vertices stay"
    );
    assert_eq!(
        (t.alt(0, 0), t.alt(3, 2), t.alt(2, 3)),
        (340.0, 340.0, 340.0),
        "{lock}: the rect is inclusive, nothing else"
    );
    t.t.lock_altitude(&mut rect(1, 1, 2, 2), false);
    t.t.set_altitude_at_vertex(2, 2, 700.0);
    assert_eq!(t.alt(2, 2), 700.0, "{lock}: unlocked");
}

/// ChangeTerrainLevel(raise, amount) raises or lowers every vertex by `amount`, with the vertex clamps, then redisplays the terrain.
/// `GetDefaultTerrainRaiseLowerAmount` is kTerrainRaiseLowerAmount (40 shipped).
/// Why: the god-mode "raise/lower whole terrain" buttons step by that amount.
#[test]
fn change_terrain_level_moves_every_vertex() {
    let f = original!("cSTETerrain::ChangeTerrainLevel", "RaiseVertex/LowerVertex of every vertex");
    let amt = original!("cSTETerrain::ReadTuningParameters", "kTerrainRaiseLowerAmount = 0x48cd7b73");
    let t = terrain(4);
    if !t.has_game_data() {
        return;
    }
    assert_eq!(t.t.get_default_terrain_raise_lower_amount(), 40.0, "{amt}");
    t.t.set_altitude_at_vertex(0, 0, 40.0);
    t.t.change_terrain_level(false, 40.0);
    assert_eq!(t.alt(0, 0), 20.0, "{f}: clamped at kMinTerrainHeight");
    assert!(t.altitudes()[1..].iter().all(|&a| a == 260.0), "{f}");
    assert_eq!(t.depth(4, 4), -10.0, "{f}: depth = sea - alt");
    t.t.change_terrain_level(true, 40.0);
    assert_eq!((t.alt(0, 0), t.alt(4, 4)), (60.0, 300.0), "{f}");
}

/// `SetSeaLevel` accepts [kMinSeaLevel, kMaxSeaLevel] (-10 and 200 shipped): it stores the level, resets every depth to level - altitude and posts a notification message; outside it answers false and changes nothing.
/// The shipped kSeaLevel (250) is itself above kMaxSeaLevel, so a new city's sea cannot be set back to it.
/// `ChangeSeaLevel` steps the sea level by kSeaRaiseLowerAmount (5).
/// Why: the water slider of the region and the god tools move the sea through these.
#[test]
fn the_sea_level_moves_only_inside_its_range() {
    let set = original!("cSTETerrain::SetSeaLevel", "range check, reset the water, post 0x89171496");
    let step = original!("cSTETerrain::ChangeSeaLevel", "SetSeaLevel(sea +/- kSeaRaiseLowerAmount)");
    let range =
        original!("cSTETerrain::ReadTuningParameters", "0x48cd7b70.. kMinSeaLevel, kMaxSeaLevel, kSeaRaiseLowerAmount");
    let t = terrain(4);
    if !t.has_game_data() {
        return;
    }
    t.w.clear_sent();
    assert!(
        !t.t.set_sea_level(250.0) && !t.t.change_sea_level(true) && !t.t.change_sea_level(false),
        "{range}: 250 > 200"
    );
    assert!(!t.t.set_sea_level(-10.5) && !t.t.set_sea_level(200.5), "{set}");
    assert!(t.w.sent().is_empty(), "{set}: nothing posted when refused");
    assert_eq!(t.t.get_sea_level(), 250.0, "{set}");
    t.t.set_altitude_at_vertex(3, 3, 100.0);
    assert!(t.t.set_sea_level(200.0), "{set}: the upper bound is in");
    assert_eq!(t.t.get_sea_level(), 200.0, "{set}");
    assert_eq!((t.depth(3, 3), t.depth(0, 0)), (100.0, -100.0), "{set}: every depth reset to level - altitude");
    let ids: Vec<u32> = t.w.sent().iter().map(|m| m.id).collect();
    assert_eq!(ids, vec![0x8917_1496], "{set}: posted (the redisplay posts nothing without a view)");
    assert!(t.w.sent()[0].posted, "{set}: MessagePost");
    assert!(t.t.change_sea_level(false), "{step}");
    assert_eq!(t.t.get_sea_level(), 195.0, "{step}");
    assert!(t.t.set_sea_level(-10.0) && !t.t.change_sea_level(false), "{step}: -15 is below the range");
}

/// GetAltitude(x, z) interpolates on the cell's triangle: the cell is (x/16, z/16), the triangle the (0,1) corner's when the z offset >= the x offset, else the (1,0) corner's, and h = ((h11 - hk) * min + (hk - h00) * max) / 16 + h00. Outside the city it is 0.
/// `GetAltitudeAtNearestGrid` gives the nearest vertex's altitude (rounded to nearest).
/// Why: every occupant, the camera and the cursor stand at `GetAltitude`; a different triangle split floats buildings.
#[test]
fn get_altitude_interpolates_on_the_cell_triangle() {
    let f = original!("cSTETerrain::GetAltitude", "triangle by the offsets, plane interpolation");
    let near = original!("cSTETerrain::GetAltitudeAtNearestGrid", "nearest vertex");
    let t = terrain(4);
    if !t.has_game_data() {
        return;
    }
    t.t.set_altitude_at_vertex(1, 1, 400.0);
    assert_eq!(t.t.get_altitude(16.0, 16.0), 400.0, "{f}");
    assert_eq!(t.t.get_altitude(8.0, 8.0), 350.0, "{f}: on the diagonal");
    assert_eq!(t.t.get_altitude(4.0, 12.0), 325.0, "{f}: the (0,1) triangle");
    assert_eq!(t.t.get_altitude(12.0, 4.0), 325.0, "{f}: the (1,0) triangle");
    assert_eq!(t.t.get_altitude(24.0, 20.0), 350.0, "{f}: cell (1,1), the (1,0) triangle: 400 + (300 - 400) * 8 / 16");
    assert_eq!(t.t.get_altitude(20.0, 24.0), 350.0, "{f}: cell (1,1), the (0,1) triangle");
    assert_eq!(t.t.get_altitude(-1.0, 8.0), 0.0, "{f}: outside");
    assert_eq!(t.t.get_altitude(64.5, 8.0), 0.0, "{f}: outside");
    assert_eq!(t.t.get_altitude_at_nearest_grid(23.0, 9.0), 400.0, "{near}");
    assert_eq!(t.t.get_altitude_at_nearest_grid(25.0, 9.0), 300.0, "{near}");
}

/// `GetAltitudeAtVertex` and GetAltitude(int) answer 0 outside the grid; `GetTerrainGridIndex` is (int)(z/16) * vertices per row + (int)(x/16).
/// Why: callers probe neighbours past the edge and rely on the 0.
#[test]
fn queries_outside_the_grid_answer_zero() {
    let v = original!("cSTETerrain::GetAltitudeAtVertex", "0 outside the vertices");
    let i = original!("cSTETerrain::GetAltitude", "0 past the vertex count");
    let g = original!("cSTETerrain::GetTerrainGridIndex", "(int)(z/16) * +0x50 + (int)(x/16)");
    let t = terrain(4);
    if !t.has_game_data() {
        return;
    }
    assert_eq!((t.alt(5, 0), t.alt(0, 5), t.alt(-1, 0)), (0.0, 0.0, 0.0), "{v}");
    assert_eq!(
        (t.t.get_altitude_by_index(24), t.t.get_altitude_by_index(25), t.t.get_altitude_by_index(-1)),
        (300.0, 0.0, 0.0),
        "{i}"
    );
    assert_eq!(t.t.get_terrain_grid_index(40.0, 33.0), 2 * 5 + 2, "{g}");
}
