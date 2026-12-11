//! WinGrid: life cycle, default formatting, the layout (`RecalculateAll`,
//! the areas, column widths / row heights and their caches), the grid
//! flags, scrolling, the scrollbars, headers, visibility and the cursor hit
//! test.

use std::cell::Cell;
use std::rc::Rc;

use framework::math::Rect;

use crate::draw::{BufferInterface, FontInterface};
use crate::flags;
use crate::services;
use crate::win::base;
use framework::cast::*;

use super::data::{self, WinGridData};
use super::types::{CellCoordinates, CellFormat, CellFormatExtra, UNSET_COLOR, UNSET_WRAP, hit};
use super::{SYS_FONT_DEFAULT, WinGridInterface, as_scrollbar, grid_flag};

thread_local! {
    /// Reentry depth counter for `recalculate_all`.
    static RECALC_DEPTH: Cell<i32> = const { Cell::new(0) };
}

/// `(unsigned)(limit + 1) < 2`: no limit (-1 or 0).
pub(super) fn no_limit(limit: i32) -> bool {
    (limit.wrapping_add(1).cast_unsigned()) < 2
}

fn same_font(a: Option<&Rc<dyn FontInterface>>, b: Option<&Rc<dyn FontInterface>>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => std::ptr::eq(Rc::as_ptr(x).cast::<()>(), Rc::as_ptr(y).cast::<()>()),
        (None, None) => true,
        _ => false,
    }
}

impl WinGridData {
    // -----------------------------------------------------------------
    // Life cycle
    // -----------------------------------------------------------------

    /// Runs only once, guarded by an init flag: initialises the base window, reads the current language (1 when the language service is unavailable), applies default formatting, and recalculates.
    pub fn init(&self, this: &dyn WinGridInterface) -> bool {
        if this.win().flags() & flags::INITIALIZED != 0 {
            return true;
        }
        base::init(this);
        {
            let v = super::current_language().unwrap_or(1);
            self.upd(|s| s.language = v);
        };
        self.set_default_formatting(this);
        self.recalculate_all(this);
        true
    }

    /// Disposes of all cell data, then releases the background bitmap, owner-draw target, both fonts, and the scrollbar images.
    /// The two scrollbars are not destroyed here: they remain child windows that the base shutdown deletes. Then runs the base shutdown.
    pub fn shutdown(&self, this: &dyn WinGridInterface) -> bool {
        self.dispose_of_all_cell_data(this);
        let b = self.background_bitmap.borrow_mut().take();
        drop(b);
        let o = self.owner_draw.borrow_mut().take();
        drop(o);
        let f = self.default_format.borrow_mut().font.take();
        drop(f);
        let f = self.heading_format.borrow_mut().font.take();
        drop(f);
        let s = self.vscroll.borrow_mut().take();
        drop(s);
        let s = self.hscroll.borrow_mut().take();
        drop(s);
        let i = self.vscroll_image.borrow_mut().take();
        drop(i);
        let i = self.hscroll_image.borrow_mut().take();
        drop(i);
        base::shutdown(this)
    }

    /// Fills in unset fields of the default and heading formats, the outline colour and the grid line colours (0xFF000000 for both).
    /// Black is (0, 0, 0) and white is (255, 255, 255).
    pub fn set_default_formatting(&self, this: &dyn WinGridInterface) {
        if self.default_format.borrow().font.is_none() {
            let f = services::wcm().and_then(|w| w.system_font(SYS_FONT_DEFAULT));
            self.default_format.borrow_mut().font = f;
        }
        let black = this.make_fill_color(0, 0, 0);
        let white = this.make_fill_color(255, 255, 255);
        self.upd(|s| s.outline_color = black);
        self.upd(|s| s.vline_color = 0xFF00_0000);
        self.upd(|s| s.hline_color = 0xFF00_0000);
        {
            let mut d = self.default_format.borrow_mut();
            if d.colors[0] == UNSET_COLOR {
                d.colors[0] = black;
            }
            if d.colors[1] == UNSET_COLOR {
                d.colors[1] = white;
            }
            if d.colors[4] == UNSET_COLOR {
                d.colors[4] = white;
            }
            if d.colors[5] == UNSET_COLOR {
                d.colors[5] = black;
            }
        }
        if self.default_format.borrow().colors[2] == UNSET_COLOR {
            let g = this.make_fill_color(192, 192, 192);
            self.default_format.borrow_mut().colors[2] = g;
        }
        {
            let mut d = self.default_format.borrow_mut();
            if d.colors[3] == UNSET_COLOR {
                d.colors[3] = white;
            }
            if d.wrap == UNSET_WRAP {
                d.wrap = 1;
            }
            if d.h_align == 0 {
                d.h_align = 2;
            }
            if d.v_align == 0 {
                d.v_align = 5;
            }
            if d.border == 0 {
                d.border = 0;
            }
            if d.border_color == UNSET_COLOR {
                d.border_color = black;
            }
        }
        if self.heading_format.borrow().font.is_none() {
            let f = services::wcm().and_then(|w| w.system_font(SYS_FONT_DEFAULT));
            self.heading_format.borrow_mut().font = f;
        }
        {
            let mut h = self.heading_format.borrow_mut();
            if h.colors[0] == UNSET_COLOR {
                h.colors[0] = black;
            }
            if h.colors[1] == UNSET_COLOR {
                h.colors[1] = white;
            }
            if h.colors[4] == UNSET_COLOR {
                h.colors[4] = black;
            }
        }
        if self.heading_format.borrow().colors[5] == UNSET_COLOR {
            let c = this.make_fill_color(220, 220, 255);
            self.heading_format.borrow_mut().colors[5] = c;
        }
        if self.heading_format.borrow().colors[2] == UNSET_COLOR {
            let c = this.make_fill_color(128, 128, 128);
            self.heading_format.borrow_mut().colors[2] = c;
        }
        if self.heading_format.borrow().colors[3] == UNSET_COLOR {
            let c = this.make_fill_color(220, 220, 220);
            self.heading_format.borrow_mut().colors[3] = c;
        }
        let mut h = self.heading_format.borrow_mut();
        if h.wrap == UNSET_WRAP {
            h.wrap = 1;
        }
        if h.h_align == 0 {
            h.h_align = 2;
        }
        if h.v_align == 0 {
            h.v_align = 6;
        }
        if h.border == 0 {
            h.border = 0;
        }
        if h.border_color == UNSET_COLOR {
            h.border_color = black;
        }
    }

    /// Reentry is capped by a depth counter (at most 2). Measures the grid and cell areas, then works out how many columns and rows fit from the first visible ones. A last partially visible cell counts by its fraction when above 0.05.
    /// Adds or removes scrollbars, and recurses once more if that changed them. Places cell windows at depth 1.
    /// The recalculation flag is cleared even when paused or uninitialised.
    pub fn recalculate_all(&self, this: &dyn WinGridInterface) -> bool {
        let depth = RECALC_DEPTH.with(std::cell::Cell::get);
        if depth > 1 {
            return true;
        }
        RECALC_DEPTH.with(|d| d.set(depth + 1));
        if self.rd(|s| s.pause_count) <= 0 && this.win().flags() & flags::INITIALIZED != 0 {
            let ga = this.get_grid_area();
            let ca = this.get_cell_area();
            {
                let v = (ga.right - ga.left, ga.bottom - ga.top);
                self.upd(|s| s.grid_size = v);
            };
            {
                let v = (ca.right - ca.left, ca.bottom - ca.top);
                self.upd(|s| s.cell_area_size = v);
            };
            // Columns.
            self.upd(|s| s.visible_cols = 0.0);
            let mut c = self.rd(|s| s.first_col);
            let lim = self.rd(|s| s.col_limit);
            let mut end = if no_limit(lim) { i32::MAX } else { lim };
            if (self.rd(|s| s.flags).trunc::<u16>().cast_signed()) >= 0 {
                let mut used = Rect::new(0, 0, 0, 0);
                this.get_cell_used_range(&mut used);
                if used.right <= end {
                    end = used.right.wrapping_add(1);
                }
            }
            let cell_w = self.rd(|s| s.cell_area_size).0;
            let mut acc = 0i32;
            while c < end {
                let w = self.get_column_width_internal(c).wrapping_add(acc);
                if w > cell_w {
                    let frac = (cell_w.to_f32_lossy() - acc.to_f32_lossy()) / (w.to_f32_lossy() - acc.to_f32_lossy());
                    if frac.abs() > 0.05 {
                        {
                            let v = frac + self.rd(|s| s.visible_cols);
                            self.upd(|s| s.visible_cols = v);
                        };
                    }
                    break;
                }
                {
                    let v = self.rd(|s| s.visible_cols) + 1.0;
                    self.upd(|s| s.visible_cols = v);
                };
                c += 1;
                acc = w;
            }
            // Rows.
            self.upd(|s| s.visible_rows = 0.0);
            let mut r = self.rd(|s| s.first_row);
            let lim = self.rd(|s| s.row_limit);
            let mut end = if no_limit(lim) { i32::MAX } else { lim };
            if self.rd(|s| s.flags) & grid_flag::ROW_LIMIT == 0 {
                let mut used = Rect::new(0, 0, 0, 0);
                this.get_cell_used_range(&mut used);
                if used.bottom <= end {
                    end = used.bottom.wrapping_add(1);
                }
            }
            let cell_h = self.rd(|s| s.cell_area_size).1;
            let mut acc = 0i32;
            while r < end {
                let h = self.get_row_height_internal(this, r).wrapping_add(acc);
                if h > cell_h {
                    let frac = (cell_h.to_f32_lossy() - acc.to_f32_lossy()) / (h.to_f32_lossy() - acc.to_f32_lossy());
                    if frac.abs() > 0.05 {
                        {
                            let v = frac + self.rd(|s| s.visible_rows);
                            self.upd(|s| s.visible_rows = v);
                        };
                    }
                    break;
                }
                {
                    let v = self.rd(|s| s.visible_rows) + 1.0;
                    self.upd(|s| s.visible_rows = v);
                };
                r += 1;
                acc = h;
            }
            let before = (i32::from(self.vscroll.borrow().is_some())) * 2 + i32::from(self.hscroll.borrow().is_some());
            self.test_for_possible_scroll_bar_addition_or_removal(this);
            let after = (i32::from(self.vscroll.borrow().is_some())) * 2 + i32::from(self.hscroll.borrow().is_some());
            if before != after {
                self.recalculate_all(this);
            }
            if RECALC_DEPTH.with(std::cell::Cell::get) == 1 {
                self.place_all_cell_windows(this);
            }
        }
        self.upd(|s| s.needs_recalc = false);
        RECALC_DEPTH.with(|d| d.set(d.get() - 1));
        true
    }

    /// Recalculates all, then flags another recalculation.
    pub fn refresh(&self, this: &dyn WinGridInterface) -> bool {
        self.recalculate_all(this);
        self.upd(|s| s.needs_recalc = true);
        true
    }

    /// Sets the base window area, then once initialised updates the area sizes, recalculates and invalidates.
    pub fn set_area(&self, this: &dyn WinGridInterface, l: i32, t: i32, r: i32, b: i32) {
        base::set_area(this, l, t, r, b);
        if this.win().flags() & flags::INITIALIZED == 0 {
            return;
        }
        let ga = this.get_grid_area();
        let ca = this.get_cell_area();
        {
            let v = (ga.right - ga.left, ga.bottom - ga.top);
            self.upd(|s| s.grid_size = v);
        };
        {
            let v = (ca.right - ca.left, ca.bottom - ca.top);
            self.upd(|s| s.cell_area_size = v);
        };
        self.recalc_and_invalidate(this);
    }

    /// Returns the window rectangle inset by the gutters: left and top gutters, right and bottom gutters subtracted from the far edges.
    pub fn get_grid_area(&self, this: &dyn WinGridInterface) -> Rect {
        let w = this.get_w();
        let h = this.get_h();
        let g = self.rd(|s| s.gutters);
        Rect::new(g[0], g[1], w - g[2], h - g[3])
    }

    /// The grid area below the column headers and right of the row headers, minus the scrollbars' width and height.
    pub fn get_cell_area(&self, this: &dyn WinGridInterface) -> Rect {
        let w = this.get_w();
        let h = this.get_h();
        let g = self.rd(|s| s.gutters);
        let mut r = Rect::new(g[0], g[1], w - g[2], h - g[3]);
        let f = self.rd(|s| s.flags);
        if f & grid_flag::COLUMN_HEADERS != 0 {
            r.top = g[1] + self.rd(|s| s.col_header_height);
        }
        if f & grid_flag::ROW_HEADERS != 0 {
            r.left = g[0] + self.rd(|s| s.row_header_width);
        }
        let vs = self.vscroll.borrow().clone();
        if let Some(sb) = vs {
            r.right -= sb.get_w();
        }
        let hs = self.hscroll.borrow().clone();
        if let Some(sb) = hs {
            r.bottom -= sb.get_h();
        }
        r
    }

    // -----------------------------------------------------------------
    // Flags
    // -----------------------------------------------------------------

    /// The enabled flag is passed to both scrollbars first, then the base window flag is set.
    pub fn set_win_flag(&self, this: &dyn WinGridInterface, mask: u32, on: bool) -> u32 {
        if mask == flags::ENABLED {
            let vs = self.vscroll.borrow().clone();
            if let Some(sb) = vs {
                sb.set_flag(flags::ENABLED, on);
            }
            let hs = self.hscroll.borrow().clone();
            if let Some(sb) = hs {
                sb.set_flag(flags::ENABLED, on);
            }
        }
        base::set_flag(this, mask, on)
    }

    /// Sets the bit through `set_grid_flags` unless it is already set.
    pub fn set_grid_flag(&self, this: &dyn WinGridInterface, grid_flag: u32) {
        let f = self.rd(|s| s.flags);
        if f & grid_flag != 0 {
            return;
        }
        this.set_grid_flags(f | grid_flag);
    }

    /// Clears the bit through `set_grid_flags` when it is set.
    pub fn clear_grid_flag(&self, this: &dyn WinGridInterface, grid_flag: u32) {
        let f = self.rd(|s| s.flags);
        if f & grid_flag == 0 {
            return;
        }
        this.set_grid_flags(f & !grid_flag);
    }

    /// Scrollbar bits changing removes the scrollbars that are no longer allowed and invalidates. Changing the drop-down bit captures or releases the mouse.
    /// Returns false when nothing changed; otherwise the capture call's result, or true.
    pub fn set_grid_flags(&self, this: &dyn WinGridInterface, new: u32) -> bool {
        let old = self.rd(|s| s.flags);
        if old == new {
            return false;
        }
        let changed = old ^ new;
        self.upd(|s| s.flags = new);
        let mut ret = true;
        if changed & (grid_flag::HORIZONTAL_SCROLLBAR | grid_flag::VERTICAL_SCROLLBAR) != 0 {
            ret = self.remove_scroll_bar(
                this,
                new & grid_flag::VERTICAL_SCROLLBAR == 0,
                new & grid_flag::HORIZONTAL_SCROLLBAR == 0,
            );
            self.recalc_and_invalidate(this);
        }
        if changed & grid_flag::DROP_DOWN == 0 {
            return ret;
        }
        let f = self.rd(|s| s.flags);
        let capturing = data::am_capturing(this);
        if f & grid_flag::DROP_DOWN == 0 {
            if !capturing {
                return false;
            }
            return data::release_capture(this);
        }
        if capturing {
            return true;
        }
        data::set_capture(this)
    }

    /// Sets the base window fill colour, and invalidates when the grid fills its background.
    pub fn set_fill_color(&self, this: &dyn WinGridInterface, native: u32) {
        base::set_fill_color_native(this, native);
        if self.rd(|s| s.flags) & grid_flag::FILL_BACKGROUND != 0 {
            self.invalidate(this);
        }
    }

    // -----------------------------------------------------------------
    // Default formatting setters
    // -----------------------------------------------------------------

    /// Does nothing when the font is already the same.
    pub fn set_default_font(&self, this: &dyn WinGridInterface, font: Option<Rc<dyn FontInterface>>) {
        if same_font(self.default_format.borrow().font.as_ref(), font.as_ref()) {
            return;
        }
        self.default_format.borrow_mut().font = font;
        self.recalc_and_invalidate(this);
    }

    /// Stores the colour in default font colour slot `idx` (0..5).
    pub fn set_default_font_color(&self, color: u32, idx: i32) -> bool {
        if (idx.cast_unsigned()) <= 5 {
            self.default_format.borrow_mut().colors[idx.wrap::<usize>()] = color;
            return true;
        }
        false
    }

    pub fn get_default_font_color(&self, idx: i32) -> Option<u32> {
        if (idx.cast_unsigned()) <= 5 {
            return Some(self.default_format.borrow().colors[idx.wrap::<usize>()]);
        }
        None
    }

    /// Sets the colour of `count` column formats starting at `col`, creating them as needed.
    pub fn set_default_font_color_by_columns(&self, color: u32, idx: i32, col: i32, count: i32) -> bool {
        if (idx.cast_unsigned()) > 5 {
            return false;
        }
        if count <= 0 {
            return true;
        }
        let end = count.wrapping_add(col);
        let mut c = col;
        let mut m = self.col_formats.borrow_mut();
        loop {
            if m.get_cell_ptr(c, 0).is_none() {
                m.insert_cell(c, 0, CellFormatExtra::default());
            }
            if let Some(e) = m.get_cell_ptr_mut(c, 0) {
                e.format.colors[idx.wrap::<usize>()] = color;
            }
            c = c.wrapping_add(1);
            if c >= end {
                break;
            }
        }
        true
    }

    pub fn set_default_font_color_by_rows(&self, color: u32, idx: i32, row: i32, count: i32) -> bool {
        if (idx.cast_unsigned()) > 5 {
            return false;
        }
        if count <= 0 {
            return true;
        }
        let end = count.wrapping_add(row);
        let mut r = row;
        let mut m = self.row_formats.borrow_mut();
        loop {
            if m.get_cell_ptr(0, r).is_none() {
                m.insert_cell(0, r, CellFormatExtra::default());
            }
            if let Some(e) = m.get_cell_ptr_mut(0, r) {
                e.format.colors[idx.wrap::<usize>()] = color;
            }
            r = r.wrapping_add(1);
            if r >= end {
                break;
            }
        }
        true
    }

    /// Sets or clears the text wrapping flag through the grid flag helpers when it changes, then recalculates and invalidates.
    pub fn set_default_text_wrapping(&self, this: &dyn WinGridInterface, on: bool) -> bool {
        let cur = this.is_grid_flag_set(grid_flag::TEXT_WRAPPING);
        if on == cur {
            return true;
        }
        if on {
            this.set_grid_flag(grid_flag::TEXT_WRAPPING);
        } else {
            this.clear_grid_flag(grid_flag::TEXT_WRAPPING);
        }
        self.recalc_and_invalidate(this);
        true
    }

    pub fn set_gutters(&self, this: &dyn WinGridInterface, l: i32, t: i32, r: i32, b: i32) -> bool {
        {
            let v = [l, t, r, b];
            self.upd(|s| s.gutters = v);
        };
        self.recalc_and_invalidate(this);
        true
    }

    /// Sets the outline bit directly, bypassing the flag setter.
    pub fn set_outline_use(&self, on: bool, color: u32) {
        let f = self.rd(|s| s.flags);
        {
            let v = if on { f | grid_flag::OUTLINE_WINDOW } else { f & !grid_flag::OUTLINE_WINDOW };
            self.upd(|s| s.flags = v);
        };
        self.upd(|s| s.outline_color = color);
    }

    /// Keeps the flags above bit 17 and sets the listbox pattern 0x2BA6. When `flag` is set, uses 0x3BA6 and returns early.
    /// One row per item: column limit, no row limit, selection by row. With a positive maximum and no selection, selects (0, 0) without invalidating.
    pub fn act_like_a_listbox(
        &self,
        this: &dyn WinGridInterface,
        columns: i32,
        max_selection: i32,
        listbox_mode: bool,
    ) -> bool {
        let base_flags = self.rd(|s| s.flags) & 0xFFFC_0000;
        {
            let v = base_flags.wrapping_add(11174);
            self.upd(|s| s.flags = v);
        };
        self.upd(|s| s.col_limit = columns);
        self.upd(|s| s.row_limit = -1);
        self.upd(|s| s.selection_rule = 1);
        self.upd(|s| s.max_selection = max_selection);
        if listbox_mode {
            {
                let v = base_flags | 0x3BA6;
                self.upd(|s| s.flags = v);
            };
            return true;
        }
        if max_selection <= 0 {
            this.clear_selection();
            return true;
        }
        if this.get_selection().is_some() {
            return true;
        }
        self.selection.borrow_mut().push(CellCoordinates::new(0, 0));
        true
    }

    // -----------------------------------------------------------------
    // Scrolling
    // -----------------------------------------------------------------

    /// Without a row limit in row-limit mode, only clamps at 0. Otherwise clamps the new first row to the row limit (or the used range), then moves it up while the rows from it do not fill the cell area.
    /// Invalidates when the final value differs from the old first row.
    pub fn scroll_cells_vertically(&self, this: &dyn WinGridInterface, delta: i32) -> bool {
        let old = self.rd(|s| s.first_row);
        let mut n = self.rd(|s| s.row_limit);
        let new_first;
        if no_limit(n) && self.rd(|s| s.flags) & grid_flag::ROW_LIMIT != 0 {
            let v = delta.wrapping_add(old);
            if v < 0 {
                self.upd(|s| s.first_row = 0);
                new_first = 0;
            } else {
                self.upd(|s| s.first_row = v);
                new_first = v;
            }
        } else {
            if self.rd(|s| s.flags) & grid_flag::ROW_LIMIT == 0 {
                let mut used = Rect::new(0, 0, 0, 0);
                this.get_cell_used_range(&mut used);
                n = used.bottom.wrapping_add(1);
            }
            new_first = self.fit_first(this, true, delta, n);
        }
        if old == new_first {
            return true;
        }
        self.invalidate(this);
        self.upd(|s| s.needs_recalc = true);
        true
    }

    /// As for vertical scrolling, but with columns. The used-range test reads the row-limit bit `0x1_0000`, and the limit test reads the column-limit bit 0x8000.
    pub fn scroll_cells_horizontally(&self, this: &dyn WinGridInterface, delta: i32) -> bool {
        let old = self.rd(|s| s.first_col);
        let mut n = self.rd(|s| s.col_limit);
        let new_first;
        if no_limit(n) && (self.rd(|s| s.flags).trunc::<u16>().cast_signed()) < 0 {
            let v = delta.wrapping_add(old);
            if v < 0 {
                self.upd(|s| s.first_col = 0);
                new_first = 0;
            } else {
                self.upd(|s| s.first_col = v);
                new_first = v;
            }
        } else {
            if self.rd(|s| s.flags) & grid_flag::ROW_LIMIT == 0 {
                let mut used = Rect::new(0, 0, 0, 0);
                this.get_cell_used_range(&mut used);
                n = used.right.wrapping_add(1);
            }
            new_first = self.fit_first(this, false, delta, n);
        }
        if old == new_first {
            return true;
        }
        self.invalidate(this);
        self.upd(|s| s.needs_recalc = true);
        true
    }

    /// The clamp-and-fit loop of `ScrollCellsVertically` / Horizontally
    /// (rows when `rows`): returns the value the original compares with
    /// the old first cell.
    fn fit_first(&self, this: &dyn WinGridInterface, rows: bool, delta: i32, n: i32) -> i32 {
        let get_first = || self.rd(|s| if rows { s.first_row } else { s.first_col });
        let set_first = |v: i32| self.upd(|s| if rows { s.first_row = v } else { s.first_col = v });
        let area = if rows { self.rd(|s| s.cell_area_size).1 } else { self.rd(|s| s.cell_area_size).0 };
        let candidate = get_first().wrapping_add(delta);
        let mut row_idx = if candidate < n { candidate } else { n.wrapping_sub(1) };
        let clamped = if row_idx > 0 { row_idx } else { 0 };
        set_first(clamped);
        if row_idx <= 0 {
            return 0;
        }
        let mut acc = 0i32;
        loop {
            if acc >= area {
                return row_idx;
            }
            acc = 0;
            while row_idx < n {
                let s = if rows {
                    self.get_row_height_internal(this, row_idx)
                } else {
                    self.get_column_width_internal(row_idx)
                };
                acc = s.wrapping_add(acc);
                if acc >= area {
                    break;
                }
                row_idx += 1;
            }
            if acc < area {
                row_idx = get_first() - 1;
                set_first(row_idx);
            } else {
                row_idx = get_first();
            }
            if row_idx < 0 {
                break;
            }
        }
        set_first(0);
        0
    }

    /// Clamps to the last column (limit, or the used range) unless in column-limit mode without a positive limit. Invalidates, without setting the recalculation flag.
    pub fn scroll_to_column(&self, this: &dyn WinGridInterface, mut col: i32) -> bool {
        if self.rd(|s| s.first_col) == col {
            return true;
        }
        let f = self.rd(|s| s.flags);
        let mut n = self.rd(|s| s.col_limit);
        if n > 0 || (f.trunc::<u16>().cast_signed()) >= 0 {
            if (f.trunc::<u16>().cast_signed()) >= 0 {
                let mut used = Rect::new(0, 0, 0, 0);
                this.get_cell_used_range(&mut used);
                n = used.right.wrapping_add(1);
            }
            if n <= col {
                col = n.wrapping_sub(1);
            }
        }
        self.upd(|s| s.first_col = col);
        self.invalidate(this);
        true
    }

    pub fn scroll_to_row(&self, this: &dyn WinGridInterface, mut row: i32) -> bool {
        if self.rd(|s| s.first_row) == row {
            return true;
        }
        let f = self.rd(|s| s.flags);
        let mut n = self.rd(|s| s.row_limit);
        if n > 0 || f & grid_flag::ROW_LIMIT == 0 {
            if f & grid_flag::ROW_LIMIT == 0 {
                let mut used = Rect::new(0, 0, 0, 0);
                this.get_cell_used_range(&mut used);
                n = used.bottom.wrapping_add(1);
            }
            if n <= row {
                row = n.wrapping_sub(1);
            }
        }
        self.upd(|s| s.first_row = row);
        self.invalidate(this);
        true
    }

    pub fn set_first_visible_cell(&self, this: &dyn WinGridInterface, col: i32, row: i32) -> bool {
        if self.rd(|s| s.first_col) == col && self.rd(|s| s.first_row) == row {
            return true;
        }
        self.upd(|s| s.first_col = col);
        self.upd(|s| s.first_row = row);
        self.recalc_and_invalidate(this);
        true
    }

    /// Sets or clears the fixed-column (0x2000) and fixed-row (0x4000) flags. Clearing one resets its limit to -1.
    pub fn enable_fixed_ranges(&self, this: &dyn WinGridInterface, columns: bool, rows: bool) -> bool {
        if columns {
            this.set_grid_flag(grid_flag::FIXED_COLUMNS);
        } else {
            this.clear_grid_flag(grid_flag::FIXED_COLUMNS);
            self.upd(|s| s.col_limit = -1);
        }
        if !rows {
            this.clear_grid_flag(grid_flag::FIXED_ROWS);
            self.upd(|s| s.row_limit = -1);
            return true;
        }
        this.set_grid_flag(grid_flag::FIXED_ROWS);
        true
    }

    // -----------------------------------------------------------------
    // Ranges and bounds
    // -----------------------------------------------------------------

    /// Returns (min used column, first row, max used column, last row) in the rectangle. Returns (0, 0, 0, 0) and false when there are no cells.
    pub fn get_cell_used_range(&self, r: &mut Rect) -> bool {
        let m = self.cells.borrow();
        let mut row = 0;
        let min_col = m.get_min_used_col(&mut row);
        if min_col == i32::MIN {
            *r = Rect::new(0, 0, 0, 0);
            return false;
        }
        r.left = min_col;
        r.top = m.first_last_row().map_or(i32::MIN, |(f, _)| f);
        r.right = m.get_max_used_col(&mut row);
        r.bottom = m.first_last_row().map_or(i32::MIN, |(_, l)| l);
        true
    }

    /// Returns (first column, first row, first column plus visible column count, first row plus visible row count).
    pub fn get_cell_visible_range(&self) -> Rect {
        let (c, r) = (self.rd(|s| s.first_col), self.rd(|s| s.first_row));
        Rect::new(
            c,
            r,
            c.wrapping_add(self.rd(|s| s.visible_cols).trunc_sat::<i32>()),
            r.wrapping_add(self.rd(|s| s.visible_rows).trunc_sat::<i32>()),
        )
    }

    /// Any column is valid when there is no column limit; otherwise valid when `0 <= col < limit`.
    pub fn is_column_within_bounds(&self, col: i32) -> bool {
        let lim = self.rd(|s| s.col_limit);
        if no_limit(lim) {
            return true;
        }
        lim > col && col >= 0
    }

    pub fn is_row_within_bounds(&self, row: i32) -> bool {
        let lim = self.rd(|s| s.row_limit);
        if no_limit(lim) {
            return true;
        }
        lim > row && row >= 0
    }

    // -----------------------------------------------------------------
    // Sizes
    // -----------------------------------------------------------------

    /// Returns the explicit width if set, else the cached width, else the default. The default is cached when the column has a format or cells, and not otherwise.
    pub fn get_column_width_internal(&self, col: i32) -> i32 {
        let e = self.col_formats.borrow().get_cell_ptr(col, 0).map(|e| (e.size, e.cached_size));
        match e {
            Some((size, cached)) => {
                if i32::from(size) != -1 {
                    return i32::from(size);
                }
                if i32::from(cached) != -1 {
                    return i32::from(cached);
                }
            }
            None => {
                if self.cells.borrow().get_row_count_for_col(col) == 0 {
                    return self.rd(|s| s.default_col_width);
                }
            }
        }
        let w = self.rd(|s| s.default_col_width);
        self.set_size_cached_actual_for_column(col, 1, w);
        w
    }

    /// Returns the explicit height if set, else the cached height, else the tallest of the row's cell heights and the base height (cell area height divided by row limit, or the default), which is then cached.
    /// A row with neither a format nor cells uses the default row height without caching.
    pub fn get_row_height_internal(&self, this: &dyn WinGridInterface, row: i32) -> i32 {
        let lim = self.rd(|s| s.row_limit);
        let mut h = if no_limit(lim) {
            self.rd(|s| s.default_row_height)
        } else {
            self.rd(|s| s.cell_area_size).1.wrapping_div(lim)
        };
        let e = self.row_formats.borrow().get_cell_ptr(0, row).map(|e| (e.size, e.cached_size));
        match e {
            Some((size, cached)) => {
                if i32::from(size) != -1 {
                    return i32::from(size);
                }
                if i32::from(cached) != -1 {
                    return i32::from(cached);
                }
            }
            None => {
                if self.cells.borrow().row_len(row) == 0 {
                    return self.rd(|s| s.default_row_height);
                }
            }
        }
        if self.cells.borrow().row_len(row) != 0 {
            let cells = self.cells.borrow().get_cell_range(i32::MIN, i32::MAX, row, row);
            for uc in cells {
                let c = self.calculate_cell_height(this, uc.col, uc.row, uc.value.as_ref());
                if c >= h {
                    h = c;
                }
            }
        }
        self.set_size_cached_actual_for_row(row, 1, h);
        h
    }

    /// Returns the sum of `count` column widths starting at `col`.
    pub fn get_column_width(&self, col: i32, mut count: i32) -> i32 {
        let mut w = 0i32;
        let mut c = col;
        while count > 0 {
            w = w.wrapping_add(self.get_column_width_internal(c));
            count -= 1;
            c = c.wrapping_add(1);
        }
        w
    }

    /// Returns the sum of `count` row heights starting at `row`.
    pub fn get_row_height(&self, this: &dyn WinGridInterface, row: i32, mut count: i32) -> i32 {
        let mut h = 0i32;
        let mut r = row;
        while count > 0 {
            h = h.wrapping_add(self.get_row_height_internal(this, r));
            count -= 1;
            r = r.wrapping_add(1);
        }
        h
    }

    /// A `count` of `INT_MAX` means up to the column limit (or `INT_MAX` minus `col`). With `value` -1, it instead resets the cache of every column format (the whole first row of the column format matrix).
    /// Otherwise sets the cache for `count` columns, creating formats only for a value other than -1.
    pub fn set_size_cached_actual_for_column(&self, col: i32, mut count: i32, value: i32) {
        let lim = self.rd(|s| s.col_limit);
        let last = if no_limit(lim) { i32::MAX } else { lim - 1 };
        if count == i32::MAX {
            count =
                if last == i32::MAX { i32::MAX.wrapping_sub(col) } else { 1i32.wrapping_sub(col).wrapping_add(last) };
            if value == -1 {
                let mut m = self.col_formats.borrow_mut();
                if let Some(it) = m.row_values_mut(0) {
                    for e in it {
                        e.cached_size = -1;
                    }
                }
                return;
            }
        }
        let mut c = col;
        while count != 0 {
            count = count.wrapping_sub(1);
            let mut m = self.col_formats.borrow_mut();
            if m.get_cell_ptr(c, 0).is_none() {
                if value != -1 {
                    m.insert_cell(c, 0, CellFormatExtra::default());
                    if let Some(e) = m.get_cell_ptr_mut(c, 0) {
                        e.cached_size = value.trunc::<i16>();
                    }
                }
            } else if let Some(e) = m.get_cell_ptr_mut(c, 0) {
                e.cached_size = value.trunc::<i16>();
            }
            c = c.wrapping_add(1);
        }
    }

    /// As for columns: the reset walks the row matrix from column 0, covering every row format.
    pub fn set_size_cached_actual_for_row(&self, row: i32, mut count: i32, value: i32) {
        let lim = self.rd(|s| s.row_limit);
        let last = if no_limit(lim) { i32::MAX } else { lim - 1 };
        if count == i32::MAX {
            count =
                if last == i32::MAX { i32::MAX.wrapping_sub(row) } else { 1i32.wrapping_sub(row).wrapping_add(last) };
            if value == -1 {
                let mut m = self.row_formats.borrow_mut();
                for (c, r) in m.col_cells(0) {
                    if let Some(e) = m.get_cell_ptr_mut(c, r) {
                        e.cached_size = -1;
                    }
                }
                return;
            }
        }
        let mut r = row;
        while count != 0 {
            count = count.wrapping_sub(1);
            let mut m = self.row_formats.borrow_mut();
            if m.get_cell_ptr(0, r).is_none() {
                if value != -1 {
                    m.insert_cell(0, r, CellFormatExtra::default());
                    if let Some(e) = m.get_cell_ptr_mut(0, r) {
                        e.cached_size = value.trunc::<i16>();
                    }
                }
            } else if let Some(e) = m.get_cell_ptr_mut(0, r) {
                e.cached_size = value.trunc::<i16>();
            }
            r = r.wrapping_add(1);
        }
    }

    /// Widths of zero or less store 0. The explicit width is stored as a u16 and sign-extended when read.
    pub fn set_column_width(&self, col: i32, count: i32, width: i32) -> bool {
        if count <= 0 {
            return true;
        }
        let v = if width <= 0 { 0u16 } else { width.trunc::<u16>() };
        let end = count.wrapping_add(col);
        let mut c = col;
        let mut m = self.col_formats.borrow_mut();
        loop {
            if let Some(e) = m.get_cell_ptr_mut(c, 0) {
                e.size = v.cast_signed();
            } else {
                let e = CellFormatExtra { cached_size: -1, size: v.cast_signed(), ..Default::default() };
                m.insert_cell(c, 0, e);
            }
            c = c.wrapping_add(1);
            if c >= end {
                break;
            }
        }
        true
    }

    pub fn set_row_height(&self, row: i32, count: i32, height: i32) -> bool {
        if count <= 0 {
            return true;
        }
        let v = if height <= 0 { 0u16 } else { height.trunc::<u16>() };
        let end = count.wrapping_add(row);
        let mut r = row;
        let mut m = self.row_formats.borrow_mut();
        loop {
            if let Some(e) = m.get_cell_ptr_mut(0, r) {
                e.size = v.cast_signed();
            } else {
                let e = CellFormatExtra { cached_size: -1, size: v.cast_signed(), ..Default::default() };
                m.insert_cell(0, r, e);
            }
            r = r.wrapping_add(1);
            if r >= end {
                break;
            }
        }
        true
    }

    /// Sets the horizontal alignment byte of `count` column formats, starting at `col`.
    pub fn set_default_text_alignment_by_columns(&self, col: i32, count: i32, align: i32) -> bool {
        if count <= 0 {
            return true;
        }
        let end = count.wrapping_add(col);
        let mut c = col;
        let mut m = self.col_formats.borrow_mut();
        loop {
            if let Some(e) = m.get_cell_ptr_mut(c, 0) {
                e.format.h_align = align.trunc::<u8>();
            } else {
                let mut e = CellFormatExtra::default();
                e.format.h_align = align.trunc::<u8>();
                m.insert_cell(c, 0, e);
            }
            c = c.wrapping_add(1);
            if c >= end {
                break;
            }
        }
        true
    }

    pub fn set_default_text_alignment_by_rows(&self, row: i32, count: i32, align: i32) -> bool {
        if count <= 0 {
            return true;
        }
        let end = count.wrapping_add(row);
        let mut r = row;
        let mut m = self.row_formats.borrow_mut();
        loop {
            if let Some(e) = m.get_cell_ptr_mut(0, r) {
                e.format.h_align = align.trunc::<u8>();
            } else {
                let mut e = CellFormatExtra::default();
                e.format.h_align = align.trunc::<u8>();
                m.insert_cell(0, r, e);
            }
            r = r.wrapping_add(1);
            if r >= end {
                break;
            }
        }
        true
    }

    // -----------------------------------------------------------------
    // Headers
    // -----------------------------------------------------------------

    /// Returns a column's cell rect moved up into the top gutter, or the whole header band when col is -1. The rect is `col_header_height` high.
    pub fn column_header_area(&self, this: &dyn WinGridInterface, col: i32) -> Option<Rect> {
        if self.rd(|s| s.flags) & grid_flag::COLUMN_HEADERS == 0 {
            return None;
        }
        let mut r;
        let g = self.rd(|s| s.gutters);
        if col == -1 {
            let w = this.get_w();
            let h = this.get_h();
            r = Rect::new(g[0], g[1], w - g[2], h);
        } else {
            r = this.get_cell_rect(col, 0);
            r.top = g[1];
        }
        r.bottom = self.rd(|s| s.col_header_height) + r.top;
        Some(r)
    }

    /// Returns a row's cell rect moved into the left gutter, `row_header_width` wide. The whole band (row -1) is `col_header_height` wide, since the column header height is added there.
    pub fn row_header_area(&self, this: &dyn WinGridInterface, row: i32) -> Option<Rect> {
        if self.rd(|s| s.flags) & grid_flag::ROW_HEADERS == 0 {
            return None;
        }
        let mut r;
        let g = self.rd(|s| s.gutters);
        if row == -1 {
            let w = this.get_w();
            let h = this.get_h();
            r = Rect::new(g[0], g[1], w, h);
            r.right = g[0] + self.rd(|s| s.col_header_height);
            r.bottom = h - g[3];
        } else {
            r = this.get_cell_rect(0, row);
            r.left = g[0];
            r.right = g[0] + self.rd(|s| s.row_header_width);
        }
        Some(r)
    }

    /// Sets or clears the column and row header flags (bits 8 and 0x10) from `columns` and `rows`. Always returns false.
    pub fn enable_headers(&self, this: &dyn WinGridInterface, columns: bool, rows: bool) -> bool {
        if columns {
            this.set_grid_flag(grid_flag::COLUMN_HEADERS);
        } else {
            this.clear_grid_flag(grid_flag::COLUMN_HEADERS);
        }
        if rows {
            this.set_grid_flag(grid_flag::ROW_HEADERS);
        } else {
            this.clear_grid_flag(grid_flag::ROW_HEADERS);
        }
        false
    }

    /// Sets the column header height and the row header width.
    pub fn set_header_sizes(&self, this: &dyn WinGridInterface, height: i32, width: i32) -> bool {
        self.upd(|s| s.col_header_height = height);
        self.upd(|s| s.row_header_width = width);
        self.recalc_and_invalidate(this);
        true
    }

    /// Stores a copy of the format and takes an extra reference on its font.
    pub fn set_heading_format(&self, this: &dyn WinGridInterface, f: &CellFormat) -> bool {
        *self.heading_format.borrow_mut() = f.clone();
        self.recalc_and_invalidate(this);
        true
    }

    // -----------------------------------------------------------------
    // Scrollbars
    // -----------------------------------------------------------------

    /// Decides whether scrollbars must be added or removed. The vertical scrollbar is needed when the rows (the row limit in row-limit mode, otherwise the used range) exceed the visible rows. In row-limit mode without a limit it is always added. The horizontal test reads the row limit and the row-limit bit for its mode checks, and the column limit or used columns for the count. Then updates the scrollbar values and positions.
    pub fn test_for_possible_scroll_bar_addition_or_removal(&self, this: &dyn WinGridInterface) -> bool {
        let f = self.rd(|s| s.flags);
        if f & grid_flag::VERTICAL_SCROLLBAR != 0 {
            let lim = self.rd(|s| s.row_limit);
            let n: Option<i32> = if no_limit(lim) {
                if f & grid_flag::ROW_LIMIT != 0 {
                    if self.vscroll.borrow().is_none() {
                        self.add_scroll_bar(this, true, false);
                    }
                    None
                } else {
                    let mut used = Rect::new(0, 0, 0, 0);
                    this.get_cell_used_range(&mut used);
                    Some(used.bottom.wrapping_add(1))
                }
            } else if f & grid_flag::ROW_LIMIT != 0 {
                Some(lim)
            } else {
                let mut used = Rect::new(0, 0, 0, 0);
                this.get_cell_used_range(&mut used);
                Some(used.bottom.wrapping_add(1))
            };
            if let Some(n) = n {
                if n.to_f32_lossy() > self.rd(|s| s.visible_rows) {
                    if self.vscroll.borrow().is_none() {
                        self.add_scroll_bar(this, true, false);
                    }
                } else if self.vscroll.borrow().is_some() {
                    self.remove_scroll_bar(this, true, false);
                }
            }
        }
        let f = self.rd(|s| s.flags);
        if f & grid_flag::HORIZONTAL_SCROLLBAR != 0 {
            let lim = self.rd(|s| s.row_limit);
            let n: Option<i32> = if no_limit(lim) {
                if f & grid_flag::ROW_LIMIT != 0 {
                    if self.hscroll.borrow().is_none() {
                        self.add_scroll_bar(this, false, true);
                    }
                    None
                } else {
                    let mut used = Rect::new(0, 0, 0, 0);
                    this.get_cell_used_range(&mut used);
                    Some(used.right.wrapping_add(1))
                }
            } else if f & grid_flag::ROW_LIMIT != 0 {
                Some(self.rd(|s| s.col_limit))
            } else {
                let mut used = Rect::new(0, 0, 0, 0);
                this.get_cell_used_range(&mut used);
                Some(used.right.wrapping_add(1))
            };
            if let Some(n) = n {
                if n.to_f32_lossy() > self.rd(|s| s.visible_cols) {
                    if self.hscroll.borrow().is_none() {
                        self.add_scroll_bar(this, false, true);
                    }
                } else if self.hscroll.borrow().is_some() {
                    self.remove_scroll_bar(this, false, true);
                }
            }
        }
        if self.vscroll.borrow().is_none() && self.hscroll.borrow().is_none() {
            return true;
        }
        self.set_scroll_bar_values(this);
        self.set_scroll_bar_positions(this);
        true
    }

    /// Creates the vertical and/or horizontal scrollbar through the window manager, with range 0..100 and initial value 0. If creation fails the flag is cleared. Otherwise the image is set up and the scrollbar becomes a child without taking focus. Flags a recalculation when either part ran.
    pub fn add_scroll_bar(&self, this: &dyn WinGridInterface, vertical: bool, horizontal: bool) -> bool {
        let mut changed = false;
        if vertical && self.rd(|s| s.flags) & grid_flag::VERTICAL_SCROLLBAR != 0 && self.vscroll.borrow().is_none() {
            let sb = services::wcm().and_then(|w| w.create_scrollbar(super::ID_VERTICAL_SCROLLBAR, 2, 0, 100, 0));
            *self.vscroll.borrow_mut() = sb.clone();
            match sb {
                None => this.clear_grid_flag(grid_flag::VERTICAL_SCROLLBAR),
                Some(sb) => {
                    let image = self.vscroll_image.borrow().clone();
                    if let Some(img) = image {
                        let r = self.rd(|s| s.vscroll_image_rect);
                        let rect = if r.right > r.left && r.bottom > r.top { r } else { img.get_buffer_area() };
                        if let Some(s) = as_scrollbar(&*sb) {
                            s.image_setup(&rect, Some(img.clone()), 0);
                        }
                    }
                    let focus = data::get_focus(this);
                    this.child_add(&sb);
                    data::set_focus_to(this, focus.as_ref());
                }
            }
            changed = true;
        }
        if horizontal && self.rd(|s| s.flags) & grid_flag::HORIZONTAL_SCROLLBAR != 0 && self.hscroll.borrow().is_none()
        {
            let sb = services::wcm().and_then(|w| w.create_scrollbar(super::ID_HORIZONTAL_SCROLLBAR, 1, 0, 100, 0));
            *self.hscroll.borrow_mut() = sb.clone();
            match sb {
                None => this.clear_grid_flag(grid_flag::HORIZONTAL_SCROLLBAR),
                Some(sb) => {
                    let image = self.hscroll_image.borrow().clone();
                    if let Some(img) = image {
                        let r = self.rd(|s| s.hscroll_image_rect);
                        let rect = if r.right > r.left && r.bottom > r.top { r } else { img.get_buffer_area() };
                        if let Some(s) = as_scrollbar(&*sb) {
                            s.image_setup(&rect, Some(img.clone()), 0);
                        }
                    }
                    let focus = data::get_focus(this);
                    this.child_add(&sb);
                    data::set_focus_to(this, focus.as_ref());
                }
            }
            changed = true;
        }
        if changed {
            self.upd(|s| s.needs_recalc = true);
        }
        true
    }

    /// Removes the vertical and/or horizontal scrollbar from the children and releases it. Flags a recalculation when one was removed.
    pub fn remove_scroll_bar(&self, this: &dyn WinGridInterface, vertical: bool, horizontal: bool) -> bool {
        let mut removed = false;
        if vertical {
            let sb = self.vscroll.borrow().clone();
            if let Some(sb) = sb {
                this.child_delete(&sb);
                *self.vscroll.borrow_mut() = None;
                removed = true;
            }
        }
        if horizontal {
            let sb = self.hscroll.borrow().clone();
            if let Some(sb) = sb {
                this.child_delete(&sb);
                *self.hscroll.borrow_mut() = None;
                removed = true;
            }
        }
        if removed {
            self.upd(|s| s.needs_recalc = true);
        }
        true
    }

    /// Sets the range, line and page counts, and value of each scrollbar from the row and column counts and the visible counts.
    pub fn set_scroll_bar_values(&self, this: &dyn WinGridInterface) -> bool {
        let mut used = Rect::new(-1, -1, -1, -1);
        let vs = self.vscroll.borrow().clone();
        if let Some(sbw) = vs {
            let vr = self.rd(|s| s.visible_rows);
            if vr > 0.0
                && let Some(sb) = as_scrollbar(&*sbw)
            {
                let mut n = self.rd(|s| s.row_limit);
                if no_limit(n) && self.rd(|s| s.flags) & grid_flag::ROW_LIMIT != 0 {
                    sb.set_min_max(0, vr.trunc_sat::<i32>());
                    sb.set_line_and_page_count(i32::MAX as u32, i32::MAX as u32);
                } else {
                    if self.rd(|s| s.flags) & grid_flag::ROW_LIMIT == 0 {
                        this.get_cell_used_range(&mut used);
                        n = used.bottom.wrapping_add(1);
                    }
                    let vr = self.rd(|s| s.visible_rows);
                    let mut mx = n.wrapping_sub(vr.trunc_sat::<i32>());
                    if mx < 0 {
                        mx = 0;
                    }
                    sb.set_min_max(0, mx);
                    let page =
                        ((n.to_f32_lossy() / self.rd(|s| s.visible_rows) + 1.0).trunc_sat::<i64>()).trunc::<u32>();
                    sb.set_line_and_page_count(mx.cast_unsigned(), page);
                }
                sb.set_value(self.rd(|s| s.first_row));
            }
        }
        let hs = self.hscroll.borrow().clone();
        let Some(sbw) = hs else { return true };
        let vc = self.rd(|s| s.visible_cols);
        if vc == 0.0 {
            return true;
        }
        let Some(sb) = as_scrollbar(&*sbw) else { return true };
        let mut n = self.rd(|s| s.col_limit);
        if no_limit(n) && (self.rd(|s| s.flags).trunc::<u16>().cast_signed()) < 0 {
            sb.set_min_max(0, vc.trunc_sat::<i32>());
            sb.set_line_and_page_count(i32::MAX as u32, i32::MAX as u32);
        } else {
            if (self.rd(|s| s.flags).trunc::<u16>().cast_signed()) >= 0 {
                if used.left == -1 {
                    this.get_cell_used_range(&mut used);
                }
                n = used.right.wrapping_add(1);
            }
            let vc = self.rd(|s| s.visible_cols);
            let mut mx = n.wrapping_sub(vc.trunc_sat::<i32>());
            if mx < 0 {
                mx = 0;
            }
            sb.set_min_max(0, mx);
            let page = ((n.to_f32_lossy() / self.rd(|s| s.visible_cols) + 1.0).trunc_sat::<i64>()).trunc::<u32>();
            sb.set_line_and_page_count(mx.cast_unsigned(), page);
        }
        sb.set_value(self.rd(|s| s.first_col));
        true
    }

    /// Places the vertical bar along the right edge below the column headers, and the horizontal bar along the bottom, right of the row headers. Each stops short of the other.
    pub fn set_scroll_bar_positions(&self, this: &dyn WinGridInterface) -> bool {
        let vs = self.vscroll.borrow().clone();
        if let Some(sb) = vs.as_ref() {
            let w = this.get_w();
            let sbw = sb.get_w();
            let right = this.get_w();
            let mut bottom = this.get_h();
            let f = self.rd(|s| s.flags);
            let top = if f & grid_flag::COLUMN_HEADERS == 0 {
                0
            } else {
                ((f >> 9) & 1).cast_signed() + self.rd(|s| s.col_header_height) + self.rd(|s| s.gutters)[1]
            };
            let left = w - sbw;
            let hs = self.hscroll.borrow().clone();
            if let Some(h) = hs {
                bottom -= h.get_h();
            }
            sb.set_area(left, top, right, bottom);
        }
        let hs = self.hscroll.borrow().clone();
        let Some(sb) = hs else { return true };
        let h = this.get_h();
        let sbh = sb.get_h();
        let mut right = this.get_w();
        let bottom = this.get_h();
        let f = self.rd(|s| s.flags);
        let left = if f & grid_flag::ROW_HEADERS == 0 {
            0
        } else {
            self.rd(|s| s.gutters)[0] + 1 + ((f >> 9) & 1).cast_signed() + self.rd(|s| s.row_header_width)
        };
        let top = h - sbh;
        let vs = self.vscroll.borrow().clone();
        if let Some(v) = vs {
            right -= v.get_w();
        }
        sb.set_area(left, top, right, bottom);
        true
    }

    /// The rect argument is ignored. When a scrollbar exists, its image is set up with the stored rect, which is never written, so the image's buffer area is used.
    pub fn set_scroll_bar_image(&self, vertical: bool, image: Option<Rc<dyn BufferInterface>>, _rect: &Rect) -> bool {
        let (slot, sb, rect) = if vertical {
            (&self.vscroll_image, self.vscroll.borrow().clone(), self.rd(|s| s.vscroll_image_rect))
        } else {
            (&self.hscroll_image, self.hscroll.borrow().clone(), self.rd(|s| s.hscroll_image_rect))
        };
        *slot.borrow_mut() = image.clone();
        let Some(img) = image else { return true };
        let Some(sbw) = sb else { return true };
        let r = if rect.right > rect.left && rect.bottom > rect.top { rect } else { img.get_buffer_area() };
        if let Some(s) = as_scrollbar(&*sbw) {
            s.image_setup(&r, Some(img), 0);
        }
        true
    }

    // -----------------------------------------------------------------
    // Visibility and geometry
    // -----------------------------------------------------------------

    /// Returns true when `first <= c < first + visible`, computed in floating point.
    pub fn is_cell_visible(&self, col: i32, row: i32) -> bool {
        let (fc, fr) = (self.rd(|s| s.first_col), self.rd(|s| s.first_row));
        if fc > col {
            return false;
        }
        if !(fc.to_f32_lossy() + self.rd(|s| s.visible_cols) > col.to_f32_lossy()) || fr > row {
            return false;
        }
        fr.to_f32_lossy() + self.rd(|s| s.visible_rows) > row.to_f32_lossy()
    }

    /// Recalculates if needed, then scrolls vertically, then horizontally if the cell is still hidden. The visibility check and the scrolls are overridable.
    pub fn make_cell_visible(&self, this: &dyn WinGridInterface, col: i32, row: i32) -> bool {
        if self.rd(|s| s.needs_recalc) {
            self.recalculate_all(this);
        }
        if this.is_cell_visible(col, row) {
            return true;
        }
        this.scroll_cells_vertically(row.wrapping_sub(self.rd(|s| s.first_row)));
        if this.is_cell_visible(col, row) {
            return true;
        }
        this.scroll_cells_horizontally(col.wrapping_sub(self.rd(|s| s.first_col)));
        true
    }

    /// Computes the cell's offset from column and row 0, using the overridable `GetColumnWidth` and `GetRowHeight`, minus the first visible cell's offset. The result is positioned within the cell area (`GetCellArea`).
    pub fn get_cell_rect(&self, this: &dyn WinGridInterface, col: i32, row: i32) -> Rect {
        let l = this.get_column_width(0, col);
        let r = self.get_column_width_internal(col).wrapping_add(l);
        let fc = self.rd(|s| s.first_col);
        let dx = if fc == 0 { 0 } else { this.get_column_width(0, fc).wrapping_neg() };
        let t = this.get_row_height(0, row);
        let b = self.get_row_height_internal(this, row).wrapping_add(t);
        let fr = self.rd(|s| s.first_row);
        let dy = if fr == 0 { 0 } else { this.get_row_height(0, fr).wrapping_neg() };
        let ca = this.get_cell_area();
        Rect::new(ca.left + l + dx, ca.top + t + dy, ca.left + r + dx, ca.top + b + dy)
    }

    /// Hit-tests a point. Outside the grid area the result is OUTSIDE. In the cell area it is CELL. Otherwise, and only with both headers on, the column band (`top gutter <= y < header height`) is `COLUMN_HEADER`, the row band (`left gutter <= x < row header width`) is `ROW_HEADER`, and both together give CORNER. For CELL and the headers, the column or row under the point is searched among the visible ones (ceil of the visible counts) using `GetCellRect`. A header's other coordinate is 0.
    pub fn do_cursor_hit_test(
        &self,
        this: &dyn WinGridInterface,
        x: i32,
        y: i32,
        result: &mut i32,
        coords: &mut CellCoordinates,
    ) -> bool {
        *result = hit::NONE;
        *coords = CellCoordinates::new(0, 0);
        let ga = this.get_grid_area();
        if ga.left > x || ga.top > y || ga.right < x || ga.bottom < y {
            *result = hit::OUTSIDE;
            return true;
        }
        let ca = this.get_cell_area();
        if ca.left <= x && ca.top <= y && ca.right >= x && ca.bottom >= y {
            *result = hit::CELL;
        } else if self.rd(|s| s.flags) & (grid_flag::COLUMN_HEADERS | grid_flag::ROW_HEADERS) == 0x18 {
            let g = self.rd(|s| s.gutters);
            let in_col_band = if g[1] > y { false } else { self.rd(|s| s.col_header_height) > y };
            let in_row_band = if g[0] > x { false } else { self.rd(|s| s.row_header_width) > x };
            if !in_row_band && in_col_band {
                *result = hit::COLUMN_HEADER;
            } else if in_col_band || !in_row_band {
                if in_col_band && in_row_band {
                    *result = hit::CORNER;
                }
            } else {
                *result = hit::ROW_HEADER;
            }
        }
        let res = *result;
        if !hit::has_coordinates(res) {
            return res != hit::NONE;
        }
        let n = self.rd(|s| s.visible_cols).ceil().trunc_sat::<i32>();
        if n > 0 {
            let first = self.rd(|s| s.first_col);
            let end = n.wrapping_add(first);
            let mut c = first;
            loop {
                let r = this.get_cell_rect(c, 0);
                if r.right > x {
                    coords.col = c;
                    break;
                }
                c += 1;
                if c >= end {
                    break;
                }
            }
        }
        let n = self.rd(|s| s.visible_rows).ceil().trunc_sat::<i32>();
        if n > 0 {
            let first = self.rd(|s| s.first_row);
            let end = n.wrapping_add(first);
            let mut r = first;
            loop {
                let rc = this.get_cell_rect(0, r);
                if rc.bottom > y {
                    coords.row = r;
                    break;
                }
                r += 1;
                if r >= end {
                    break;
                }
            }
        }
        match *result {
            hit::COLUMN_HEADER => coords.row = 0,
            hit::ROW_HEADER => coords.col = 0,
            _ => {}
        }
        *result != hit::NONE
    }

    // -----------------------------------------------------------------
    // Sounds
    // -----------------------------------------------------------------

    /// Sets the sound ID for `idx`, which must be at most 2 (checked as a signed value). Negative indices are ignored.
    pub fn set_sound_id(&self, idx: i32, id: u32) -> bool {
        if idx <= 2 {
            if idx >= 0 {
                let mut s = self.rd(|s| s.sound_ids);
                s[idx.wrap::<usize>()] = id;
                {
                    let v = s;
                    self.upd(|s| s.sound_ids = v);
                };
            }
            return true;
        }
        false
    }

    /// Plays the sound at `idx` by creating a sound event (type 5, tag 1532115876) with the stored ID and dispatching it. Indices outside 0..2 play nothing.
    pub fn play_sound(&self, idx: i32) -> bool {
        let ids = self.rd(|s| s.sound_ids);
        let id = if (0..3).contains(&idx) { ids[idx.wrap::<usize>()] } else { 0 };
        if id == 0 {
            return false;
        }
        let Some(ss) = services::ss() else { return false };
        match ss.event_create(super::SND_EVENT_CLASS_GRID, services::IID_SND_EVENT, id, 0, 0, 0) {
            Some(ev) => ss.do_event(&ev),
            None => false,
        }
    }
}
