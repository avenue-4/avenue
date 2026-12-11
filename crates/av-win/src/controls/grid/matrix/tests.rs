use super::*;

#[test]
fn insert_remove_and_count() {
    let mut m: SparseMatrix<i32> = SparseMatrix::new();
    assert_eq!(m.insert_cell(2, 1, 10), (true, None));
    assert_eq!(m.insert_cell(0, 1, 11), (true, None));
    assert_eq!(m.insert_cell(0, 3, 12), (true, None));
    assert_eq!(m.count(), 3);
    assert_eq!(m.insert_cell(2, 1, 20), (true, Some(10)));
    assert_eq!(m.count(), 3);
    // -INT_MAX bounds: INT_MIN is outside.
    assert_eq!(m.insert_cell(i32::MIN, 0, 1), (false, None));
    assert_eq!(m.get_cell_ptr(2, 1), Some(&20));
    assert_eq!(m.remove_cell(0, 3), Some(12));
    assert_eq!(m.row_count(), 1);
    assert_eq!(m.count(), 2);
}

#[test]
fn used_ranges() {
    let mut m: SparseMatrix<i32> = SparseMatrix::new();
    let mut row = 0;
    assert_eq!(m.get_min_used_col(&mut row), i32::MIN);
    m.insert_cell(5, 0, 0);
    m.insert_cell(1, 2, 0);
    m.insert_cell(7, 2, 0);
    m.insert_cell(3, 4, 0);
    assert_eq!(m.get_min_used_col(&mut row), 1);
    assert_eq!(row, 2);
    assert_eq!(m.get_max_used_col(&mut row), 7);
    assert_eq!(row, 2);
    assert_eq!(m.min_max_used_row_for_col(3), Some((4, 4)));
    assert_eq!(m.min_max_used_row_for_col(9), None);
    assert_eq!(m.min_max_used_col_for_row(2), Some((1, 7)));
    assert_eq!(m.get_row_count_for_col(5), 1);
    assert_eq!(m.get_cell_count_for_range(0, 5, 0, 3), 2);
    assert_eq!(m.get_cell_range(0, i32::MAX, 2, 2).len(), 2);
}

#[test]
fn remove_col_and_row() {
    let mut m: SparseMatrix<i32> = SparseMatrix::new();
    for r in 0..3 {
        for c in 0..3 {
            m.insert_cell(c, r, r * 10 + c);
        }
    }
    m.remove_col(1, 1);
    assert_eq!(m.count(), 6);
    assert!(m.get_cell_ptr(1, 0).is_none());
    assert_eq!(m.get_cell_ptr(2, 0), Some(&2));
    m.remove_row(0, 2);
    assert_eq!(m.count(), 2);
    assert_eq!(m.row_keys(), vec![2]);
}
