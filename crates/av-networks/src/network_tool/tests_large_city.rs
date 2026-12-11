//! The network tool on a giant city: wider or deeper than the original's 256 cells, and not square.
use super::*;

use crate::fakes::FakeTerrainInterface;

/// Hooks that compute no cell info: only the cells a test stores in the world cache exist.
struct NoCellInfo;
impl NetworkToolHooks for NoCellInfo {
    fn compute_and_store_cell_info(&self, _t: &NetworkTool, _id: u32) -> bool {
        false
    }
}

/// A blank tool on a city of `cx` x `cz` cells.
fn tool(cx: i32, cz: i32) -> NetworkTool {
    let t = NetworkTool::blank();
    t.set_hooks(Rc::new(NoCellInfo));
    t.store_cell_count_x(cx.cast_unsigned());
    t.store_cell_count_z(cz.cast_unsigned());
    t.store_vert_count_x(cx + 1);
    t.store_vert_count_z(cz + 1);
    *t.terrain.borrow_mut() = Some(FakeTerrainInterface::new("ter"));
    t
}

/// Stores a plain cell `(x, z)` in the tool's world cache.
fn store_cell(t: &NetworkTool, x: u32, z: u32) {
    t.world_cache.borrow_mut().create_cell(x | z << 16).words_00 = [x, z, 1];
}

/// Behaviour: the initial smoothing set of a curved drag on a city 640 cells deep covers the cells around a solved
/// cell at row 600.
/// Why: the scan table keeps a column range per vertex row. Sized for the original's largest city (257 rows), a
/// city deeper than 256 cells indexed past its end on every curved or diagonal drag and panicked.
#[test]
fn curved_drag_smoothing_covers_rows_past_256() {
    let t = tool(384, 640);
    let (x, z) = (10u32, 600u32);
    for (cx, cz) in [(x - 1, z - 1), (x, z - 1), (x - 1, z), (x, z)] {
        store_cell(&t, cx, cz);
    }
    t.solved_cells.borrow_mut().push(SolvedCell { id: 0, rotation: 0, cell: x | z << 16 });
    t.smoothing_set_scans(1);
    let cells = t.smoothing_cells.borrow();
    for (cx, cz) in [(x - 1, z - 1), (x, z - 1), (x - 1, z), (x, z)] {
        assert!(cells.contains(&(cx | cz << 16)), "cell ({cx}, {cz}) is not in the smoothing set");
    }
}

/// Behaviour: the terrain the tool changes at vertex (10, 300) is redrawn around row 300, on a city wider than deep
/// and on one deeper than wide.
/// Why: a vertex index is `z * vertices_x + x`, so its row is the index divided by the vertex count along x.
/// Dividing by the count along z (the same number on every square city) put the row at 499 on a 640 x 384 city
/// (past its last row) and at 180 on a 384 x 640 one, so the changed ground was never redrawn.
#[test]
fn terrain_height_update_redraws_the_changed_row_on_a_rectangular_city() {
    for (cx, cz) in [(640, 384), (384, 640)] {
        let t = tool(cx, cz);
        let (x, z) = (10, 300);
        let v = z * (cx + 1) + x;
        {
            let mut sat = t.satisfier_328.borrow_mut();
            sat.init(0.0, 1000.0);
            sat.insert_fixed_vertex(v, 42.0);
            sat.solve();
        }
        let mut changed = Vec::new();
        let mut redrawn = None;
        t.update_terrain_heights_with(&mut changed, &mut |_| 100.0, &mut |_, _| {}, &mut || (cx, cz), &mut |r| {
            redrawn = Some(*r)
        });
        assert_eq!(changed, vec![v.cast_unsigned()], "{cx}x{cz}");
        assert_eq!(redrawn, Some(GridRect { x1: x - 1, y1: z - 1, x2: x + 1, y2: z + 1 }), "{cx}x{cz}");
    }
}
