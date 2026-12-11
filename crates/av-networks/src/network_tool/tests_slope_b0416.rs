//! B0416: where the "sinkhole" on slight slopes comes from. A cell with exactly two edges, one of them with high edge bits (`& 0xf8`, the diagonal / FLEX pieces), of a network type whose exemplar has property `0xe974eaa7` (`exemplar_props` not empty) gets its four corners tied equal. The cell is forced flat on any slope, and the solver pulls the terrain around it to that one height. The same cell of a type without `0xe974eaa7` gets the per-direction slope constraints instead. The full constraint stream is checked by `tests_constraints` (fixture `r_o0_01g`; its cell 4 is
//! this case).
use super::*;

const W: i32 = 17;

struct NoCellInfo;
impl NetworkToolHooks for NoCellInfo {
    fn compute_and_store_cell_info(&self, _t: &NetworkTool, _id: u32) -> bool {
        false
    }
}

/// One road cell (type 0) at (4, 5), two edges (bytes 0 and 2 of `edges`) and high bits on byte 3,
/// the four corner vertices of a 17-wide vertex grid.
fn ops_for_diagonal_cell(has_e974eaa7: bool) -> Vec<HtOp> {
    let t = NetworkTool::blank();
    t.set_hooks(Rc::new(NoCellInfo));
    t.store_cell_count_x(16);
    t.store_cell_count_z(16);
    t.store_vert_count_x(W);
    t.store_vert_count_z(W);
    t.store_corner_vert_offsets_a([W + 1, W, W, 0, 0, 1, 1, W + 1]);
    t.store_corner_vert_offsets_b([1, 1, W + 1, W + 1, W, W, 0, 0]);
    t.store_type_info(Some(0));
    with_s_network_type_info(|v| {
        v[0].tan_scaled_80 = 10.0;
        v[0].tan_scaled_88 = 10.0;
        v[0].vector_150 = if has_e974eaa7 { vec![5] } else { Vec::new() };
    });
    let (x, z) = (4u32, 5u32);
    let mut c = NetworkCellInfo { words_00: [x, z, 1], ..NetworkCellInfo::default() };
    c.neighborhoods[0] = TileNeighborhoodCompact(0x0002_0002);
    c.neighborhood_54 = TileNeighborhoodCompact(0x0803_0003);
    let v = z * W.cast_unsigned() + x;
    for (k, vv) in [v, v + W.cast_unsigned(), v + W.cast_unsigned() + 1, v + 1].iter().enumerate() {
        c.set_word_at(0xb0 + 4 * k, *vv);
    }
    c.solved_cell_id = -1;
    *t.world_cache.borrow_mut().create_cell(x | z << 16) = c;
    let mut ops = Vec::new();
    t.insert_slope_and_smoothness_constraints_for_cell_with(x | z << 16, &mut |op| ops.push(op));
    with_s_network_type_info(|v| v[0].vector_150.clear());
    ops
}

/// With 0xe974eaa7 the diagonal two-edge cell is tied flat: three corner equalities, nothing
/// else, so it cannot follow the slope (the sinkhole).
#[test]
fn diagonal_two_edge_cell_is_forced_flat_with_e974eaa7() {
    let ops = ops_for_diagonal_cell(true);
    assert_eq!(ops.len(), 3, "{ops:?}");
    assert!(ops.iter().all(|op| matches!(op, HtOp::Equality(..))), "{ops:?}");
}

/// Without 0xe974eaa7 the same cell is not tied: it gets the per-direction constraints.
#[test]
fn same_cell_without_e974eaa7_is_not_tied_flat() {
    let ops = ops_for_diagonal_cell(false);
    assert!(ops.iter().any(|op| !matches!(op, HtOp::Equality(..))), "{ops:?}");
}

/// A slope hook that fixes the first corner of the cell at (4, 5) to its x, and leaves every other cell.
fn fix_first_corner(cell: &crate::extension_hooks::SlopeCell) -> Option<Vec<HtOp>> {
    ((cell.x, cell.z) == (4, 5)).then(|| vec![HtOp::Fixed(cell.vertices[0], cell.x.to_f32_lossy())])
}

/// A slope hook that leaves every cell to the game.
fn leave_slopes(_: &crate::extension_hooks::SlopeCell) -> Option<Vec<HtOp>> {
    None
}

/// Behaviour: a registered slope hook's constraints replace the game's for a cell it answers; a hook leaving the
/// cell keeps the game's constraints exactly.
/// Why: port-only; N8 moves to a mod through the slope-constraints seam.
#[test]
fn the_slope_hook_replaces_the_constraints_of_the_cells_it_answers() {
    let _lock = crate::extension_hooks::test_lock::hold();
    let original = ops_for_diagonal_cell(true);
    crate::extension_hooks::register_slope_constraints_hook(leave_slopes);
    assert_eq!(ops_for_diagonal_cell(true), original);
    crate::extension_hooks::register_slope_constraints_hook(fix_first_corner);
    assert_eq!(ops_for_diagonal_cell(true), [HtOp::Fixed(5 * W + 4, 4.0)]);
}
