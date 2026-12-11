//! The grid's selection (a list of `CellCoordinates`, front first) and its rules:
//! 0 a column is selected when any cell of it is in the list, 1 a row likewise, any other value the
//! cell itself; at most `max_selection` entries.

use super::WinGridInterface;
use super::data::WinGridData;
use super::types::CellCoordinates;
use framework::cast::*;

impl WinGridData {
    /// Returns whether the cell at `col`, `row` is currently selected, according to the selection rule.
    pub fn get_cell_is_selected(&self, col: i32, row: i32) -> bool {
        let sel = self.selection.borrow();
        match self.rd(|s| s.selection_rule) {
            0 => sel.iter().any(|c| c.col == col),
            1 => sel.iter().any(|c| c.row == row),
            _ => sel.iter().any(|c| c.col == col && c.row == row),
        }
    }

    /// Adds or removes a cell from the selection. It only acts when the state actually changes, as checked by `get_cell_is_selected`.
    /// Deselecting removes every entry that matches the cell under the selection rule. Selecting appends the cell while the list is below the maximum.
    /// Always invalidates the grid and returns whether the list changed.
    pub fn add_cell_to_selection(&self, this: &dyn WinGridInterface, col: i32, row: i32, select: bool) -> bool {
        let is_sel = this.get_cell_is_selected(col, row);
        let mut changed = false;
        if select != is_sel {
            let mut sel = self.selection.borrow_mut();
            if !select {
                let before = sel.len();
                match self.rd(|s| s.selection_rule) {
                    0 => sel.retain(|c| c.col != col),
                    1 => sel.retain(|c| c.row != row),
                    _ => sel.retain(|c| !(c.col == col && c.row == row)),
                }
                changed = sel.len() != before;
            } else if self.rd(|s| s.max_selection) > sel.len().trunc::<i32>() {
                sel.push(CellCoordinates::new(col, row));
                changed = true;
            }
        }
        self.invalidate(this);
        changed
    }

    /// Clears the selection and invalidates the grid only if the list was not empty.
    pub fn clear_selection(&self, this: &dyn WinGridInterface) -> bool {
        if self.selection.borrow().is_empty() {
            return true;
        }
        self.selection.borrow_mut().clear();
        self.invalidate(this);
        true
    }

    /// Makes the given cell the only selected cell. Returns `false` when the maximum is 0 or when the cell is already the only selected one.
    /// Otherwise it clears the selection, adds the cell via `add_cell_to_selection`, and invalidates the grid.
    pub fn set_selection(&self, this: &dyn WinGridInterface, col: i32, row: i32) -> bool {
        if self.rd(|s| s.max_selection) <= 0 {
            return false;
        }
        if this.get_cell_is_selected(col, row) && self.selection.borrow().len() == 1 {
            return false;
        }
        this.clear_selection();
        this.add_cell_to_selection(col, row, true);
        self.invalidate(this);
        true
    }

    /// Sets the selection rule and the maximum number of selected cells, then clears the current selection.
    pub fn set_selection_rules(&self, this: &dyn WinGridInterface, rule: i32, max: i32) -> bool {
        self.upd(|s| s.selection_rule = rule);
        self.upd(|s| s.max_selection = max);
        this.clear_selection();
        true
    }

    /// Copies the selected cells into the caller's buffer. The count is lowered to the number of selected cells, and when a buffer is given only the first `count` entries are copied.
    /// A negative count is kept negative and in that case the whole list is copied.
    pub fn get_selection_array(&self, out: Option<&mut Vec<CellCoordinates>>, count: &mut i32) -> bool {
        let sel = self.selection.borrow();
        if *count > sel.len().trunc::<i32>() {
            *count = sel.len().trunc::<i32>();
        }
        let Some(out) = out else { return true };
        out.clear();
        let n = ((*count).cast_unsigned() as usize).min(sel.len());
        out.extend(sel.iter().take(n).copied());
        true
    }
}
