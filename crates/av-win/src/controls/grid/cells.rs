//! WinGrid: the cells. Text / bitmap / window / format-only cells in
//! the sparse matrix, per-cell formats and their merge, clearing,
//! deleting, copying / moving and making room (shifting), the cell
//! windows, extra data, sorting and text search.
//!
//! A `CellData` the original frees stays alive here while something still
//! holds its `Rc`; every path that frees one also removes it from the
//! matrix (or sets the matrix slot to null), so nothing reads it after.
//! Where the original dereferences a null matrix slot (it crashes) the port
//! treats the slot as an absent cell.

use std::rc::Rc;

use framework::math::Rect;

use crate::com;
use crate::draw::{BufferInterface, FontInterface};
use crate::flags;
use crate::win::WinRef;

use super::data::{WinGridData, WindowCell};
use super::types::*;
use super::{CLSID_GZWIN_TEXT_EDIT, SortFunction, WinGridInterface, as_text_edit, grid_flag};
use framework::cast::*;

/// libc++ `std::stable_sort` as the sorts instantiate it
/// (`__stable_sort<STLCompare&, __wrap_iter<int*>>`): up to 128 elements
/// `__insertion_sort` (the same comparisons in the same order); above, the
/// halves are sorted and merged, taking from the second half only when it
/// is less (stable). For a comparator that is a strict weak order the
/// result is the one of the original; for other comparators the
/// comparison sequence above 128 elements is not libc++'s merge schedule.
fn stable_sort(v: &mut [i32], less: &mut dyn FnMut(i32, i32) -> bool) {
    let n = v.len();
    if n <= 128 {
        for i in 1..n {
            let t = v[i];
            let mut j = i;
            while j > 0 && less(t, v[j - 1]) {
                v[j] = v[j - 1];
                j -= 1;
            }
            v[j] = t;
        }
        return;
    }
    let mid = n / 2;
    stable_sort(&mut v[..mid], less);
    stable_sort(&mut v[mid..], less);
    let (a, b) = (v[..mid].to_vec(), v[mid..].to_vec());
    let (mut i, mut j, mut k) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        if less(b[j], a[i]) {
            v[k] = b[j];
            j += 1;
        } else {
            v[k] = a[i];
            i += 1;
        }
        k += 1;
    }
    while i < a.len() {
        v[k] = a[i];
        i += 1;
        k += 1;
    }
    while j < b.len() {
        v[k] = b[j];
        j += 1;
        k += 1;
    }
}

/// Returns 0 unless both cells are text cells of the same type holding strings; then compares the strings case-insensitively (`strcasecmp`).
pub fn default_sort_function(a: Option<&CellData>, b: Option<&CellData>) -> i32 {
    let (Some(a), Some(b)) = (a, b) else { return 0 };
    if a.cell_type != b.cell_type || a.cell_type != cell_type::TEXT {
        return 0;
    }
    let (Some(x), Some(y)) = (a.data.text(), b.data.text()) else { return 0 };
    strcasecmp(x, y)
}

/// `strcasecmp` on the bytes up to the first NUL (C locale).
fn strcasecmp(a: &[u8], b: &[u8]) -> i32 {
    let mut i = 0;
    loop {
        let ca = a.get(i).copied().unwrap_or(0).to_ascii_lowercase();
        let cb = b.get(i).copied().unwrap_or(0).to_ascii_lowercase();
        if ca != cb || ca == 0 {
            return i32::from(ca) - i32::from(cb);
        }
        i += 1;
    }
}

/// `strlen`: the bytes up to the first NUL.
pub(super) fn c_strlen(s: &[u8]) -> usize {
    s.iter().position(|&b| b == 0).unwrap_or(s.len())
}

/// `std::string::find(s, 0, n)`: the first position of `needle` in `hay`
/// (0 for an empty needle), or `usize::MAX` (npos).
fn string_find(hay: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() {
        return 0;
    }
    if needle.len() > hay.len() {
        return usize::MAX;
    }
    (0..=hay.len() - needle.len()).find(|&i| &hay[i..i + needle.len()] == needle).unwrap_or(usize::MAX)
}

fn same_win(a: &WinRef, b: &WinRef) -> bool {
    a.win().handle() == b.win().handle()
}

impl WinGridData {
    // -----------------------------------------------------------------
    // Lookup helpers
    // -----------------------------------------------------------------

    /// GetCellPtr(col, row) on the cell matrix: `Some(slot)` when the
    /// matrix has the cell (the slot can be null).
    // `None`: no such cell; `Some(None)`: the cell exists but its slot is null.
    #[allow(clippy::option_option)]
    pub(super) fn cell_slot(&self, col: i32, row: i32) -> Option<Option<CellRef>> {
        self.cells.borrow().get_cell_ptr(col, row).cloned()
    }

    /// The `CellData` at (col, row), null slots as absent.
    pub(super) fn cell_at(&self, col: i32, row: i32) -> Option<CellRef> {
        self.cell_slot(col, row).flatten()
    }

    /// Resolves the `INT_MAX` ("append") coordinates of `SetCellTextValue` /
    /// `SetCellBitmap` / `SetCellWindow`: both `INT_MAX` takes the largest used
    /// column; an `INT_MAX` column goes after the row's last cell (0 for an
    /// empty row); an `INT_MAX` row after the column's last cell.
    fn resolve_append(&self, mut col: i32, mut row: i32, min_col_to_zero: bool) -> (i32, i32) {
        let m = self.cells.borrow();
        if col == i32::MAX && row == i32::MAX {
            let mut r = 0;
            col = m.get_max_used_col(&mut r);
            if min_col_to_zero && col == i32::MIN {
                col = 0;
            }
        }
        if col == i32::MAX {
            col = m.min_max_used_col_for_row(row).map_or(0, |(_, mx)| mx.wrapping_add(1));
        }
        if row == i32::MAX {
            row = m.min_max_used_row_for_col(col).map_or(0, |(_, mx)| mx.wrapping_add(1));
        }
        (col, row)
    }

    // -----------------------------------------------------------------
    // Disposal and clearing
    // -----------------------------------------------------------------

    /// Disposes of the cells with non-negative coordinates (GetCellRange(0, `INT_MAX`, 0, `INT_MAX`)), then empties the matrix.
    pub fn dispose_of_all_cell_data(&self, this: &dyn WinGridInterface) -> bool {
        let cells = self.cells.borrow().get_cell_range(0, i32::MAX, 0, i32::MAX);
        for uc in cells {
            self.dispose_of_cell_data(this, uc.col, uc.row, uc.value, true);
        }
        self.cells.borrow_mut().clear_all();
        true
    }

    /// Releases what the cell holds (text, the cell window through `DoWindowRemoval`, the bitmap), its format and its extra data. Extra data is only released in object mode 2; in pointer mode the object is leaked and never released. Without a `CellData` the matrix cell is used. Freeing the struct is the Rc's last drop here.
    pub fn dispose_of_cell_data(
        &self,
        this: &dyn WinGridInterface,
        col: i32,
        row: i32,
        cell: Option<CellRef>,
        _free: bool,
    ) -> bool {
        let cell = match cell {
            Some(c) => c,
            None => match self.cell_at(col, row) {
                Some(c) => c,
                None => return false,
            },
        };
        let (ty, data) = {
            let mut d = cell.borrow_mut();
            let ty = d.cell_type;
            let data = std::mem::take(&mut d.data);
            (ty, data)
        };
        match ty {
            cell_type::TEXT | cell_type::BITMAP => drop(data),
            cell_type::WINDOW => {
                if let CellValue::Window(w) = data {
                    self.do_window_removal(this, col, row, &w);
                }
            }
            _ => {
                // Other types keep their pointer in the original.
                cell.borrow_mut().data = data;
            }
        }
        let fmt = cell.borrow_mut().format.take();
        drop(fmt);
        let extra = cell.borrow_mut().extra.take();
        if let Some(e) = extra
            && self.rd(|s| s.extra_data_mode) != 2
        {
            std::mem::forget(e);
        }
        true
    }

    pub fn get_cell_type(&self, col: i32, row: i32) -> Option<i32> {
        self.cell_at(col, row).map(|c| c.borrow().cell_type)
    }

    /// Deselects the cell, removes and disposes of it (recalculation); invalidates when either changed something.
    pub fn clear_cell(&self, this: &dyn WinGridInterface, col: i32, row: i32) -> bool {
        let deselected = this.add_cell_to_selection(col, row, false);
        let removed = self.cells.borrow_mut().remove_cell(col, row);
        match removed {
            Some(v) => {
                self.dispose_of_cell_data(this, col, row, v, true);
                self.upd(|s| s.needs_recalc = true);
            }
            None => {
                if !deselected {
                    return true;
                }
            }
        }
        self.invalidate(this);
        true
    }

    /// Clears the rectangle clipped to the used range, calling `ClearCell` on each cell.
    pub fn clear_cell_rect(&self, this: &dyn WinGridInterface, col: i32, row: i32, columns: i32, rows: i32) -> bool {
        if columns <= 0 || rows <= 0 {
            return true;
        }
        let mut used = Rect::new(0, 0, 0, 0);
        this.get_cell_used_range(&mut used);
        let c0 = if used.left > col { used.left } else { col };
        let c_end = c0.wrapping_add(columns);
        let ur = used.right.wrapping_add(1);
        let ncols = (if ur >= c_end { 0 } else { ur.wrapping_sub(c_end) }).wrapping_add(columns);
        let r0 = if used.top > row { used.top } else { row };
        let r_end = r0.wrapping_add(rows);
        let ub = used.bottom.wrapping_add(1);
        let dr = if ub >= r_end { 0 } else { ub.wrapping_sub(r_end) };
        if ncols <= 0 {
            return true;
        }
        let nrows = dr.wrapping_add(rows);
        if nrows <= 0 {
            return true;
        }
        let c_stop = ncols.wrapping_add(c0);
        let r_stop = nrows.wrapping_add(r0);
        let mut c = c0;
        loop {
            let mut r = r0;
            loop {
                this.clear_cell(c, r);
                r = r.wrapping_add(1);
                if r >= r_stop {
                    break;
                }
            }
            c = c.wrapping_add(1);
            if c >= c_stop {
                break;
            }
        }
        self.invalidate(this);
        true
    }

    /// Clears the used range via `ClearCellRect`, then clears the selection.
    pub fn clear_all_cells(&self, this: &dyn WinGridInterface) -> bool {
        let mut used = Rect::new(0, 0, 0, 0);
        if !this.get_cell_used_range(&mut used) {
            return true;
        }
        this.clear_cell_rect(used.left, used.top, 1 - used.left + used.right, 1 - used.top + used.bottom);
        this.clear_selection();
        self.invalidate(this);
        true
    }

    // -----------------------------------------------------------------
    // Deleting, making room, copying
    // -----------------------------------------------------------------

    /// Disposes of the cells of the columns, removes the columns (no shift in the matrix), then acts by the mode (`{1, 2, 1, 4}[mode ? mode - 1 : 1]`, others 1): 1 resets the column's cached width; 2 resets them all and shifts the following columns left (MakeRoomForColumn(col, -count, 2)); 4 resets columns 0..col and shifts the columns before towards it.
    pub fn delete_columns(&self, this: &dyn WinGridInterface, col: i32, count: i32, mode: i32) -> bool {
        const TABLE: [i32; 4] = [1, 2, 1, 4];
        let idx = if mode == 0 { 1 } else { mode.wrapping_sub(1) };
        let m = if (idx.cast_unsigned()) <= 3 { TABLE[idx.wrap::<usize>()] } else { 1 };
        if count < 0 {
            return false;
        }
        if count == 0 {
            return true;
        }
        let last = col.wrapping_add(count).wrapping_sub(1);
        let cells = self.cells.borrow().get_cell_range(col, last, 0, i32::MAX);
        for uc in cells {
            self.dispose_of_cell_data(this, uc.col, uc.row, uc.value, true);
        }
        self.cells.borrow_mut().remove_col(col, count);
        match m {
            1 => self.set_size_cached_actual_for_column(col, 1, -1),
            4 => {
                self.set_size_cached_actual_for_column(0, col.wrapping_add(1), -1);
                self.make_room_for_column(this, col, count.wrapping_neg(), m);
            }
            2 => {
                self.set_size_cached_actual_for_column(col, i32::MAX, -1);
                self.make_room_for_column(this, col, count.wrapping_neg(), m);
            }
            _ => {}
        }
        self.recalc_and_invalidate(this);
        true
    }

    /// As `DeleteColumns`, with `{1, 1, 3, 1, 5}[mode ? mode - 1 : 2]` (3 shifts up, 5 down).
    pub fn delete_rows(&self, this: &dyn WinGridInterface, row: i32, count: i32, mode: i32) -> bool {
        const TABLE: [i32; 5] = [1, 1, 3, 1, 5];
        let idx = if mode != 0 { mode.wrapping_sub(1) } else { 2 };
        let m = if (idx.cast_unsigned()) <= 4 { TABLE[idx.wrap::<usize>()] } else { 1 };
        if count < 0 {
            return false;
        }
        if count == 0 {
            return true;
        }
        let last = row.wrapping_add(count).wrapping_sub(1);
        let cells = self.cells.borrow().get_cell_range(0, i32::MAX, row, last);
        for uc in cells {
            self.dispose_of_cell_data(this, uc.col, uc.row, uc.value, true);
        }
        self.cells.borrow_mut().remove_row(row, count);
        match m {
            1 => self.set_size_cached_actual_for_row(row, 1, -1),
            5 => {
                self.set_size_cached_actual_for_row(0, row.wrapping_add(1), -1);
                self.make_room_for_row(this, row, count.wrapping_neg(), m);
            }
            3 => {
                self.set_size_cached_actual_for_row(row, i32::MAX, -1);
                self.make_room_for_row(this, row, count.wrapping_neg(), m);
            }
            _ => {}
        }
        self.recalc_and_invalidate(this);
        true
    }

    /// `MakeRoom` on every used row that has cells, for the column modes 1, 2, 4 (0 = 2).
    pub fn make_room_for_column(&self, this: &dyn WinGridInterface, col: i32, delta: i32, mode: i32) -> bool {
        let m = if mode != 0 { mode } else { 2 };
        if !((m.cast_unsigned()) <= 4 && (22u32 >> m) & 1 != 0) {
            return false;
        }
        let mut used = Rect::new(0, 0, 0, 0);
        if !this.get_cell_used_range(&mut used) {
            return true;
        }
        let mut r = used.top;
        if r > used.bottom {
            return true;
        }
        loop {
            if self.cells.borrow().row_len(r) != 0 {
                self.make_room(this, col, r, delta, m);
            }
            let more = r < used.bottom;
            r += 1;
            if !more {
                break;
            }
        }
        true
    }

    /// `MakeRoom` on every used column that has cells, for the row modes 1, 3, 5 (0 = 3).
    pub fn make_room_for_row(&self, this: &dyn WinGridInterface, row: i32, delta: i32, mode: i32) -> bool {
        let m = if mode != 0 { mode } else { 3 };
        if !((m.cast_unsigned()) <= 5 && (42u32 >> m) & 1 != 0) {
            return false;
        }
        let mut used = Rect::new(0, 0, 0, 0);
        if !this.get_cell_used_range(&mut used) {
            return true;
        }
        let mut c = used.left;
        if c > used.right {
            return true;
        }
        loop {
            if self.cells.borrow().get_row_count_for_col(c) != 0 {
                self.make_room(this, c, row, delta, m);
            }
            let more = c < used.right;
            c += 1;
            if !more {
                break;
            }
        }
        true
    }

    /// Mode (0 = 1): 1 disposes of the cell at (col, row) for a positive delta; 2 (left) / 3 (up) move the cells before col / row by `delta` towards 0 (positive delta) or pull the cells after it back (negative delta); 4 (right) / 5 (down) move the cells from col / row on away (positive, bounded by the limit) or pull the cells before it towards it (negative). Every move is `CopyCellData`(..., move) after resetting the cached sizes of the cells touched.
    pub fn make_room(&self, this: &dyn WinGridInterface, mut col: i32, mut row: i32, delta: i32, mode: i32) -> bool {
        let m = if mode != 0 { mode } else { 1 };
        match m {
            1 => {
                if delta > 0 {
                    self.set_size_cached_actual_for_row(row, 1, -1);
                    if let Some(slot) = self.cell_slot(col, row) {
                        self.dispose_of_cell_data(this, col, row, slot, true);
                        if let Some(s) = self.cells.borrow_mut().get_cell_ptr_mut(col, row) {
                            *s = None;
                        }
                    }
                }
            }
            2 => {
                if delta > 0 {
                    self.set_size_cached_actual_for_row(row, 1, -1);
                    let used = self.cells.borrow().min_max_used_col_for_row(row);
                    if let Some((mn, _)) = used {
                        let mut b = mn.wrapping_sub(delta);
                        if b < 0 {
                            b = 0;
                        }
                        while b < col {
                            self.set_size_cached_actual_for_column(b, 1, -1);
                            self.copy_cell_data(this, delta.wrapping_add(b), row, b, row, false);
                            b += 1;
                        }
                    }
                } else if delta < 0 {
                    self.set_size_cached_actual_for_row(row, 1, -1);
                    let used = self.cells.borrow().min_max_used_col_for_row(row);
                    if let Some((_, mx)) = used
                        && col.wrapping_sub(delta) <= mx
                    {
                        let mut b = col.wrapping_sub(1).wrapping_sub(delta);
                        loop {
                            b = b.wrapping_add(1);
                            self.set_size_cached_actual_for_column(b, 1, -1);
                            self.copy_cell_data(this, b, row, col, row, false);
                            col = col.wrapping_add(1);
                            if b >= mx {
                                break;
                            }
                        }
                    }
                }
            }
            3 => {
                if delta > 0 {
                    self.set_size_cached_actual_for_row(row, 1, -1);
                    let used = self.cells.borrow().min_max_used_row_for_col(col);
                    if let Some((mn, _)) = used {
                        let mut b = mn.wrapping_sub(delta);
                        if b < 0 {
                            b = 0;
                        }
                        while b < row {
                            self.set_size_cached_actual_for_row(b, 1, -1);
                            self.copy_cell_data(this, col, delta.wrapping_add(b), col, b, false);
                            b += 1;
                        }
                    }
                } else if delta < 0 {
                    self.set_size_cached_actual_for_row(row, 1, -1);
                    let used = self.cells.borrow().min_max_used_row_for_col(col);
                    if let Some((_, mx)) = used
                        && row.wrapping_sub(delta) <= mx
                    {
                        let mut b = row.wrapping_sub(1).wrapping_sub(delta);
                        loop {
                            b = b.wrapping_add(1);
                            self.set_size_cached_actual_for_row(b, 1, -1);
                            self.copy_cell_data(this, col, b, col, row, false);
                            row = row.wrapping_add(1);
                            if b >= mx {
                                break;
                            }
                        }
                    }
                }
            }
            4 => {
                if delta > 0 {
                    self.set_size_cached_actual_for_row(row, 1, -1);
                    let used = self.cells.borrow().min_max_used_col_for_row(row);
                    if let Some((_, mx)) = used {
                        let e = mx.wrapping_add(delta);
                        let lim = self.rd(|s| s.col_limit);
                        let mut b = if lim == -1 {
                            e
                        } else if e > lim {
                            lim
                        } else {
                            e
                        };
                        if b >= col {
                            loop {
                                self.set_size_cached_actual_for_column(b, 1, -1);
                                self.copy_cell_data(this, b.wrapping_sub(delta), row, b, row, false);
                                if b <= col {
                                    break;
                                }
                                b -= 1;
                            }
                        }
                    }
                } else if delta < 0 {
                    self.set_size_cached_actual_for_row(row, 1, -1);
                    let used = self.cells.borrow().min_max_used_col_for_row(row);
                    if let Some((mn, _)) = used
                        && mn < col
                    {
                        let step = !delta;
                        let mut dst = col;
                        loop {
                            let b = dst - 1;
                            self.set_size_cached_actual_for_column(b, 1, -1);
                            dst = dst.wrapping_add(step);
                            self.copy_cell_data(this, b, row, dst, row, false);
                            if b <= mn {
                                break;
                            }
                            dst = b;
                        }
                    }
                }
            }
            5 => {
                if delta > 0 {
                    self.set_size_cached_actual_for_row(row, 1, -1);
                    let used = self.cells.borrow().min_max_used_row_for_col(col);
                    if let Some((_, mx)) = used {
                        let e = mx.wrapping_add(delta);
                        let lim = self.rd(|s| s.row_limit);
                        let mut b = if lim == -1 {
                            e
                        } else if e > lim {
                            lim
                        } else {
                            e
                        };
                        if b >= row {
                            loop {
                                self.set_size_cached_actual_for_row(b, 1, -1);
                                self.copy_cell_data(this, col, b.wrapping_sub(delta), col, b, false);
                                if b <= row {
                                    break;
                                }
                                b -= 1;
                            }
                        }
                    }
                } else if delta < 0 {
                    self.set_size_cached_actual_for_row(row, 1, -1);
                    let used = self.cells.borrow().min_max_used_row_for_col(col);
                    if let Some((mn, _)) = used
                        && mn < row
                    {
                        let step = !delta;
                        let mut dst = row;
                        loop {
                            let b = dst - 1;
                            self.set_size_cached_actual_for_row(b, 1, -1);
                            dst = dst.wrapping_add(step);
                            self.copy_cell_data(this, col, b, col, dst, false);
                            if b <= mn {
                                break;
                            }
                            dst = b;
                        }
                    }
                }
            }
            _ => return false,
        }
        self.upd(|s| s.needs_recalc = true);
        true
    }

    /// The source must be within the bounds; a destination outside them clears the source when moving. A missing source clears the destination. Copying deep-copies into the destination cell (created and inserted when absent); moving disposes of the destination's content, moves every field of the source into it, updates a cell window's position and frees the source.
    pub fn copy_cell_data(&self, this: &dyn WinGridInterface, sc: i32, sr: i32, dc: i32, dr: i32, copy: bool) -> bool {
        if !this.is_cell_within_bounds(sc, sr) {
            return false;
        }
        if sc == dc && sr == dr {
            return true;
        }
        if !this.is_cell_within_bounds(dc, dr) {
            if copy {
                return true;
            }
            this.clear_cell(sc, sr);
            return true;
        }
        let src: Option<CellRef> =
            if copy { self.cell_at(sc, sr) } else { self.cells.borrow_mut().remove_cell(sc, sr).flatten() };
        let Some(src) = src else {
            this.clear_cell(dc, dr);
            return true;
        };
        let dst: CellRef = if let Some(Some(d)) = self.cell_slot(dc, dr) {
            d
        } else {
            // A null slot crashes the original (it writes through it);
            // it is replaced by a new cell here.
            let d = new_cell();
            self.cells.borrow_mut().insert_cell(dc, dr, Some(d.clone()));
            d
        };
        if copy {
            let s = src.borrow().clone();
            self.copy_cell_data_into(this, &s, dc, dr, Some(dst));
            return true;
        }
        self.dispose_of_cell_data(this, dc, dr, Some(dst.clone()), false);
        {
            let moved = std::mem::take(&mut *src.borrow_mut());
            let mut d = dst.borrow_mut();
            *d = moved;
            d.col = dc;
            d.row = dr;
        }
        if dst.borrow().cell_type == cell_type::WINDOW {
            self.do_cell_window_move(&dst.borrow());
        }
        drop(src);
        true
    }

    /// Disposes of `dst`'s content, then copies the type, position, sizing, a new string / `AddRef`'d bitmap and a copy of the format. Window cells are not copied (false). Returns the destination.
    pub fn copy_cell_data_into(
        &self,
        this: &dyn WinGridInterface,
        src: &CellData,
        dc: i32,
        dr: i32,
        dst: Option<CellRef>,
    ) -> Option<CellRef> {
        if let Some(d) = dst.as_ref() {
            self.dispose_of_cell_data(this, dc, dr, Some(d.clone()), false);
        }
        if src.cell_type == cell_type::WINDOW {
            return None;
        }
        let dst = dst.unwrap_or_else(new_cell);
        {
            let mut d = dst.borrow_mut();
            d.cell_type = src.cell_type;
            d.col = dc;
            d.row = dr;
            d.extra = None;
            d.format = None;
            d.data = CellValue::Null;
            d.window_sizing = src.window_sizing;
            if src.cell_type == cell_type::TEXT {
                d.data = CellValue::Text(src.data.text().map(<[u8]>::to_vec).unwrap_or_default());
            } else if src.cell_type == cell_type::BITMAP {
                d.data = src.data.clone();
            }
            if let Some(f) = src.format.as_ref() {
                d.format = Some(Box::new((**f).clone()));
            }
        }
        Some(dst)
    }

    /// Copies column by column (backwards when the ranges overlap with dst > src), using `CopyCellData` for every row of the column, and also the column's extra data and its heading (both moved / erased when moving). The same source and destination return at once (no recalculation flag). The loop is a do-while ending when the source reaches the last one, `(count - 1) * step + start`: a count of 0 or less is not checked and runs until the index wraps around.
    pub fn copy_columns(&self, this: &dyn WinGridInterface, src: i32, dst: i32, count: i32, mv: bool) -> bool {
        if src == dst {
            return true;
        }
        let (mut s, mut d, step, last) = Self::copy_order(src, dst, count);
        loop {
            let found = self.cells.borrow().min_max_used_row_for_col(s);
            if let Some((mn, mx)) = found
                && mn <= mx
            {
                let mut r = mn;
                loop {
                    self.set_size_cached_actual_for_row(r, 1, -1);
                    self.copy_cell_data(this, s, r, d, r, !mv);
                    let more = r < mx;
                    r += 1;
                    if !more {
                        break;
                    }
                }
            }
            {
                let mut ex = self.col_extra.borrow_mut();
                if let Some(v) = ex.get(&(s.cast_unsigned())).cloned() {
                    ex.insert(d.cast_unsigned(), v);
                    if mv {
                        ex.remove(&(s.cast_unsigned()));
                    }
                }
            }
            {
                let mut h = self.col_headings.borrow_mut();
                let sv = h.entry(s.cast_unsigned()).or_default().clone();
                *h.entry(d.cast_unsigned()).or_default() = sv;
                if mv {
                    h.remove(&(s.cast_unsigned()));
                }
            }
            if s == last {
                break;
            }
            s = s.wrapping_add(step);
            d = d.wrapping_add(step);
        }
        self.upd(|s| s.needs_recalc = true);
        true
    }

    /// As `CopyColumns`, with rows (row extra data, row headings).
    pub fn copy_rows(&self, this: &dyn WinGridInterface, src: i32, dst: i32, count: i32, mv: bool) -> bool {
        if src == dst {
            return true;
        }
        let (mut s, mut d, step, last) = Self::copy_order(src, dst, count);
        loop {
            let found = self.cells.borrow().min_max_used_col_for_row(s);
            if let Some((mn, mx)) = found
                && mn <= mx
            {
                let mut c = mn;
                loop {
                    self.set_size_cached_actual_for_column(c, 1, -1);
                    self.copy_cell_data(this, c, s, c, d, !mv);
                    let more = c < mx;
                    c += 1;
                    if !more {
                        break;
                    }
                }
            }
            {
                let mut ex = self.row_extra.borrow_mut();
                if let Some(v) = ex.get(&(s.cast_unsigned())).cloned() {
                    ex.insert(d.cast_unsigned(), v);
                    if mv {
                        ex.remove(&(s.cast_unsigned()));
                    }
                }
            }
            {
                let mut h = self.row_headings.borrow_mut();
                let sv = h.entry(s.cast_unsigned()).or_default().clone();
                *h.entry(d.cast_unsigned()).or_default() = sv;
                if mv {
                    h.remove(&(s.cast_unsigned()));
                }
            }
            if s == last {
                break;
            }
            s = s.wrapping_add(step);
            d = d.wrapping_add(step);
        }
        self.upd(|s| s.needs_recalc = true);
        true
    }

    /// The start, step and last source of `CopyColumns` / `CopyRows` (an
    /// overlapping move to a higher index runs backwards from the ends; the
    /// "else" of that test zeroes both starts and the step, which equal
    /// counts never reach).
    fn copy_order(src: i32, dst: i32, count: i32) -> (i32, i32, i32, i32) {
        let src_end = count.wrapping_add(src);
        let dst_end = count.wrapping_add(dst);
        let (mut s, mut d, mut step) = (src, dst, 1i32);
        if dst_end > src_end && src_end > dst && dst_end > src {
            let al = src_end <= dst_end && src_end > dst;
            if al {
                d = dst_end - 1;
                s = src_end - 1;
            } else {
                d = 0;
                s = 0;
            }
            step = -(i32::from(al));
        }
        let last = count.wrapping_sub(1).wrapping_mul(step).wrapping_add(s);
        (s, d, step, last)
    }

    // -----------------------------------------------------------------
    // Formats
    // -----------------------------------------------------------------

    /// The default format (and default font), then the row's, the column's and the cell's formats merged in.
    pub fn cell_format(&self, this: &dyn WinGridInterface, col: i32, row: i32) -> CellFormat {
        let mut out = self.default_format.borrow().clone();
        if let Some(e) = this.get_row_cell_format_extra(row) {
            out.merge_from(&e.format);
        }
        if let Some(e) = this.get_col_cell_format_extra(col) {
            out.merge_from(&e.format);
        }
        if let Some(c) = self.cell_at(col, row) {
            let f = c.borrow().format.clone();
            if let Some(f) = f {
                out.merge_from(&f);
            }
        }
        out
    }

    /// (-1, -1) the default format; (c, -1) a column format, (-1, r) a row format (sizes reset to -1, no invalidation); else the cell's own format (cell created if needed).
    pub fn set_cell_format(&self, this: &dyn WinGridInterface, col: i32, row: i32, f: &CellFormat) -> bool {
        if (row & col) == -1 {
            *self.default_format.borrow_mut() = f.clone();
            return true;
        }
        if col != -1 && row != -1 {
            if !this.is_cell_within_bounds(col, row) {
                return false;
            }
            if let Some(c) = self.cell_at(col, row) {
                let mut d = c.borrow_mut();
                let changed = match d.format.as_ref() {
                    None => true,
                    Some(old) => old.font.is_some(),
                };
                d.format = Some(Box::new(f.clone()));
                if changed || f.font.is_some() {
                    self.upd(|s| s.needs_recalc = true);
                }
            } else {
                let c = new_cell();
                c.borrow_mut().format = Some(Box::new(f.clone()));
                self.cells.borrow_mut().insert_cell(col, row, Some(c));
                self.upd(|s| s.needs_recalc = true);
            }
            self.invalidate(this);
            return true;
        }
        let (m, c, r) = if row == -1 { (&self.col_formats, col, 0) } else { (&self.row_formats, 0, row) };
        let mut mm = m.borrow_mut();
        if mm.get_cell_ptr(c, r).is_none() {
            mm.insert_cell(c, r, CellFormatExtra::default());
        }
        if let Some(e) = mm.get_cell_ptr_mut(c, r) {
            e.format = f.clone();
            e.size = -1;
            e.cached_size = -1;
        }
        true
    }

    /// Drops the cell's format; a cell left without data is removed from the matrix.
    pub fn clear_cell_format(&self, this: &dyn WinGridInterface, col: i32, row: i32) -> bool {
        if let Some(c) = self.cell_at(col, row) {
            let fmt = c.borrow_mut().format.take();
            if let Some(f) = fmt {
                let had_font = f.font.is_some();
                drop(f);
                if c.borrow().data.is_null() {
                    self.cells.borrow_mut().remove_cell(col, row);
                    self.upd(|s| s.needs_recalc = true);
                } else if had_font {
                    self.upd(|s| s.needs_recalc = true);
                }
            }
        }
        self.invalidate(this);
        true
    }

    /// The cell's format for the per-attribute setters: created (default)
    /// when missing, the cell too.
    fn with_cell_format(&self, col: i32, row: i32, f: impl FnOnce(&mut CellFormat)) {
        if let Some(c) = self.cell_at(col, row) {
            let mut d = c.borrow_mut();
            let fmt = d.format.get_or_insert_with(|| Box::new(CellFormat::default()));
            f(fmt);
        } else {
            let c = new_cell();
            {
                let mut d = c.borrow_mut();
                let mut fmt = CellFormat::default();
                f(&mut fmt);
                d.format = Some(Box::new(fmt));
            }
            self.cells.borrow_mut().insert_cell(col, row, Some(c));
        }
    }

    /// Recalculation and invalidation only when a font is set or one is replaced.
    pub fn set_cell_font(
        &self,
        this: &dyn WinGridInterface,
        col: i32,
        row: i32,
        font: Option<Rc<dyn FontInterface>>,
    ) -> bool {
        if !this.is_cell_within_bounds(col, row) {
            return false;
        }
        let mut changed = font.is_some();
        if let Some(c) = self.cell_at(col, row) {
            let mut d = c.borrow_mut();
            match d.format.as_mut() {
                None => d.format = Some(Box::new(CellFormat::default())),
                Some(f) => {
                    if f.font.is_some() {
                        changed = true;
                    }
                }
            }
            if let Some(f) = d.format.as_mut() {
                f.font = font;
            }
        } else {
            let c = new_cell();
            let fmt = CellFormat { font, ..CellFormat::default() };
            c.borrow_mut().format = Some(Box::new(fmt));
            self.cells.borrow_mut().insert_cell(col, row, Some(c));
        }
        if !changed {
            return true;
        }
        self.recalc_and_invalidate(this);
        true
    }

    /// Sets colour `idx` of the cell format. Indices outside 0..5 are ignored.
    pub fn set_cell_colors(&self, this: &dyn WinGridInterface, col: i32, row: i32, idx: i32, color: u32) -> bool {
        if !this.is_cell_within_bounds(col, row) {
            return false;
        }
        self.with_cell_format(col, row, |f| match idx {
            0..=5 => f.colors[idx.wrap::<usize>()] = color,
            6 => {
                let b = color.to_le_bytes();
                (f.wrap, f.h_align, f.v_align, f.border) = (b[0], b[1], b[2], b[3]);
            }
            7 => f.border_color = color,
            _ => {}
        });
        self.invalidate(this);
        true
    }

    pub fn set_cell_wrapping(&self, this: &dyn WinGridInterface, col: i32, row: i32, wrap: i32) -> bool {
        if !this.is_cell_within_bounds(col, row) {
            return false;
        }
        self.with_cell_format(col, row, |f| f.wrap = wrap.trunc::<u8>());
        self.invalidate(this);
        true
    }

    pub fn set_cell_alignment(&self, this: &dyn WinGridInterface, col: i32, row: i32, h: i32, v: i32) -> bool {
        if !this.is_cell_within_bounds(col, row) {
            return false;
        }
        self.with_cell_format(col, row, |f| {
            f.h_align = h.trunc::<u8>();
            f.v_align = v.trunc::<u8>();
        });
        self.invalidate(this);
        true
    }

    pub fn set_cell_border(&self, this: &dyn WinGridInterface, col: i32, row: i32, border: i32, color: u32) -> bool {
        if !this.is_cell_within_bounds(col, row) {
            return false;
        }
        self.with_cell_format(col, row, |f| {
            f.border = border.trunc::<u8>();
            f.border_color = color;
        });
        self.invalidate(this);
        true
    }

    // -----------------------------------------------------------------
    // Text, bitmaps
    // -----------------------------------------------------------------

    /// A text cell's string, or the text of a WinTextEditInterface cell window (via its `GetText`). A text cell without a string reads as empty.
    pub fn get_cell_text_value(&self, this: &dyn WinGridInterface, col: i32, row: i32) -> Option<String> {
        if let Some(c) = self.cell_at(col, row) {
            let d = c.borrow();
            if d.cell_type == cell_type::TEXT {
                let t = d.data.text().unwrap_or(&[]);
                return Some(String::from_utf8_lossy(t).into_owned());
            }
        }
        let w = this.get_cell_window(col, row)?;
        let te = as_text_edit(&*w)?;
        Some(te.get_text())
    }

    /// Editable: into the cell's text edit window (`SetText`), else a new text edit window (class ID 4607) set as the cell window (`SetCellWindow`(…, 1, 1, 1)). Otherwise: a cell window is cleared first; `INT_MAX` coordinates append; out of bounds clears the cell; a null text clears it; else MakeRoom(col, row, 1, mode) and a text cell (len 0 or -1 = up to the NUL). The most recent cell is recorded.
    pub fn set_cell_text_value(
        &self,
        this: &dyn WinGridInterface,
        col: i32,
        row: i32,
        text: Option<&[u8]>,
        len: u32,
        mode: i32,
        editable: bool,
    ) -> bool {
        let win = if col != i32::MAX && row != i32::MAX { this.get_cell_window(col, row) } else { None };
        let m = if mode != 0 { mode } else { 1 };
        let bytes: &[u8] = text.unwrap_or(&[]);
        if editable {
            if let Some(w) = win.as_ref() {
                if let Some(te) = as_text_edit(&**w) {
                    te.set_text(bytes, len, false);
                    return true;
                }
                this.clear_cell(col, row);
            }
            if let Some(tw) = com::create_window(CLSID_GZWIN_TEXT_EDIT) {
                if let Some(te) = as_text_edit(&*tw) {
                    te.set_text(bytes, len, false);
                }
                if tw.query_interface(crate::ids::IID_IGZWIN) {
                    this.set_cell_window(col, row, Some(&tw), true, true, 1);
                }
            }
            return true;
        }
        if win.is_some() {
            this.clear_cell(col, row);
        }
        let (col, row) = self.resolve_append(col, row, true);
        if !this.is_cell_within_bounds(col, row) {
            this.clear_cell(col, row);
            return true;
        }
        match text {
            None => {
                this.clear_cell(col, row);
            }
            Some(t) => {
                let n = if len.wrapping_add(1) <= 1 { c_strlen(t) } else { (len as usize).min(t.len()) };
                let s = t[..n].to_vec();
                self.make_room(this, col, row, 1, m);
                let c = new_cell();
                {
                    let mut d = c.borrow_mut();
                    d.cell_type = cell_type::TEXT;
                    d.col = col;
                    d.row = row;
                    d.data = CellValue::Text(s);
                }
                self.cells.borrow_mut().insert_cell(col, row, Some(c));
                self.recalc_and_invalidate(this);
            }
        }
        {
            let v = (col, row);
            self.upd(|s| s.last_added = v);
        };
        true
    }

    pub fn get_cell_bitmap(&self, col: i32, row: i32) -> Option<Rc<dyn BufferInterface>> {
        let c = self.cell_at(col, row)?;
        let d = c.borrow();
        if d.cell_type != cell_type::BITMAP {
            return None;
        }
        d.data.bitmap().cloned()
    }

    /// As the text, with a bitmap cell; out of bounds clears the cell and returns false.
    pub fn set_cell_bitmap(
        &self,
        this: &dyn WinGridInterface,
        col: i32,
        row: i32,
        bmp: Option<Rc<dyn BufferInterface>>,
        mode: i32,
    ) -> bool {
        let (col, row) = self.resolve_append(col, row, true);
        if !this.is_cell_within_bounds(col, row) {
            this.clear_cell(col, row);
            return false;
        }
        match bmp {
            None => {
                this.clear_cell(col, row);
            }
            Some(b) => {
                self.make_room(this, col, row, 1, if mode != 0 { mode } else { 1 });
                let c = new_cell();
                {
                    let mut d = c.borrow_mut();
                    d.cell_type = cell_type::BITMAP;
                    d.col = col;
                    d.row = row;
                    d.data = CellValue::Bitmap(b);
                }
                self.cells.borrow_mut().insert_cell(col, row, Some(c));
                self.recalc_and_invalidate(this);
            }
        }
        {
            let v = (col, row);
            self.upd(|s| s.last_added = v);
        };
        true
    }

    /// A text cell's lines (1 with flag 0x800 or 0x20000, else the font's `CalculateNumberOfLines` in the column width) times the font's CharHeight(null, 0); a window's height; a bitmap's height; else the default row height; plus the cell gutters top and bottom.
    pub fn calculate_cell_height(
        &self,
        this: &dyn WinGridInterface,
        col: i32,
        row: i32,
        cell: Option<&CellRef>,
    ) -> i32 {
        let mut h = self.rd(|s| s.default_row_height);
        let g = self.rd(|s| s.cell_gutters);
        let cell = match cell {
            Some(c) => c.clone(),
            None => match self.cell_at(col, row) {
                Some(c) => c,
                None => return g[3].wrapping_add(h.wrapping_add(g[1])),
            },
        };
        let (ty, data) = {
            let d = cell.borrow();
            (d.cell_type, d.data.clone())
        };
        match ty {
            cell_type::TEXT => {
                if let Some(t) = data.text()
                    && !t.is_empty()
                {
                    let fmt = this.cell_format(col, row);
                    {
                        if let Some(font) = fmt.font.as_ref() {
                            let lh = font.char_height(&[]);
                            if lh != 0 {
                                let lines = if self.rd(|s| s.flags)
                                    & (grid_flag::TEXT_WRAPPING | grid_flag::SEPARATE_BACKGROUNDS)
                                    == 0
                                {
                                    let w = self.get_column_width_internal(col);
                                    font.calculate_number_of_lines(t, w.cast_unsigned()).cast_signed()
                                } else {
                                    1
                                };
                                h = lines.wrapping_mul(lh);
                            }
                        }
                    }
                }
            }
            cell_type::WINDOW => {
                if let Some(w) = data.window() {
                    h = w.get_h();
                }
            }
            cell_type::BITMAP => {
                if let Some(b) = data.bitmap() {
                    h = b.height().cast_signed();
                }
            }
            _ => {}
        }
        g[3].wrapping_add(h.wrapping_add(g[1]))
    }

    // -----------------------------------------------------------------
    // Cell windows
    // -----------------------------------------------------------------

    pub fn get_cell_window(&self, col: i32, row: i32) -> Option<WinRef> {
        let c = self.cell_at(col, row)?;
        let d = c.borrow();
        if d.cell_type != cell_type::WINDOW {
            return None;
        }
        d.data.window().cloned()
    }

    /// A window that already is a cell window (by pointer; a null window by ID 0) is refused. `INT_MAX` coordinates append (an empty grid's column is 0). Out of bounds clears the cell (false); a null window clears it; else `MakeRoom`, a window cell (sizing bits: fitHeight ? fitWidth | 2 : 1, when either is set) and `DoWindowAddition`.
    #[allow(clippy::too_many_arguments)]
    pub fn set_cell_window(
        &self,
        this: &dyn WinGridInterface,
        col: i32,
        row: i32,
        w: Option<&WinRef>,
        fit_w: bool,
        fit_h: bool,
        mode: i32,
    ) -> bool {
        if this.is_window_a_cell_window(w, 0, None, None) {
            return false;
        }
        let (col, row) = self.resolve_append(col, row, true);
        if !this.is_cell_within_bounds(col, row) {
            this.clear_cell(col, row);
            return false;
        }
        match w {
            None => {
                this.clear_cell(col, row);
            }
            Some(w) => {
                self.make_room(this, col, row, 1, if mode != 0 { mode } else { 1 });
                let c = new_cell();
                {
                    let mut d = c.borrow_mut();
                    d.cell_type = cell_type::WINDOW;
                    d.col = col;
                    d.row = row;
                    d.data = CellValue::Window(w.clone());
                    if fit_w || fit_h {
                        d.window_sizing = if fit_h { (i32::from(fit_w)) | 2 } else { 1 };
                    }
                }
                self.cells.borrow_mut().insert_cell(col, row, Some(c));
                self.do_window_addition(this, col, row, w, fit_w, fit_h);
                self.recalc_and_invalidate(this);
            }
        }
        {
            let v = (col, row);
            self.upd(|s| s.last_added = v);
        };
        true
    }

    /// `SendToBack`, SetFlag(0x800, false), `ChildAdd`, into the window set (if not there), `PlaceCellWindow`.
    pub fn do_window_addition(
        &self,
        this: &dyn WinGridInterface,
        col: i32,
        row: i32,
        w: &WinRef,
        fit_w: bool,
        fit_h: bool,
    ) {
        w.send_to_back();
        w.set_flag(flags::SORTABLE, false);
        this.child_add(w);
        self.cell_windows.borrow_mut().entry(w.win().handle()).or_insert_with(|| WindowCell {
            cell_type: cell_type::WINDOW,
            col,
            row,
            win: w.clone(),
        });
        self.place_cell_window(this, col, row, w, fit_w, fit_h);
    }

    /// Hidden outside the visible range (inclusive), else shown at the cell rect minus the cell gutters (`MoveTo`, optional `SetW` / `SetH`, then `SetArea` with the whole rect, unconditionally).
    pub fn place_cell_window(
        &self,
        this: &dyn WinGridInterface,
        col: i32,
        row: i32,
        w: &WinRef,
        fit_w: bool,
        fit_h: bool,
    ) {
        if this.win().flags() & flags::INITIALIZED == 0 {
            return;
        }
        let vr = this.get_cell_visible_range();
        if vr.left > col || vr.top > row || vr.right < col || vr.bottom < row {
            w.hide_window();
            return;
        }
        let r = self.inset_cell_rect(this.get_cell_rect(col, row));
        w.show_window();
        w.win_move_to(r.left, r.top);
        if fit_w {
            w.set_w(r.right - r.left);
        }
        if fit_h {
            w.set_h(r.bottom - r.top);
        }
        w.set_area(r.left, r.top, r.right, r.bottom);
    }

    /// The cell rect minus the cell gutters.
    pub(super) fn inset_cell_rect(&self, mut r: Rect) -> Rect {
        let g = self.rd(|s| s.cell_gutters);
        r.left += g[0];
        r.top += g[1];
        r.right -= g[2];
        r.bottom -= g[3];
        r
    }

    /// Out of the window set, `ChildRemove`, release.
    pub fn do_window_removal(&self, this: &dyn WinGridInterface, _col: i32, _row: i32, w: &WinRef) {
        let removed = self.cell_windows.borrow_mut().remove(&w.win().handle());
        if removed.is_none() {
            return;
        }
        this.child_remove(w);
        drop(removed);
    }

    /// Every window cell, shown at its cell (sizing bits from the `CellData`) or hidden outside the visible range.
    pub fn place_all_cell_windows(&self, this: &dyn WinGridInterface) {
        if this.win().flags() & flags::INITIALIZED == 0 {
            return;
        }
        let vr = this.get_cell_visible_range();
        let list: Vec<WindowCell> = self.cell_windows.borrow().values().cloned().collect();
        for wc in list {
            if wc.cell_type != cell_type::WINDOW {
                continue;
            }
            let Some(c) = self.cell_at(wc.col, wc.row) else { continue };
            let (col, row, w, sizing) = {
                let d = c.borrow();
                let Some(w) = d.data.window().cloned() else { continue };
                (d.col, d.row, w, d.window_sizing)
            };
            if vr.left <= col && vr.top <= row && vr.right >= col && vr.bottom >= row {
                let r = self.inset_cell_rect(this.get_cell_rect(col, row));
                w.show_window();
                w.win_move_to(r.left, r.top);
                if sizing & 1 != 0 {
                    w.set_w(r.right - r.left);
                }
                if sizing & 2 != 0 {
                    w.set_h(r.bottom - r.top);
                }
            } else {
                w.hide_window();
            }
        }
    }

    /// The window set entry of a moved window cell takes the new position.
    pub fn do_cell_window_move(&self, cell: &CellData) {
        if cell.cell_type != cell_type::WINDOW {
            return;
        }
        let Some(w) = cell.data.window() else { return };
        let mut set = self.cell_windows.borrow_mut();
        for wc in set.values_mut() {
            if wc.cell_type == cell_type::WINDOW && same_win(&wc.win, w) {
                wc.col = cell.col;
                wc.row = cell.row;
                return;
            }
        }
    }

    /// By window, or by ID when `w` is null; the first match in set order fills col / row.
    pub fn is_window_a_cell_window(
        &self,
        w: Option<&WinRef>,
        id: u32,
        col: Option<&mut i32>,
        row: Option<&mut i32>,
    ) -> bool {
        let set = self.cell_windows.borrow();
        for wc in set.values() {
            let hit = match w {
                None => wc.win.get_id() == id,
                Some(w) => same_win(&wc.win, w),
            };
            if hit {
                if let Some(c) = col {
                    *c = wc.col;
                }
                if let Some(r) = row {
                    *r = wc.row;
                }
                return true;
            }
        }
        false
    }

    /// The widest window of each column becomes its cached width when wider; then the row caches are reset (`SetSizeCachedActualForRow(0, INT_MAX, -1)`) and the grid recalculated.
    pub fn resize_column_to_fit_cell_windows(&self, this: &dyn WinGridInterface, mut col: i32, mut count: i32) {
        if count == 0 {
            return;
        }
        let mut changed = false;
        loop {
            count = count.wrapping_sub(1);
            let cells = self.cells.borrow().col_cells(col);
            let mut widest = -1i32;
            for (c, r) in cells {
                let Some(cell) = self.cell_at(c, r) else { continue };
                let d = cell.borrow();
                if d.cell_type == cell_type::WINDOW
                    && let Some(w) = d.data.window()
                {
                    let wv = w.get_w();
                    if widest == -1 || wv > widest {
                        widest = wv;
                    }
                }
            }
            if widest != -1 {
                let mut m = self.col_formats.borrow_mut();
                if m.get_cell_ptr(col, 0).is_none() {
                    m.insert_cell(col, 0, CellFormatExtra::default());
                }
                if let Some(e) = m.get_cell_ptr_mut(col, 0)
                    && (i32::from(e.cached_size) == -1 || widest > i32::from(e.cached_size))
                {
                    e.cached_size = widest.trunc::<i16>();
                    changed = true;
                }
            }
            col = col.wrapping_add(1);
            if count == 0 {
                break;
            }
        }
        if !changed {
            return;
        }
        self.set_size_cached_actual_for_row(0, i32::MAX, -1);
        self.recalc_and_invalidate(this);
    }

    // -----------------------------------------------------------------
    // Extra data
    // -----------------------------------------------------------------

    /// Mode 1; a missing cell is created only for non-null data; a null slot fails.
    pub fn set_cell_extra_data(&self, this: &dyn WinGridInterface, col: i32, row: i32, extra: ExtraSlot) -> bool {
        self.upd(|s| s.extra_data_mode = 1);
        if !this.is_cell_within_bounds(col, row) {
            return false;
        }
        match self.cell_slot(col, row) {
            Some(Some(c)) => {
                c.borrow_mut().extra = extra;
                true
            }
            Some(None) => false,
            None => {
                if extra.is_none() {
                    return true;
                }
                let c = new_cell();
                c.borrow_mut().extra = extra;
                self.cells.borrow_mut().insert_cell(col, row, Some(c));
                true
            }
        }
    }

    pub fn get_cell_extra_data(&self, col: i32, row: i32) -> ExtraSlot {
        self.cell_at(col, row).and_then(|c| c.borrow().extra.clone())
    }

    /// Sets a column's extra data (mode 1), but only when the column is within bounds, checked through the virtual `IsColumnWithinBounds`.
    pub fn set_column_extra_data(&self, this: &dyn WinGridInterface, col: i32, extra: ExtraSlot) -> bool {
        self.upd(|s| s.extra_data_mode = 1);
        if !this.is_column_within_bounds(col) {
            return false;
        }
        self.col_extra.borrow_mut().insert(col.cast_unsigned(), extra);
        true
    }

    /// Sets a row's extra data, but only when the row is within bounds, checked through the virtual `IsRowWithinBounds`.
    pub fn set_row_extra_data(&self, this: &dyn WinGridInterface, row: i32, extra: ExtraSlot) -> bool {
        self.upd(|s| s.extra_data_mode = 1);
        if !this.is_row_within_bounds(row) {
            return false;
        }
        self.row_extra.borrow_mut().insert(row.cast_unsigned(), extra);
        true
    }

    /// Reads the cell's extra data via `GetCellExtraData` (mode 1 around the call, 2 after), then queries the object for its interface.
    /// A raw pointer stored with `SetCellExtraData` is not an object, so it yields nothing here.
    pub fn get_cell_extra_data_object(
        &self,
        this: &dyn WinGridInterface,
        col: i32,
        row: i32,
        iid: u32,
    ) -> Option<framework::DynObj> {
        self.upd(|s| s.extra_data_mode = 1);
        let v = this.get_cell_extra_data(col, row);
        self.upd(|s| s.extra_data_mode = 2);
        match v {
            Some(ExtraData::Object(o)) => o.by_id(iid),
            _ => None,
        }
    }

    /// The object is `AddRef`'d, but the cell receives the grid's own extra data via `SetCellExtraData`. The new object's reference is leaked and never released. The old object is released.
    pub fn set_cell_extra_data_object(
        &self,
        this: &dyn WinGridInterface,
        col: i32,
        row: i32,
        obj: Option<Rc<dyn Object>>,
    ) -> bool {
        self.upd(|s| s.extra_data_mode = 2);
        if !this.is_cell_within_bounds(col, row) {
            return false;
        }
        if let Some(o) = obj {
            std::mem::forget(o);
        }
        self.upd(|s| s.extra_data_mode = 1);
        let old = this.get_cell_extra_data(col, row);
        self.upd(|s| s.extra_data_mode = 2);
        drop(old);
        self.upd(|s| s.extra_data_mode = 1);
        let grid_extra = self.extra_data.borrow().clone();
        this.set_cell_extra_data(col, row, grid_extra);
        self.upd(|s| s.extra_data_mode = 2);
        true
    }

    // -----------------------------------------------------------------
    // Sorting
    // -----------------------------------------------------------------

    /// The `STLCompare` "less" of `SortColumn` / `SortRow` (verified in the
    /// binary): the keys index the collected cells; with `order == 0`
    /// `fn(a, b)`, otherwise `fn(b, a)`; less means a negative result. The
    /// keys are sorted with `std::stable_sort`, see [`stable_sort`].
    fn sort_keys(keys: &mut [i32], cells: &[CellRef], order: i32, f: SortFunction) {
        let flag = order == 0;
        let get = |k: i32| -> Option<CellData> {
            if k >= 0 && (k.wrap::<usize>()) < cells.len() {
                Some(cells[k.wrap::<usize>()].borrow().clone())
            } else {
                None
            }
        };
        let mut less = |a: i32, b: i32| -> bool {
            let (ca, cb) = (get(a), get(b));
            let r = if flag { f(ca.as_ref(), cb.as_ref()) } else { f(cb.as_ref(), ca.as_ref()) };
            r < 0
        };
        stable_sort(keys, &mut less);
    }

    /// Sorts the rows of the column's cells with the comparator. Then, in this column (or in every used column if `all` is set), cells are removed and re-inserted at the index their row has in the sorted list. Rows not in the list go after, in order.
    /// The selection is remapped the same way. The row height caches of the old and new used ranges are reset.
    pub fn sort_column(
        &self,
        this: &dyn WinGridInterface,
        col: i32,
        order: i32,
        all: bool,
        compare: Option<SortFunction>,
    ) {
        let mut used0 = Rect::new(0, 0, 0, 0);
        this.get_cell_used_range(&mut used0);
        let f = compare.unwrap_or(default_sort_function);
        let mut keys: Vec<i32> = Vec::new();
        let mut cells: Vec<CellRef> = Vec::new();
        for (c, r) in self.cells.borrow().col_cells(col) {
            if let Some(Some(cell)) = self.cells.borrow().get_cell_ptr(c, r) {
                keys.push(cell.borrow().row);
                cells.push(cell.clone());
            }
        }
        Self::sort_keys(&mut keys, &cells, order, f);
        let (c0, c1) = if all { (used0.left, used0.right.wrapping_add(1)) } else { (col, col.wrapping_add(1)) };
        if !all || 1 - used0.left + used0.right > 0 {
            let mut c = c0;
            loop {
                let mut vec: Vec<CellRef> = Vec::new();
                for (cc, r) in self.cells.borrow().col_cells(c) {
                    if let Some(Some(cell)) = self.cells.borrow().get_cell_ptr(cc, r) {
                        vec.push(cell.clone());
                    }
                }
                for v in &vec {
                    let (vc, vr) = (v.borrow().col, v.borrow().row);
                    self.cells.borrow_mut().remove_cell(vc, vr);
                }
                let mut next = keys.len().trunc::<i32>();
                for v in &vec {
                    let row = v.borrow().row;
                    if let Some(i) = keys.iter().position(|&k| k == row) {
                        v.borrow_mut().row = i.trunc::<i32>();
                    } else {
                        v.borrow_mut().row = next;
                        next += 1;
                    }
                    let (vc, vr) = (v.borrow().col, v.borrow().row);
                    self.cells.borrow_mut().insert_cell(vc, vr, Some(v.clone()));
                }
                c = c.wrapping_add(1);
                if c >= c1 {
                    break;
                }
            }
        }
        let mut next = keys.len().trunc::<i32>();
        let old: Vec<CellCoordinates> = self.selection.borrow().clone();
        let mut list = Vec::with_capacity(old.len());
        for s in old {
            if s.col != col && !all {
                list.push(s);
            } else {
                let i = if let Some(p) = keys.iter().position(|&k| k == s.row) {
                    p.trunc::<i32>()
                } else {
                    let n = next;
                    next += 1;
                    n
                };
                list.push(CellCoordinates::new(s.col, i));
            }
        }
        *self.selection.borrow_mut() = list;
        self.sort_finish(this, used0);
    }

    /// Works like `sort_column`, but sorts the columns of the row's cells. The selection remap looks up each selected cell's row (not its column) among the sorted columns.
    pub fn sort_row(
        &self,
        this: &dyn WinGridInterface,
        row: i32,
        order: i32,
        all: bool,
        compare: Option<SortFunction>,
    ) {
        let mut used0 = Rect::new(0, 0, 0, 0);
        this.get_cell_used_range(&mut used0);
        let f = compare.unwrap_or(default_sort_function);
        let mut keys: Vec<i32> = Vec::new();
        let mut cells: Vec<CellRef> = Vec::new();
        for (c, r) in self.cells.borrow().row_cells(row) {
            if let Some(Some(cell)) = self.cells.borrow().get_cell_ptr(c, r) {
                keys.push(cell.borrow().col);
                cells.push(cell.clone());
            }
        }
        Self::sort_keys(&mut keys, &cells, order, f);
        let (r0, r1) = if all { (used0.top, used0.bottom.wrapping_add(1)) } else { (row, row.wrapping_add(1)) };
        if !all || 1 - used0.top + used0.bottom > 0 {
            let mut r = r0;
            loop {
                let mut vec: Vec<CellRef> = Vec::new();
                for (c, rr) in self.cells.borrow().row_cells(r) {
                    if let Some(Some(cell)) = self.cells.borrow().get_cell_ptr(c, rr) {
                        vec.push(cell.clone());
                    }
                }
                for v in &vec {
                    let (vc, vr) = (v.borrow().col, v.borrow().row);
                    self.cells.borrow_mut().remove_cell(vc, vr);
                }
                let mut next = keys.len().trunc::<i32>();
                for v in &vec {
                    let colv = v.borrow().col;
                    if let Some(i) = keys.iter().position(|&k| k == colv) {
                        v.borrow_mut().col = i.trunc::<i32>();
                    } else {
                        v.borrow_mut().col = next;
                        next += 1;
                    }
                    let (vc, vr) = (v.borrow().col, v.borrow().row);
                    self.cells.borrow_mut().insert_cell(vc, vr, Some(v.clone()));
                }
                r = r.wrapping_add(1);
                if r >= r1 {
                    break;
                }
            }
        }
        let mut next = keys.len().trunc::<i32>();
        let old: Vec<CellCoordinates> = self.selection.borrow().clone();
        let mut list = Vec::with_capacity(old.len());
        for s in old {
            if s.row != row && !all {
                list.push(s);
            } else {
                let i = if let Some(p) = keys.iter().position(|&k| k == s.row) {
                    p.trunc::<i32>()
                } else {
                    let n = next;
                    next += 1;
                    n
                };
                list.push(CellCoordinates::new(i, s.row));
            }
        }
        *self.selection.borrow_mut() = list;
        self.sort_finish(this, used0);
    }

    /// The tail both sorts share: the union of the used ranges before and
    /// after, `SetSizeCachedActualForRow` over its rows, recalc, invalidate.
    fn sort_finish(&self, this: &dyn WinGridInterface, used0: Rect) {
        let mut used1 = Rect::new(0, 0, 0, 0);
        this.get_cell_used_range(&mut used1);
        let top = if used0.top < used1.top { used0.top } else { used1.top };
        let bottom = if used0.bottom > used1.bottom { used0.bottom } else { used1.bottom };
        self.set_size_cached_actual_for_row(top, 1 - top + bottom, -1);
        self.recalc_and_invalidate(this);
    }

    // -----------------------------------------------------------------
    // Search
    // -----------------------------------------------------------------

    /// Finds the first text cell (row-major) in the given column and row ranges whose string contains the text. A count of `INT_MAX` means unbounded. With `sameLength`, only strings of exactly that length match. A `len` of 0 or -1 means the text is read up to the NUL.
    #[allow(clippy::too_many_arguments)]
    pub fn find_cell_text(
        &self,
        text: Option<&[u8]>,
        len: u32,
        col: i32,
        columns: i32,
        row: i32,
        rows: i32,
        out_col: &mut i32,
        out_row: &mut i32,
        same_length: bool,
    ) -> bool {
        let Some(t) = text else { return false };
        let n = if len.wrapping_add(1) <= 1 { c_strlen(t) } else { (len as usize).min(t.len()) };
        let needle = &t[..n];
        for (c, r) in self.cells.borrow().all_cells() {
            let Some(Some(cell)) = self.cells.borrow().get_cell_ptr(c, r).cloned() else { continue };
            let d = cell.borrow();
            let in_cols = d.col >= col && (columns == i32::MAX || d.col < columns.wrapping_add(col));
            let in_rows = row <= d.row && (rows == i32::MAX || d.row < rows.wrapping_add(row));
            if !(in_cols && in_rows && d.cell_type == cell_type::TEXT) {
                continue;
            }
            let Some(s) = d.data.text() else { continue };
            if same_length && s.len() != n {
                continue;
            }
            if string_find(s, needle) < s.len() {
                *out_col = d.col;
                *out_row = d.row;
                return true;
            }
        }
        false
    }
}
