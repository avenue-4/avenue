use super::*;

/// Covers `AddMarkedCellRegion` on a region with bits set both inside and beyond the width/height guards, plus a bit shift past 31.
/// Also checks that `ClearMarkedCells` and `AddMarkedCell` leave end equal to begin and append with `push_back` semantics.
#[test]
fn add_marked_cell_region_order() {
    let r = CellRegion {
        bounds: av_iface::GridRect { x1: 2, y1: -1, x2: 4, y2: 33 },
        unused_10: 0,
        width: 2,
        height: 34,
        row_word_count: 0,
        rows: vec![vec![0b101, 0b10], vec![0x8000_0001, 0]],
    };
    let v = MarkedCellView::new();
    v.add_marked_cell(9, 9);
    v.clear_marked_cells();
    v.add_marked_cell_region(&r);
    let got: Vec<(i32, i32)> = v.st.borrow().cells.iter().map(|p| (p.x, p.y)).collect();
    assert_eq!(got, vec![(2, -1), (2, 1), (2, 32), (3, -1), (3, 30)]);
}
