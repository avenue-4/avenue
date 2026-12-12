//! Behaviour tests of the water under the terrain (SurfaceWater's depths, draft clearance,
//! water type and bodies of water, Terrain's water counts) and of the terrain's cell flags
//! and own messages, through the facade only (docs/CONTRACT-TESTS.md). Shipped tunables: sea
//! level 250, default height 300.

mod common;

use av_testkit::{Msg, original};
use common::*;

/// Digs the vertices x0..=x1, z0..=z1 down to `h` (`SetAltitudeAtVertex`).
fn dig(t: &Terrain, x0: i32, x1: i32, z0: i32, z1: i32, h: f32) {
    for z in z0..=z1 {
        for x in x0..=x1 {
            t.t.set_altitude_at_vertex(x, z, h);
        }
    }
}

/// A vertex dug below the sea holds sea water: the surface water's depth is sea - altitude, and the cell's depth is the shallowest of its four corners (0 when one is dry).
/// A ship needs more than 5 of depth (`HasDraftClearance`). The water type is 0 on land, 2 when the surface is above the sea, and otherwise 3 (sea, whose surface is not above the sea level).
/// `NumberOfWaterVertices` counts the wet vertices of an inclusive rect.
/// Why: ships, seaports and water pipes ask these; a wrong corner rule strands a ferry.
#[test]
fn a_dug_hole_below_the_sea_holds_navigable_sea_water() {
    let depth = original!("cSTESurfaceWater::GetWaterDepthAtVertex", "the vertex's depth");
    let cell = original!("cSTESurfaceWater::GetWaterDepthForCell", "the shallowest corner, at least 0");
    let draft = original!("cSTESurfaceWater::HasDraftClearance", "cell depth > 5");
    let ty = original!("cSTESurfaceWater::GetWaterType", "0 land, 2 above the sea, 3 sea");
    let count = original!("cSTETerrain::NumberOfWaterVertices", "wet vertices of the inclusive rect");
    let t = terrain(6);
    if !t.has_game_data() {
        return;
    }
    dig(&t, 1, 3, 1, 3, 200.0);
    let sw = t.surface_water();
    assert_eq!(sw.get_water_depth_at_vertex(t.t.get_vert_index(2, 2)), 50.0, "{depth}");
    assert_eq!(sw.get_water_depth_at_vertex(t.t.get_vert_index(0, 0)), -50.0, "{depth}");
    assert_eq!(sw.get_water_depth_for_cell(1, 1), 50.0, "{cell}");
    assert_eq!(sw.get_water_depth_for_cell(0, 0), 0.0, "{cell}: a dry corner");
    assert!(sw.has_draft_clearance(2, 2) && !sw.has_draft_clearance(3, 3), "{draft}");
    t.t.set_altitude_at_vertex(2, 2, 246.0);
    assert!(!sw.has_draft_clearance(1, 1), "{draft}: 4 deep is not enough");
    assert_eq!((sw.get_water_type(2, 2), sw.get_water_type(0, 0)), (3, 0), "{ty}");
    assert_eq!(t.t.number_of_water_vertices_rect(&rect(0, 0, 6, 6)), 9, "{count}");
    assert_eq!(t.t.number_of_water_vertices_rect(&rect(3, 3, 6, 6)), 1, "{count}: inclusive");
    assert_eq!(t.t.number_of_water_vertices_rect(&rect(3, 3, 2, 6)), 0, "{count}: empty rect");
}

/// On message 0x26d31ec4 the surface water updates its neighbour connections and renumbers its bodies of water. Every cell of the body-of-water map is cleared, then, x outer and z inner, each navigable cell still 0 starts a flood fill with the next id (1, 2, ...). Two separate lakes get 1 and 2, and land stays 0.
/// Why: the seaports and the ferries connect only inside one body of water.
#[test]
fn separate_lakes_are_separate_bodies_of_water() {
    let msg = original!("cSTESurfaceWater::DoMessage", "0x26d31ec4: UpdateNeighborConnections, UpdateBodiesOfWater");
    let f = original!(
        "cSTESurfaceWater::UpdateBodiesOfWater",
        "clear, then flood fill each navigable cell with the next id"
    );
    let t = terrain(12);
    if !t.has_game_data() {
        return;
    }
    dig(&t, 1, 4, 1, 4, 200.0);
    dig(&t, 8, 10, 7, 10, 200.0);
    t.w.send(0x26d3_1ec4, Msg::new());
    let map = t.surface_water().get_body_of_water_map().expect("the body-of-water map");
    let id = |x, z| map.get_tract_value(x, z);
    assert_eq!((id(1, 1), id(3, 3), id(2, 1)), (1, 1, 1), "{f}: the first lake");
    assert_eq!((id(8, 7), id(9, 9)), (2, 2), "{f}: the second lake");
    assert_eq!((id(0, 0), id(5, 5), id(11, 11), id(4, 4)), (0, 0, 0, 0), "{msg}: land and the shore cells");
}

/// `SetWaterSurfaceDisplayState` posts message 0x6ab97795 with Data1 set to the new state, only when the state changes.
/// Begin/EndLongTerrainOperation post 0xea3b0af1 and 0x6a3b0afd.
/// `SetTerrainType` answers true without posting when the type is already current; otherwise it stores the type and posts a message carrying it.
/// Why: the UI's water toggle, the progress dialog of long operations and the terrain-type palette listen to these.
#[test]
fn the_terrain_posts_its_state_messages() {
    let disp = original!("cSTETerrain::SetWaterSurfaceDisplayState", "post 0x6ab97795 (Data1 = state) on a change");
    let begin = original!("cSTETerrain::BeginLongTerrainOperation", "post 0xea3b0af1");
    let end = original!("cSTETerrain::EndLongTerrainOperation", "post 0x6a3b0afd");
    let ty = original!("cSTETerrain::SetTerrainType", "post 0xc922eb91 (Data1 = type) on a change");
    let t = terrain(4);
    t.w.clear_sent();
    let s = t.t.get_water_surface_display_state();
    t.t.set_water_surface_display_state(!s);
    t.t.set_water_surface_display_state(!s);
    assert_eq!(t.t.get_water_surface_display_state(), !s, "{disp}");
    let sent = t.w.sent();
    assert_eq!(
        sent.iter().map(|m| (m.id, m.posted, m.data(1))).collect::<Vec<_>>(),
        vec![(0x6ab9_7795, true, u64::from(!s))],
        "{disp}"
    );
    t.w.clear_sent();
    t.t.begin_long_terrain_operation();
    t.t.end_long_terrain_operation();
    assert_eq!(t.w.sent().iter().map(|m| m.id).collect::<Vec<_>>(), vec![0xea3b_0af1, 0x6a3b_0afd], "{begin} {end}");
    t.w.clear_sent();
    let cur = t.t.terrain_type();
    assert!(t.t.set_terrain_type(cur), "{ty}");
    assert!(t.w.sent().is_empty(), "{ty}: the same type posts nothing");
    // A new type goes on to AssignSurfaceTexturesAndColors, whose texture set-up needs
    // SL::spTextureBindingFactory (not in the facade): that branch is in BEHAVIOURS.md as not
    // testable yet.
}

/// The cell flags pack into the vertex flags: `SetTerrainCellFlags(x, z, f)` stores `f & 3` in bits 0x60 (the two hidden triangles), `f & 4` in 0x200, and `f & 8` through `FlipExternalTriangulation`. It answers whether anything changed, and `GetTerrainCellFlags` gives `f` back.
/// `HideTerrainCell`, `HideEvenTriangle` and `HideOddTriangle` set 0x60, 0x20 and 0x40 respectively. `IsWholeCellHidden` is true when both 0x60 bits are set, and `IsEvenTriangleHidden` / `IsOddTriangleHidden` read their own bits.
/// Outside the cells nothing is stored and the getters answer 0 / false.
/// Why: lots and networks hide the terrain under them; a wrong bit leaves holes in the ground.
#[test]
fn cell_flags_round_trip_through_the_vertex_flags() {
    let set = original!("cSTETerrain::SetTerrainCellFlags", "f & 3 at 0x60, f & 4 at 0x200, f & 8 flips");
    let get = original!("cSTETerrain::GetTerrainCellFlags", "the inverse packing");
    let hide = original!("cSTETerrain::HideTerrainCell", "0x60 inside the cells only");
    let whole = original!("cSTETerrain::IsWholeCellHidden", "(flags & 0x60) == 0x60");
    let t = terrain(4);
    for f in 0..16u32 {
        let changed = t.t.set_terrain_cell_flags(1, 2, f);
        assert_eq!(t.t.get_terrain_cell_flags(1, 2), f, "{set} {get}: flags {f}");
        assert!(changed || f == 0, "{set}: {f} changed the cell");
        assert!(!t.t.set_terrain_cell_flags(1, 2, f), "{set}: the same flags change nothing");
    }
    t.t.set_terrain_cell_flags(1, 2, 0);
    assert!(
        !t.t.set_terrain_cell_flags(4, 0, 3) && t.t.get_terrain_cell_flags(4, 0) == 0,
        "{set}: x = 4 is past the cells"
    );
    t.t.hide_even_triangle(3, 3, true);
    assert!(
        t.t.is_even_triangle_hidden(3, 3) && !t.t.is_odd_triangle_hidden(3, 3) && !t.t.is_whole_cell_hidden(3, 3),
        "{hide}"
    );
    t.t.hide_odd_triangle(3, 3, true);
    assert!(t.t.is_whole_cell_hidden(3, 3), "{whole}");
    assert_eq!(t.t.get_terrain_cell_flags(3, 3), 3, "{get}");
    t.t.hide_terrain_cell(3, 3, false);
    assert!(!t.t.is_even_triangle_hidden(3, 3) && !t.t.is_odd_triangle_hidden(3, 3), "{hide}");
    t.t.hide_terrain_cell(0, 4, true);
    assert!(!t.t.is_whole_cell_hidden(0, 4), "{hide}: z = 4 is past the cells");
}
