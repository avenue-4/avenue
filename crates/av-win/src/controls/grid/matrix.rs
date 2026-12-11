//! A sorted map of rows, where each row is a sorted map of cells, plus a cell count and the insertion bounds.
//! The fields are the row map, the cell count, the minimum and maximum row, and the minimum and maximum column. `InsertCell` rejects cells outside those bounds. The constructor sets the lower bounds to `-i32::MAX` and the upper bounds to `i32::MAX`. A shutdown flag, which only shutdown reads, sits alongside them.
//! Rows and cells store their row or column number next to the map key, so those keys are used directly.
//! A row is never left empty. Removing cells or columns erases any row whose cell map becomes empty, so the first-cell lookups for the minimum and maximum used column always find a cell.
//! Iteration is in key order: rows ascending, then columns ascending.

use framework::cast::*;
use std::collections::BTreeMap;

/// One entry of `GetCellRange`'s output (`SparseMatrix<T>::UserCell`):
/// `{int col, int row, T value}`.
#[derive(Clone, Debug, PartialEq)]
pub struct UserCell<T> {
    pub col: i32,
    pub row: i32,
    pub value: T,
}

/// SparseMatrix<T>.
#[derive(Clone, Debug)]
pub struct SparseMatrix<T> {
    /// A map from row index to the cells in that row.
    rows: BTreeMap<i32, BTreeMap<i32, T>>,
    count: i32,
    min_row: i32,
    max_row: i32,
    min_col: i32,
    max_col: i32,
    shutdown_flag: bool,
}

impl<T> Default for SparseMatrix<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> SparseMatrix<T> {
    /// The ctor (inlined in WinGrid's): empty, count 0, bounds
    /// `-INT_MAX .. INT_MAX` both ways, flag 0.
    pub fn new() -> Self {
        SparseMatrix {
            rows: BTreeMap::new(),
            count: 0,
            min_row: -i32::MAX,
            max_row: i32::MAX,
            min_col: -i32::MAX,
            max_col: i32::MAX,
            shutdown_flag: false,
        }
    }

    /// The cell count.
    pub fn count(&self) -> i32 {
        self.count
    }

    /// The number of rows (the size of `rows`).
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// The number of cells of `row` (the `MatrixRow`'s map size), 0 when the
    /// row does not exist.
    pub fn row_len(&self, row: i32) -> usize {
        self.rows.get(&row).map_or(0, std::collections::BTreeMap::len)
    }

    /// The (min row, max row, min col, max col) insertion bounds.
    pub fn bounds(&self) -> (i32, i32, i32, i32) {
        (self.min_row, self.max_row, self.min_col, self.max_col)
    }

    /// GetCellPtr(col, row, T**): the cell if it exists.
    pub fn get_cell_ptr(&self, col: i32, row: i32) -> Option<&T> {
        self.rows.get(&row)?.get(&col)
    }

    /// `GetCellPtr` for writing through the returned pointer.
    pub fn get_cell_ptr_mut(&mut self, col: i32, row: i32) -> Option<&mut T> {
        self.rows.get_mut(&row)?.get_mut(&col)
    }

    /// InsertCell(col, row, const T&, T* old): false outside the bounds;
    /// replaces an existing cell (handing the old value back, the count is
    /// unchanged) or adds one (count + 1), creating the row if needed.
    pub fn insert_cell(&mut self, col: i32, row: i32, value: T) -> (bool, Option<T>) {
        if self.min_row > row || self.min_col > col || self.max_row < row || self.max_col < col {
            return (false, None);
        }
        let r = self.rows.entry(row).or_default();
        if let Some(old) = r.insert(col, value) {
            (true, Some(old))
        } else {
            self.count += 1;
            (true, None)
        }
    }

    /// RemoveCell(col, row, T* out): erases the cell (count - 1) and its row
    /// when that becomes empty.
    pub fn remove_cell(&mut self, col: i32, row: i32) -> Option<T> {
        let r = self.rows.get_mut(&row)?;
        let v = r.remove(&col)?;
        self.count -= 1;
        if r.is_empty() {
            self.rows.remove(&row);
        }
        Some(v)
    }

    /// GetCellCountForRange(colMin, colMax, rowMin, rowMax): cells with
    /// `rowMin <= row <= rowMax` and `colMin <= col <= colMax` (both
    /// inclusive; the walk stops at the first row past rowMax and, inside a
    /// row, at the first column past colMax).
    pub fn get_cell_count_for_range(&self, col_min: i32, col_max: i32, row_min: i32, row_max: i32) -> i32 {
        let mut n = 0;
        for (&row, cells) in &self.rows {
            if row < row_min {
                continue;
            }
            if row > row_max {
                return n;
            }
            for &col in cells.keys() {
                if col >= col_min {
                    n += i32::from(col <= col_max);
                    if col > col_max {
                        break;
                    }
                }
            }
        }
        n
    }

    /// GetCellRange(colMin, colMax, rowMin, rowMax, `UserCell`*): the cells of
    /// `GetCellCountForRange`, row-major.
    pub fn get_cell_range(&self, col_min: i32, col_max: i32, row_min: i32, row_max: i32) -> Vec<UserCell<T>>
    where
        T: Clone,
    {
        let mut out = Vec::new();
        for (&row, cells) in &self.rows {
            if row < row_min {
                continue;
            }
            if row > row_max {
                return out;
            }
            for (&col, v) in cells {
                if col >= col_min {
                    if col > col_max {
                        break;
                    }
                    out.push(UserCell { col, row, value: v.clone() });
                }
            }
        }
        out
    }

    /// RemoveCol(col, count): in every row erases columns `col .. col+count`
    /// (count - 1 each), then erases the row if it became empty. Nothing is
    /// shifted.
    pub fn remove_col(&mut self, col: i32, count: i32) -> bool {
        let keys: Vec<i32> = self.rows.keys().copied().collect();
        for row in keys {
            if count > 0 {
                let r = self.rows.get_mut(&row).expect("row");
                let mut c = col;
                loop {
                    if r.remove(&c).is_some() {
                        self.count -= 1;
                    }
                    c = c.wrapping_add(1);
                    if c >= count.wrapping_add(col) {
                        break;
                    }
                }
            }
            if self.rows.get(&row).is_some_and(std::collections::BTreeMap::is_empty) {
                self.rows.remove(&row);
            }
        }
        true
    }

    /// RemoveRow(row, count): erases rows `row .. row+count` (count minus
    /// each row's cell count). Nothing is shifted.
    pub fn remove_row(&mut self, row: i32, count: i32) -> bool {
        if count <= 0 {
            return true;
        }
        let end = count.wrapping_add(row);
        let mut r = row;
        loop {
            if let Some(cells) = self.rows.remove(&r) {
                self.count -= cells.len().trunc::<i32>();
            }
            r = r.wrapping_add(1);
            if r >= end {
                break;
            }
        }
        true
    }

    /// GetMinUsedCol(int& row): the smallest first column over all rows
    /// (`INT_MIN` when empty); `row` gets the first row that has it.
    pub fn get_min_used_col(&self, row_out: &mut i32) -> i32 {
        *row_out = i32::MIN;
        let mut best = i32::MIN;
        for (&row, cells) in &self.rows {
            let first = *cells.keys().next().expect("rows are never empty");
            if best == i32::MIN || first < best {
                *row_out = row;
                best = first;
            }
        }
        best
    }

    /// GetMaxUsedCol(int& row): the largest last column over all rows
    /// (`INT_MIN` when empty); `row` gets the first row that has it.
    pub fn get_max_used_col(&self, row_out: &mut i32) -> i32 {
        *row_out = i32::MIN;
        let mut best = i32::MIN;
        for (&row, cells) in &self.rows {
            let last = *cells.keys().next_back().expect("rows are never empty");
            if best == i32::MIN || last > best {
                *row_out = row;
                best = last;
            }
        }
        best
    }

    /// The first and last rows that have a cell in `col`, or `None` when none do.
    pub fn min_max_used_row_for_col(&self, col: i32) -> Option<(i32, i32)> {
        let (&first, _) = self.rows.iter().find(|(_, c)| c.contains_key(&col))?;
        let mut max = first;
        // Then backwards from the last row to the first one that has the column.
        if let Some((&last, _)) = self.rows.iter().rev().find(|(_, c)| c.contains_key(&col)) {
            max = last;
        }
        Some((first, max))
    }

    /// The first and last columns of `row`, or `None` when the row does not exist.
    pub fn min_max_used_col_for_row(&self, row: i32) -> Option<(i32, i32)> {
        let cells = self.rows.get(&row)?;
        let min = *cells.keys().next().expect("rows are never empty");
        let max = *cells.keys().next_back().expect("rows are never empty");
        Some((min, max))
    }

    /// GetRowCountForCol(col): the number of rows that have a cell in `col`.
    pub fn get_row_count_for_col(&self, col: i32) -> i32 {
        self.rows.values().filter(|c| c.contains_key(&col)).count().trunc::<i32>()
    }

    /// Yields the rows, in ascending order, that have a cell in `col`, as `(col, row)` pairs.
    pub fn col_cells(&self, col: i32) -> Vec<(i32, i32)> {
        self.rows.iter().filter(|(_, c)| c.contains_key(&col)).map(|(&r, _)| (col, r)).collect()
    }

    /// Yields every cell as `(col, row)`, with rows ascending and then columns ascending.
    pub fn all_cells(&self) -> Vec<(i32, i32)> {
        let mut out = Vec::with_capacity(self.count.max(0).wrap::<usize>());
        for (&row, cells) in &self.rows {
            for &col in cells.keys() {
                out.push((col, row));
            }
        }
        out
    }

    /// The cells of one row, columns ascending, as `(col, row)` (the walk
    /// `SortRow` and `SetSizeCachedActualForColumn` make over a `MatrixRow`).
    pub fn row_cells(&self, row: i32) -> Vec<(i32, i32)> {
        self.rows.get(&row).map(|c| c.keys().map(|&col| (col, row)).collect()).unwrap_or_default()
    }

    /// The rows, ascending.
    pub fn row_keys(&self) -> Vec<i32> {
        self.rows.keys().copied().collect()
    }

    /// The first and last rows (the row map's begin and its last node).
    pub fn first_last_row(&self) -> Option<(i32, i32)> {
        let f = *self.rows.keys().next()?;
        let l = *self.rows.keys().next_back()?;
        Some((f, l))
    }

    /// Mutable access to every cell value of a row.
    pub fn row_values_mut(&mut self, row: i32) -> Option<impl Iterator<Item = &mut T>> {
        self.rows.get_mut(&row).map(|c| c.values_mut())
    }

    /// `Shutdown()`: only when `shutdown_flag` is set: drops every row, count 0,
    /// flag cleared.
    pub fn shutdown(&mut self) -> bool {
        if !self.shutdown_flag {
            return true;
        }
        self.rows.clear();
        self.count = 0;
        self.shutdown_flag = false;
        true
    }

    /// Drops every row and resets the cell count to zero, without the shutdown-flag check.
    pub fn clear_all(&mut self) {
        self.rows.clear();
        self.count = 0;
    }

    /// Sets `shutdown_flag` (no grid code writes it; kept for Shutdown).
    pub fn set_shutdown_flag(&mut self, on: bool) {
        self.shutdown_flag = on;
    }
}

#[cfg(test)]
mod tests;
