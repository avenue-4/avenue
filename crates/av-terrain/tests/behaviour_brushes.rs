//! Behaviour tests of the terraform brushes of Terrain (`ApplyBrush`, the brush functions, the
//! brush descriptions read from the shipped exemplars of group 0x6a01fc2a, their costs, radii
//! and UI elements), through the facade only (docs/CONTRACT-TESTS.md). The brush textures are the
//! shipped FSH records (0x7ab50e44/0x891b0e1a). Every fact about a brush's numbers comes from its
//! exemplar in `SimCity_1.dat` (dumped with tools/sc4lotcat.py's reader):
//! - `MayorValleyDefault` 0x0a33e37b: one component, type 0 (raise/lower), neutral 0x8a020204 =
//!   255, strength 0x8a020203 = 0.005, size 0x8a020202 = 48, cost 0x8a020101 = 10 per level;
//! - `MayorMountainHill` 0xea33e2fd: type 0 (size 60) and type 2 (size 32), cost 10, UI effects
//!   0xaa2ed800 = (0xea3169e6, 24), 0xaa2ed801 = (0xea3169e6, 23), 0xaa2ed804/805 = 713831040;
//! - `MayorLevelBrush` 0x4a524342: type 5 (level), strength 3.0, size 48, cost 10;
//! - `GodMountainHill` 0xaa33e18f: sizes 900 and 700 at level 0, no cost property.

// Each integration test file is its own crate, so sharing the helper module is intended.
#[allow(clippy::duplicate_mod)]
mod common;

use av_testkit::api::*;
use av_testkit::original;
use common::*;
use framework::cast::*;

const MAYOR_VALLEY: u32 = 0x0a33_e37b;
const MAYOR_MOUNTAIN: u32 = 0xea33_e2fd;
const MAYOR_LEVEL: u32 = 0x4a52_4342;
const GOD_MOUNTAIN_HILL: u32 = 0xaa33_e18f;

/// The parameters the terraform tool and the `ApplyTerrainBrush` command fill: a click at (x, z)
/// (no stroke), the terrain's default level (size -1), redisplay on, unit scales, the target
/// altitude.
fn click(x: f32, z: f32, altitude: f32) -> TerrainBrushParameters {
    TerrainBrushParameters {
        start_x: x,
        start_z: z,
        x,
        z,
        size: -1,
        amount: 1,
        scale_a: 1.0,
        scale_b: 1.0,
        altitude,
        ..Default::default()
    }
}

/// Behaviour: `GetBrushExemplarID` maps the seven brush types to their exemplars and refuses type 7 (the table's eighth entry is 0).
/// Why: the god-mode brush buttons find their brush through it.
#[test]
fn brush_types_map_to_their_exemplars() {
    let f = original!("cSTETerrain::GetBrushExemplarID", "table false for type 7");
    let t = terrain(4);
    let want = [0xea31_2ef9, 0xca31_3035, 0xea31_2f77, 0x2a31_2f97, 0xea31_3bb9, 0x8a31_301c, 0x2a31_304e];
    for (ty, &id) in want.iter().enumerate() {
        let mut out = 0;
        assert!(t.t.get_brush_exemplar_id(TerrainBrushTypes(ty.trunc::<u32>()), &mut out), "{f}");
        assert_eq!(out, id, "{f}: type {ty}");
    }
    let mut out = 1;
    assert!(!t.t.get_brush_exemplar_id(TerrainBrushTypes::INVALID, &mut out), "{f}");
    assert_eq!(out, 0, "{f}: the eighth entry is written anyway");
}

/// Behaviour: the cost of one application is the brush's cost vector at the terrain's level: 10 for the mayor brushes, 0 for a god brush without the property, and 32 for a brush that is not loaded.
/// Why: the mayor-mode terraform tool charges this per application (the god mode is free).
#[test]
fn brush_costs_come_from_the_exemplar() {
    let f = original!("cSTETerrain::GetCostPerBrushApplication", "cost vector at the level; 32 when unknown");
    let read = original!("cSTETerrain::ReadBrushWholeProperties", "0x8a020101 costs, zeros without");
    let t = terrain(4);
    if !t.has_game_data() {
        return;
    }
    assert_eq!(t.t.get_cost_per_brush_application(MAYOR_VALLEY), 10, "{read}");
    assert_eq!(t.t.get_cost_per_brush_application(MAYOR_LEVEL), 10, "{read}");
    assert_eq!(t.t.get_cost_per_brush_application(GOD_MOUNTAIN_HILL), 0, "{read}");
    assert_eq!(t.t.get_cost_per_brush_application(0x1234_5678), 32, "{f}");
}

/// Behaviour: a brush's radius is the largest component size at the level (`MayorMountainHill`: max(60, 32), `GodMountainHill`: max(900, 700)), and its UI elements are the exemplar's four effects (the missing ones (0xea3169e6, 4) and (0xea3169e6, 3)) and two values.
/// Why: the brush cursor's circle and the tool's sound and effect come from these.
#[test]
fn brush_radius_and_ui_elements_come_from_the_exemplar() {
    let radius = original!("cSTETerrain::BrushRadius", "the radii at the level");
    let comp = original!("cSTETerrain::ReadBrushComponentProperties", "the component sizes raise the radii");
    let ui = original!("cSTETerrain::GetUIElementsForBrush", "40 bytes from description +0x7c");
    let uiread =
        original!("cSTETerrain::ReadBrushUIProperties", "effects 0xaa2ed800..803 with defaults, values 804/805");
    let t = terrain(4);
    if !t.has_game_data() {
        return;
    }
    assert_eq!(t.t.brush_radius(MAYOR_MOUNTAIN), 60.0, "{radius} {comp}");
    assert_eq!(t.t.brush_radius(GOD_MOUNTAIN_HILL), 900.0, "{radius} {comp}");
    let mut e = TerrainUIElementsForBrush::default();
    assert!(t.t.get_ui_elements_for_brush(MAYOR_MOUNTAIN, &mut e), "{ui}");
    assert_eq!(
        e,
        TerrainUIElementsForBrush {
            effect0_id: 0xea31_69e6,
            effect0_n: 24,
            effect1_id: 0xea31_69e6,
            effect1_n: 23,
            effect2_id: 0xea31_69e6,
            effect2_n: 4,
            effect3_id: 0xea31_69e6,
            effect3_n: 3,
            value0: 713_831_040,
            value1: 713_831_040,
        },
        "{uiread}"
    );
    assert!(!t.t.get_ui_elements_for_brush(0x1234_5678, &mut e), "{ui}: unknown brush");
}

/// Behaviour: `ApplyBrush` of a brush that is not loaded answers false, after first resetting the parameters' dirty rect to `kEmptyRect`.
/// Why: a stale brush ID from the UI must not touch the land.
#[test]
fn an_unknown_brush_changes_nothing() {
    let f = original!("cSTETerrain::ApplyBrush", "kEmptyRect, then false for an unknown brush");
    let t = terrain(8);
    let mut p = click(64.0, 64.0, 300.0);
    p.dirty_rect = rect(1, 2, 3, 4);
    let before = t.altitudes();
    assert!(!t.t.apply_brush(0x1234_5678, &mut p), "{f}");
    assert_eq!(p.dirty_rect, rect(i32::MAX, i32::MAX, i32::MIN, i32::MIN), "{f}");
    assert_eq!(t.altitudes(), before, "{f}");
}

/// Behaviour: a raise/lower component moves each vertex under the brush texture by |texel - neutral| * strength: `MayorValleyDefault` (neutral 255, strength 0.005) lowers every touched vertex by (255 - texel) * 0.005, a whole number of 0.005 steps between 0 and 1.275, most at the click; vertices beyond the brush's reach stay; the dirty rect covers what moved.
/// The brush's orientation is random (sRand), so the test checks what does not depend on it.
/// Texels at the neutral value do nothing; texels above it raise the vertex and texels below it lower the vertex, each scaled by the strength. The component's strength and size are scaled by the level's values.
/// Why: this is the mayor's valley tool; its depth per click is the game's terraform speed.
#[test]
fn a_valley_brush_lowers_by_the_texel_times_the_strength() {
    let comp = original!(
        "cSTETerrain::ApplyBrushComponents",
        "level +0xdc, strength and size by level, BrushFnRaiseLower over the texture"
    );
    let f = original!("cSTETerrain::BrushFnRaiseLower", "|texel - neutral| * strength");
    let t = terrain(16);
    if !t.has_game_data() {
        return;
    }
    let mut p = click(128.0, 128.0, 300.0);
    assert!(t.t.apply_brush(MAYOR_VALLEY, &mut p), "{comp}");
    let n = t.n();
    let mut moved = Vec::new();
    for z in 0..n {
        for x in 0..n {
            let d = 300.0 - t.alt(x, z);
            if d != 0.0 {
                moved.push((x, z, d));
            }
        }
    }
    assert!(!moved.is_empty(), "{comp}: the click moved the land");
    for &(x, z, d) in &moved {
        let k = (d / 0.005).round();
        assert!(d > 0.0 && (1.0..=255.0).contains(&k), "{f}: ({x},{z}) lowered by {d}");
        assert!((300.0f32 - k * 0.005 - (300.0 - d)).abs() < 1e-4, "{f}: ({x},{z}) by a whole number of steps: {d}");
        // Size 48 m around the click: at most 24 * sqrt(2) m away, plus the vertex grid.
        assert!(((x - 8) * 16).pow(2) + ((z - 8) * 16).pow(2) <= 51 * 51, "{comp}: ({x},{z}) beyond the size");
        let r = p.dirty_rect;
        assert!(r.x1 <= x && x <= r.x2 && r.y1 <= z && z <= r.y2, "{comp}: ({x},{z}) outside the dirty rect {r:?}");
    }
    let deepest = moved.iter().map(|m| m.2).fold(0.0, f32::max);
    assert_eq!(300.0 - t.alt(8, 8), deepest, "{f}: the click's vertex goes deepest");
    let before = t.altitudes();
    assert!(t.t.apply_brush(MAYOR_VALLEY, &mut p), "{comp}");
    let twice = 300.0 - t.alt(8, 8);
    assert!((twice - 2.0 * deepest).abs() < 1e-4, "{f}: a second click lowers as much again ({twice} vs {deepest})");
    assert!(t.altitudes().iter().zip(&before).all(|(a, b)| a <= b), "{f}: a valley brush never raises");
}

/// Behaviour: a smoothing component moves earth from a vertex down to each neighbour that is lower by more than the talus threshold: what one loses the other gains, so the land's total height is kept; flat land does not move. `SmoothingBrush` 0xea313bb9 (type 2, strength 0.2, size 1000) on a 100 m spike lowers the spike and raises its eight neighbours.
/// Each neighbour (cross neighbours and diagonals) contributes the height excess over the threshold, scaled by the value and strength / 256.
/// A smoothing component with strength above 1 is clamped to 1.
/// Why: the smoothing tool, the erosion and the edge reconciliation rely on it keeping the earth.
#[test]
fn a_smoothing_brush_moves_earth_without_creating_it() {
    let f = original!(
        "cSTETerrain::BrushFnSmoothen",
        "moves (d - threshold) * value * strength / 256 to each lower neighbour"
    );
    const SMOOTHING: u32 = 0xea31_3bb9;
    let t = terrain(16);
    if !t.has_game_data() {
        return;
    }
    let mut p = click(128.0, 128.0, 300.0);
    t.t.apply_brush(SMOOTHING, &mut p);
    assert!(t.altitudes().iter().all(|&h| h == 300.0), "{f}: flat land stays");
    t.t.set_altitude_at_vertex(8, 8, 400.0);
    let sum = |t: &Terrain| t.altitudes().iter().map(|&h| f64::from(h)).sum::<f64>();
    let before = sum(&t);
    let mut p = click(128.0, 128.0, 300.0);
    t.t.apply_brush(SMOOTHING, &mut p);
    assert!(t.alt(8, 8) < 400.0, "{f}: the spike goes down: {}", t.alt(8, 8));
    for (x, z) in [(7, 7), (8, 7), (9, 7), (7, 8), (9, 8), (7, 9), (8, 9), (9, 9)] {
        assert!(t.alt(x, z) > 300.0, "{f}: neighbour ({x},{z}) goes up");
    }
    assert!((sum(&t) - before).abs() < 1e-2, "{f}: the total height is kept: {} vs {before}", sum(&t));
}

/// Behaviour: a level component steps each touched vertex towards the target altitude by texel * strength / 256 and lands on it exactly (`SetAltitude`) when the step would reach it; it never overshoots. `MayorLevelBrush` (strength 3) levels the click's vertex from 300 to 310 in a few applications and stays there.
/// Why: the level tool flattens for roads and lots; the exact landing makes the plateau flat.
#[test]
fn a_level_brush_lands_on_the_target_altitude() {
    let f = original!("cSTETerrain::BrushFnLevel", "steps of value * strength / 256, SetAltitude when reached");
    let t = terrain(16);
    if !t.has_game_data() {
        return;
    }
    let mut p = click(128.0, 128.0, 310.0);
    t.t.apply_brush(MAYOR_LEVEL, &mut p);
    let first = t.alt(8, 8) - 300.0;
    assert!(first > 0.0 && first <= 3.0 * 255.0 / 256.0 + 1e-4, "{f}: one step of at most 255 * 3 / 256: {first}");
    for _ in 0..10 {
        let mut p = click(128.0, 128.0, 310.0);
        t.t.apply_brush(MAYOR_LEVEL, &mut p);
    }
    assert_eq!(t.alt(8, 8), 310.0, "{f}: exactly the target");
    assert!(t.altitudes().iter().all(|&h| (300.0..=310.0).contains(&h)), "{f}: no vertex overshoots");
}
