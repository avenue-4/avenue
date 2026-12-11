//! Task U8: the slots of UndergroundNetworkTool that NetworkTool's bodies reach through
//! `this` are the pipe's and subway's ([`UndergroundNetworkToolHooks`], installed by
//! `PipeTool::new_rc` / `SubwayTool::new_rc`), so a pipe never moves the surface terrain.
use super::*;
use crate::network_tool::NetworkToolHooks;
use crate::pipe_tool::PipeTool;
use crate::subway_tool::SubwayTool;

/// `PlaceNetwork` changes the surface only through `CanTilesBeSupportedOnTerrain` and `UpdateTerrainHeights`. The base network's `UpdateTerrainHeights` writes every solved vertex that differs from the terrain. The pipe's version is empty, and its `CanTilesBeSupportedOnTerrain` returns true without solving. With the same solved vertex stored, the pipe's hooks leave the heights as they were.
#[test]
fn placing_a_pipe_leaves_the_surface_heights_unchanged() {
    let t = PipeTool::new_rc();
    let base = &t.base.base;
    // The vertex grid dimensions (Init reads them from the terrain).
    base.store_vert_count_x(8);
    base.store_vert_count_z(8);
    {
        let mut sat = base.satisfier_328.borrow_mut();
        sat.init(0.0, 1000.0);
        sat.insert_fixed_vertex(5, 42.0);
        sat.solve();
    }
    let heights = RefCell::new(vec![100.0f32; 8]);
    // Sanity: the base's body over the same satisfier digs vertex 5 down to 42.
    let mut changed = Vec::new();
    let mut base_heights = heights.borrow().clone();
    base.update_terrain_heights_with(
        &mut changed,
        &mut |v| heights.borrow()[v.wrap::<usize>()],
        &mut |v, h| base_heights[v.wrap::<usize>()] = h,
        &mut || (8, 8),
        &mut |_| {},
    );
    assert_eq!(changed, vec![5], "the base's slot 59 would write vertex 5");
    assert_eq!(base_heights[5], 42.0);

    let hooks = base.hooks();
    assert!(hooks.can_tiles_be_supported_on_terrain(base, 4));
    let mut changed = vec![99];
    // Slot 59 of the pipe: no terrain access at all (the base's would ask SL::spCity and
    // spTerrain here).
    hooks.update_terrain_heights(base, &mut changed);
    assert_eq!(changed, vec![99], "the pipe's UpdateTerrainHeights is empty");
    assert!(heights.borrow().iter().all(|&h| h == 100.0));
}

/// Each overridden slot answers as UndergroundNetworkTool's body, not the base's.
#[test]
fn the_wired_slots_are_reached() {
    // The subway's constructor installs the same hooks.
    let sub = SubwayTool::new_rc();
    assert!(sub.base.base.hooks().should_auto_connect(&sub.base.base));
    let pipe = PipeTool::new_rc();
    let u = &pipe.base;
    let base = &u.base;
    let hooks = base.hooks();
    u.depth.set(7.5);
    // The pipe's hooks at slots 63..66 return false, false, false, true. The base returns true, true, true, false.
    assert!(!hooks.allow_bridges(base));
    assert!(!hooks.allow_tunnels(base));
    assert!(!hooks.is_stopped_by_water(base));
    assert!(hooks.should_auto_connect(base));
    // The pipe's height hook at slot 76 returns the terrain height minus the depth.
    assert_eq!(hooks.get_network_height_for_terrain_height(base, 100.0), 92.5);
    // The hook at slot 61 returns its argument unchanged. The base instead clears state and returns 0 when there is no valid step.
    assert_eq!(hooks.update_occupant_highlights(base, 5), 5);

    // This hook is empty. The underground occupant terrain-height update sets the valid step count to 2 with no dragged step. The base's body would then read past a fixed-size field and panic, so the pipe must not run it.
    base.store_valid_step_count(2);
    assert!(base.dragged_steps.borrow().is_empty());
    let mut portions = Vec::new();
    hooks.apply_plane_constraint_to_regular_cells(base, &mut portions);
    // The base's own body, guarded: it stops at the end of the vector.
    base.apply_plane_constraint_to_regular_cells(&mut portions);
    assert!(portions.is_empty());

    // Slot 77 propagates from each solved cell to its connected neighbours that hold an occupant. The base's version of this hook is empty.
    let ty = base.network_type() as usize;
    let mut a = CacheCellInfo { words_00: [10, 10, K_FLAG_FOR_NETWORK_TYPE[ty]], ..CacheCellInfo::default() };
    a.neighborhoods[ty] = TileNeighborhoodCompact(-1);
    base.store_cell_info((10 << 16) + 10, a);
    let b = CacheCellInfo {
        words_00: [11, 10, K_FLAG_FOR_NETWORK_TYPE[ty]],
        occupant: Some(crate::network_occupant_com::NetworkOccupantCom::new()),
        ..CacheCellInfo::default()
    };
    base.store_cell_info((10 << 16) + 11, b);
    base.solved_cells.borrow_mut().push(SolvedCell { id: 0, rotation: 0, cell: (10 << 16) + 10 });
    BaseNetworkToolHooksProbe::propagate(base);
    assert_eq!(base.solved_cells.borrow().len(), 1, "the base's slot 77 is empty");
    hooks.propagate_solved_cells_for_smoothing(base);
    let cells: Vec<u32> = base.solved_cells.borrow().iter().map(|s| s.cell).collect();
    assert_eq!(cells, vec![(10 << 16) + 10, (10 << 16) + 11]);

    // Slot 82 only touches an underground occupant. The base sets the `0x2000000 | 0x4000000` flags on any occupant that lacks `0x40000000`.
    let occ: Rc<dyn NetworkOccupantInterface> = crate::network_occupant_com::NetworkOccupantCom::new();
    occ.clear_network_flag(0x0600_0000);
    hooks.set_quad_triangles_to_draw(base, &occ, &TileNeighborhoodCompact(0));
    assert_eq!(occ.get_network_flag() & 0x0600_0000, 0);
    base.set_quad_triangles_to_draw(&*occ, &TileNeighborhoodCompact(0));
    assert_eq!(occ.get_network_flag() & 0x0600_0000, 0x0600_0000);
}

/// The base's own slot 77, for the contrast above.
struct BaseNetworkToolHooksProbe;
impl BaseNetworkToolHooksProbe {
    fn propagate(base: &NetworkTool) {
        crate::network_tool::BaseNetworkToolHooks.propagate_solved_cells_for_smoothing(base);
    }
}

/// Without the tool (its Drop: ~NetworkTool runs with the base's vtable) the hooks are the
/// base's bodies.
#[test]
fn hooks_without_the_tool_are_the_bases() {
    let base = NetworkTool::new(4);
    let w: Weak<PipeTool> = Weak::new();
    let h = UndergroundNetworkToolHooks { tool: w };
    assert!(h.allow_bridges(&base));
    assert!(!h.should_auto_connect(&base));
    assert_eq!(h.get_network_height_for_terrain_height(&base, 100.0), 100.0);
}

/// A cell flagged as resolved but with no resolved piece (index -1) and no occupant gets no
/// constraint instead of indexing past the solved cells.
#[test]
fn a_cell_without_a_solved_piece_gets_no_constraint() {
    let t = PipeTool::new_rc();
    let mut cell = CacheCellInfo { solved_cell_id: -1, ..CacheCellInfo::default() };
    cell.set_byte_at(0x5f, 1);
    // Distinct vertices, so any constraint that did get built would be recorded.
    for k in 0..4 {
        cell.set_word_at(0xb0 + 4 * k, 10 + k as u32);
    }
    let mut sat = t.base.base.satisfier_228.borrow_mut();
    t.base.network_specific_constraints_into(&cell, &mut *sat);
    assert!(sat.equality_sets().is_empty());
    assert!(sat.slope_constraints().is_empty());
    assert!(sat.smoothness_constraints().is_empty());
}
