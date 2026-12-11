//! Spreadsheet-like control. A sparse matrix of cells (text, bitmaps, child windows, per-cell formats and extra data), per-column and per-row formats, widths and heights, column and row headings, a cell selection with rules, sorting, optional scrollbars, keyboard and mouse handling with notifications to the notification target, a drop-down mode, and a painter with grid lines, owner-draw hooks and outlines.
//! The grid's primary base is the grid interface, with the base window embedded alongside it. A game-side class derives from it (the popup string-list menu). Its data is [`WinGridData`], and the behaviour lives on that struct, taking `this: &dyn WinGridInterface` (the most derived object) wherever a virtual call is needed.
//! [`WinGridInterface`] mirrors the grid interface method by method, plus two extra virtuals (`GetMatrixData` and `PlaySoundA`), and is a sub-trait of [`WinInterface`]. The interface methods shared with the base window (Init, Shutdown, `SetArea`, `OnCharacter` through `SetFlag`) are the [`WinInterface`] methods, which the grid overrides. [`WinGrid`] is the concrete class (class ID -626607681). A derived class embeds `Window` and `WinGridData`, uses [`grid_igzwin_overrides!`] inside its `impl WinInterface`, implements `WinGridInterface` and registers itself with [`register_grid_class`].
//! Calls written as plain method calls on `this` are virtual (for example, `PlaceCellWindow` calls `GetCellVisibleRange` and `GetCellRect` virtually), so they are trait calls here. The non-virtual members (`RecalculateAll`, the size helpers, `DrawCell`, `MakeRoom`, and so on) are methods of the data.
//! Notifications go to the notification target with `SendMsg` as raw messages (`{type, this, param, 0}`), see [`notify`]. Pointer parameters travel in the message's `obj` (`Rc<RefCell<T>>`) with the parameter word 0, and the grid reads the same fields back.

mod cells;
mod data;
mod input;
mod layout;
pub mod matrix;
mod paint;
pub mod script;
mod selection;
pub mod types;

use std::cell::RefCell;
use std::rc::Rc;

use framework::math::Rect;

use crate::com::{self, WinObject};
use crate::draw::{BufferInterface, FontInterface};
use crate::ids;
use crate::message::Message;
use crate::rz::MessageTarget;
use crate::win::{self, WinInterface, WinRef, Window};

pub use data::{HitInfo, Timer, WinGridData, WindowCell};
use framework::cast::*;
pub use matrix::{SparseMatrix, UserCell};
pub use script::interpret_properties;
pub use types::*;

// ---------------------------------------------------------------------------
// Identifiers and constants
// ---------------------------------------------------------------------------

/// WinCOMDirector ctor: AddCls(-626607681, `CreateWinGrid`).
pub const CLSID_GZWIN_GRID: u32 = ids::CLSID_GZWIN_GRID;
/// Queries for the grid interface ID (-626607682) return `this`, since the interface is the primary base. Every other ID is delegated to the base window.
pub const IID_IGZWINGRID: u32 = ids::IID_IGZWINGRID;
/// Creates a new grid object with default flags 105471 when the window director builds grids.
pub const DEFAULT_FLAGS: u32 = 105471;

/// The grid flag word.
/// Names follow what the code does with each bit.
pub mod grid_flag {
    /// `OnSetFocus` / `OnKillFocus` invalidate the window.
    pub const INVALIDATE_ON_FOCUS: u32 = 0x1;
    /// A horizontal scrollbar may be added (`TestForPossibleScrollBar`…, `AddScrollBar`).
    pub const HORIZONTAL_SCROLLBAR: u32 = 0x2;
    /// A vertical scrollbar may be added.
    pub const VERTICAL_SCROLLBAR: u32 = 0x4;
    /// Column headings (top band; `EnableHeaders`' first argument).
    pub const COLUMN_HEADERS: u32 = 0x8;
    /// Row headings (left band; `EnableHeaders`' second argument).
    pub const ROW_HEADERS: u32 = 0x10;
    /// Vertical grid lines (colour).
    pub const VERTICAL_LINES: u32 = 0x20;
    /// Horizontal grid lines (colour).
    pub const HORIZONTAL_LINES: u32 = 0x40;
    /// Toggled by the Insert key (`OnKeyDown`); nothing reads it.
    pub const INSERT_MODE: u32 = 0x80;
    /// Fill the window with the fill colour / background bitmap (`Paint`);
    /// `SetFillColor` invalidates.
    pub const FILL_BACKGROUND: u32 = 0x100;
    /// Outline the window (`SetOutlineUse`); adds 1 to the scrollbar offsets.
    pub const OUTLINE_WINDOW: u32 = 0x200;
    /// Outline the cell area.
    pub const OUTLINE_CELLS: u32 = 0x400;
    /// `SetDefaultTextWrapping` / `GetDefaultTextWrapping`; `CalculateCellHeight`
    /// counts one line when it (or 0x20000) is set.
    pub const TEXT_WRAPPING: u32 = 0x800;
    /// Not read by the grid (part of the default 0x19BFF).
    pub const FLAG_0X1000: u32 = 0x1000;
    /// EnableFixedRanges(columns).
    pub const FIXED_COLUMNS: u32 = 0x2000;
    /// EnableFixedRanges(rows).
    pub const FIXED_ROWS: u32 = 0x4000;
    /// The column count is the column limit, not the used range.
    pub const COLUMN_LIMIT: u32 = 0x8000;
    /// The row count is the row limit, not the used range.
    pub const ROW_LIMIT: u32 = 0x1_0000;
    /// Cell backgrounds in a pass of their own; text runs to the cell
    /// area's right edge (`Paint`, `DrawCell`, `CalculateCellHeight`).
    pub const SEPARATE_BACKGROUNDS: u32 = 0x20000;
    /// Drop-down mode (MakeDropDown): the grid keeps the mouse captured.
    pub const DROP_DOWN: u32 = 0x40000;
    /// No selected background; `DrawCell` fills behind each text line instead.
    pub const LINE_BACKGROUNDS: u32 = 0x80000;
    /// Empty headings read "Column #%d" / "Row #%d" (`Paint`).
    pub const DEFAULT_HEADINGS: u32 = 0x10_0000;
}

/// The notifications the grid sends to its notification target
/// as a message: `{type, p1 = the grid (its handle), p2, p3 = 0}`.
pub mod notify {
    /// `OnKeyDown`, every key while enabled (-1709878571, 0x9A1552D5):
    /// p2 = the key.
    // const initialiser: `as` is the only conversion available in a const context
    #[allow(clippy::cast_sign_loss)]
    pub const KEY_DOWN: u32 = -1709878571i32 as u32;
    /// Selection change (`DoArrowKey`, `OnMouseDownL`; -1709878574,
    /// 0x9A1552D2): `obj` = `Rc<RefCell<CellCoordinates>>` (`DoArrowKey`
    /// reads it back before selecting).
    // const initialiser: `as` is the only conversion available in a const context
    #[allow(clippy::cast_sign_loss)]
    pub const SELECTION: u32 = -1709878574i32 as u32;
    /// Click (on mouse down and mouse up in drop-down mode; -1709878573,
    /// 0x9A1552D3): `obj` = `Rc<RefCell<HitInfo>>`, the grid's last-click
    /// record, written back after the send.
    // const initialiser: `as` is the only conversion available in a const context
    #[allow(clippy::cast_sign_loss)]
    pub const CLICK: u32 = -1709878573i32 as u32;
    /// Double click on the last clicked cell (-1709878572, 0x9A1552D4):
    /// `obj` as CLICK.
    // const initialiser: `as` is the only conversion available in a const context
    #[allow(clippy::cast_sign_loss)]
    pub const DOUBLE_CLICK: u32 = -1709878572i32 as u32;
    /// Mouse down outside the window in drop-down mode (-1709878569,
    /// 0x9A1552D7): p2 = p3 = 0.
    // const initialiser: `as` is the only conversion available in a const context
    #[allow(clippy::cast_sign_loss)]
    pub const DROP_DOWN_OUTSIDE: u32 = -1709878569i32 as u32;
    /// The hovered part changed (`OnMouseMove`; -1709878570, 0x9A1552D6):
    /// `obj` = `Rc<RefCell<HitInfo>>` (a local).
    // const initialiser: `as` is the only conversion available in a const context
    #[allow(clippy::cast_sign_loss)]
    pub const HOVER: u32 = -1709878570i32 as u32;
}

/// The command a scrollbar child sends (`DoMessage`: type 3, p1 2289111971 =
/// 0x887113A3, p2 = the scrollbar's ID).
pub const CMD_SCROLLBAR: u32 = 2289111971;
/// `AddScrollBar`: CreateScrollbar(444351761 (0x1A7C4511), orientation 2, 0, 100, 0).
pub const ID_VERTICAL_SCROLLBAR: u32 = 444351761;
/// `AddScrollBar`: CreateScrollbar(444351760 (0x1A7C4510), orientation 1, 0, 100, 0).
pub const ID_HORIZONTAL_SCROLLBAR: u32 = 444351760;
/// `SetDefaultFormatting` / `InterpretPropertiesWinGrid`: WCM SystemFont(1754676300).
pub const SYS_FONT_DEFAULT: i32 = 1754676300;
/// `PlaySoundA`: `SS()->EventCreate(5`, 1532115876, …) (the button uses class 1).
pub const SND_EVENT_CLASS_GRID: u32 = 5;
/// `OnMouseDownL`: a second click within 499 ms is a double click
/// (`GetElapsedTime() <= 499`).
pub const DOUBLE_CLICK_MS: u32 = 499;

/// The comparator `SortColumn` / `SortRow` take
/// (`int (*)(const CellData*, const CellData*)`). The original indexes the
/// collected cells with the cells' row (column) numbers; an index outside
/// the collected cells reads beyond the vector there and is `None` here.
pub type SortFunction = fn(Option<&CellData>, Option<&CellData>) -> i32;

// ---------------------------------------------------------------------------
// Bridges to classes ported elsewhere
// ---------------------------------------------------------------------------

/// WinScrollbarInterface (IID 1630689837), the slots the grid calls on the
/// scrollbars it creates with `CreateScrollbar` (the WinScrollbarInterface group
/// of WinScrollbar; WinScrollbar is ported by another agent). The
/// scrollbar module registers its class with [`register_scrollbar_class`].
pub trait GridScrollbar {
    /// Sets the value (an int).
    fn set_value(&self, v: i32) -> bool;
    /// Gets the value without changing it.
    fn get_value(&self) -> i32;
    /// Sets the minimum and maximum (two ints).
    fn set_min_max(&self, min: i32, max: i32) -> bool;
    /// Sets the line and page count (two unsigned values).
    fn set_line_and_page_count(&self, line: u32, page: u32) -> bool;
    /// Sets up the image from a rectangle, an optional buffer and an int of flags.
    fn image_setup(&self, rect: &Rect, image: Option<Rc<dyn BufferInterface>>, flags: i32) -> bool;
}

/// The IID of WinScrollbarInterface.
pub const IID_IGZWINSCROLLBAR: u32 = ids::IID_IGZWINSCROLLBAR;

/// WinTextEditInterface (IID 588913751), the slots the grid calls on a text
/// edit cell window (the WinTextEditInterface group of WinTextEdit, ported by
/// another agent; it registers with [`register_text_edit_class`]).
pub trait GridTextEdit {
    /// Gets the text, as a string.
    fn get_text(&self) -> String;
    /// Sets the text (a byte string, a length and a bool).
    fn set_text(&self, text: &[u8], len: u32, notify: bool) -> bool;
}

/// The IID of WinTextEditInterface.
pub const IID_IGZWINTEXTEDIT: u32 = ids::IID_IGZWINTEXTEDIT;
/// `SetCellTextValue`: `new WinTextEdit(4607)`, the same object the
/// director's `CreateWinTextEdit` makes for CLSID 588913752.
pub const CLSID_GZWIN_TEXT_EDIT: u32 = ids::CLSID_GZWIN_TEXT_EDIT;

/// The current language, from `GetCurrentLanguage()` on the language manager,
/// which Init stores for later use.
pub type LanguageSource = Rc<dyn Fn() -> u32>;

thread_local! {
    static LANGUAGE: RefCell<Option<LanguageSource>> = const { RefCell::new(None) };
}

/// Installs `LM()` for Init (None: Init stores 1, as without the service).
pub fn set_language_source(f: Option<LanguageSource>) {
    let old = LANGUAGE.try_with(|l| std::mem::replace(&mut *l.borrow_mut(), f)).ok();
    drop(old);
}

pub(crate) fn current_language() -> Option<u32> {
    let f = LANGUAGE.try_with(|l| l.borrow().clone()).ok().flatten()?;
    Some(f())
}

/// The scrollbar operations the grid uses, when the window is a scrollbar
/// ([`WinInterface::grid_scrollbar_face`]).
pub fn as_scrollbar(w: &dyn WinInterface) -> Option<&dyn GridScrollbar> {
    w.grid_scrollbar_face()
}

/// The in-place editor operations the grid uses, when the window is a text edit
/// ([`WinInterface::grid_text_edit_face`]).
pub fn as_text_edit(w: &dyn WinInterface) -> Option<&dyn GridTextEdit> {
    w.grid_text_edit_face()
}

/// The interface lookup (-626607682) as the interface: WinGrid or a derived class that declares the
/// face ([`win_interface_ids!`](crate::win_interface_ids)).
pub fn query_grid(w: &dyn WinInterface) -> Option<Rc<dyn WinGridInterface>> {
    let this = w.win().this()?;
    crate::win::typed_face(&this, this.clone().as_grid_win())
}

/// The concrete [`WinGrid`] behind a window, when the window is one.
pub fn as_grid(w: &dyn WinInterface) -> Option<&WinGrid> {
    crate::win_class_as!(w, Grid)
}

/// The cell coordinates a SELECTION notification carries.
pub fn coords_of(m: &Message) -> Option<Rc<RefCell<CellCoordinates>>> {
    m.cell_coordinates()
}

/// The `{area, col, row}` record a CLICK / `DOUBLE_CLICK` / HOVER
/// notification carries.
pub fn hit_info_of(m: &Message) -> Option<Rc<RefCell<HitInfo>>> {
    m.hit_info()
}

/// The `OwnerDrawInfo` an owner-draw message carries.
pub fn owner_draw_info_of(m: &Message) -> Option<Rc<RefCell<OwnerDrawInfo>>> {
    m.owner_draw_info()
}

// ---------------------------------------------------------------------------
// WinGridInterface
// ---------------------------------------------------------------------------

/// WinGridInterface. Offsets are those of the WinGrid primary vtable (the
/// interface). Methods returning a value the original writes through a
/// reference while always returning true return the value.
pub trait WinGridInterface: WinInterface {
    /// The WinGrid data of the object.
    fn grid_data(&self) -> &WinGridData;
    /// `this` as the interface (what the methods of [`WinGridData`] take).
    fn as_igz_win_grid(&self) -> &dyn WinGridInterface;

    /// Returns this grid as a window, via `as_win`.
    fn as_igz_win(&self) -> &dyn WinInterface {
        self.as_win()
    }
    /// Refreshes the grid.
    fn refresh(&self) -> bool {
        self.grid_data().refresh(self.as_igz_win_grid())
    }
    /// Gets the grid area: the window minus the gutters.
    fn get_grid_area(&self) -> Rect {
        self.grid_data().get_grid_area(self.as_igz_win_grid())
    }
    /// Gets the cell area: the grid area minus headers and scrollbars.
    fn get_cell_area(&self) -> Rect {
        self.grid_data().get_cell_area(self.as_igz_win_grid())
    }
    /// Sets one flag bit, unless it is already set: `set_grid_flags(flags | bit)`.
    fn set_grid_flag(&self, bit: u32) {
        self.grid_data().set_grid_flag(self.as_igz_win_grid(), bit);
    }
    /// Sets the flags (an int).
    fn set_grid_flags(&self, flags: u32) -> bool {
        self.grid_data().set_grid_flags(self.as_igz_win_grid(), flags)
    }
    /// Clears one flag bit.
    fn clear_grid_flag(&self, bit: u32) {
        self.grid_data().clear_grid_flag(self.as_igz_win_grid(), bit);
    }
    /// Returns whether a flag bit is set.
    fn is_grid_flag_set(&self, bit: u32) -> bool {
        self.grid_data().rd(|s| s.flags) & bit != 0
    }
    /// Gets the flags.
    fn get_grid_flags(&self) -> u32 {
        self.grid_data().rd(|s| s.flags)
    }
    /// Sets the default font (an optional font).
    fn set_default_font(&self, font: Option<Rc<dyn FontInterface>>) {
        self.grid_data().set_default_font(self.as_igz_win_grid(), font);
    }
    /// Gets the default font.
    fn get_default_font(&self) -> Option<Rc<dyn FontInterface>> {
        self.grid_data().default_format.borrow().font.clone()
    }
    framework::delegate! { to self.grid_data();
        /// Sets the default font colour (a colour and an index): idx 0..5.
        fn set_default_font_color(&self, color: u32, idx: i32) -> bool;
        /// Gets the default font colour for an index.
        fn get_default_font_color(&self, idx: i32) -> Option<u32>;
        /// Sets the default font colour by columns (colour, idx, col, count).
        fn set_default_font_color_by_columns(&self, color: u32, idx: i32, col: i32, count: i32) -> bool;
        /// Sets the default font colour by rows (colour, idx, row, count).
        fn set_default_font_color_by_rows(&self, color: u32, idx: i32, row: i32, count: i32) -> bool;
    }
    /// Sets default text wrapping on or off.
    fn set_default_text_wrapping(&self, on: bool) -> bool {
        self.grid_data().set_default_text_wrapping(self.as_igz_win_grid(), on)
    }
    /// Gets default text wrapping.
    fn get_default_text_wrapping(&self) -> bool {
        self.is_grid_flag_set(grid_flag::TEXT_WRAPPING)
    }
    /// Gets the gutters as (left, top, right, bottom).
    fn get_gutters(&self) -> (i32, i32, i32, i32) {
        let g = self.grid_data().rd(|s| s.gutters);
        (g[0], g[1], g[2], g[3])
    }
    /// Sets the gutters (left, top, right, bottom).
    fn set_gutters(&self, l: i32, t: i32, r: i32, b: i32) -> bool {
        self.grid_data().set_gutters(self.as_igz_win_grid(), l, t, r, b)
    }
    /// Gets the cell gutters as (left, top, right, bottom).
    fn get_cell_gutters(&self) -> (i32, i32, i32, i32) {
        let g = self.grid_data().rd(|s| s.cell_gutters);
        (g[0], g[1], g[2], g[3])
    }
    /// Sets the cell gutters (left, top, right, bottom): no invalidation.
    fn set_cell_gutters(&self, l: i32, t: i32, r: i32, b: i32) -> bool {
        {
            let v = [l, t, r, b];
            self.grid_data().upd(|s| s.cell_gutters = v);
        };
        true
    }
    /// Sets outline use (a bool and a colour): flag 0x200 and the colour.
    fn set_outline_use(&self, on: bool, color: u32) {
        self.grid_data().set_outline_use(on, color);
    }
    /// Returns the outline color.
    fn get_outline_color(&self) -> u32 {
        self.grid_data().rd(|s| s.outline_color)
    }
    /// Pauses recalculations (a bool): count += pause ? 1 : -1.
    fn pause_recalculations(&self, pause: bool) {
        let d = self.grid_data();
        {
            let v = d.rd(|s| s.pause_count) + (i32::from(pause)) * 2 - 1;
            d.upd(|s| s.pause_count = v);
        };
    }
    /// Makes the grid act like a listbox (columns, max selection, a bool).
    fn act_like_a_listbox(&self, columns: i32, max_selection: i32, single_selection: bool) -> bool {
        self.grid_data().act_like_a_listbox(self.as_igz_win_grid(), columns, max_selection, single_selection)
    }
    /// Scrolls cells vertically by an int amount.
    fn scroll_cells_vertically(&self, delta: i32) -> bool {
        self.grid_data().scroll_cells_vertically(self.as_igz_win_grid(), delta)
    }
    /// Scrolls the grid horizontally by `delta` cells.
    fn scroll_cells_horizontally(&self, delta: i32) -> bool {
        self.grid_data().scroll_cells_horizontally(self.as_igz_win_grid(), delta)
    }
    /// Scrolls the grid vertically by a number of pages, passing `pages << 2` to
    /// `scroll_cells_vertically`.
    fn scroll_pages_vertically(&self, pages: i32) -> bool {
        self.scroll_cells_vertically(pages.wrapping_shl(2))
    }
    /// Scrolls the grid horizontally by a number of pages, passing `pages << 2` to
    /// `scroll_cells_horizontally`.
    fn scroll_pages_horizontally(&self, pages: i32) -> bool {
        self.scroll_cells_horizontally(pages.wrapping_shl(2))
    }
    /// Scrolls to the given column.
    fn scroll_to_column(&self, col: i32) -> bool {
        self.grid_data().scroll_to_column(self.as_igz_win_grid(), col)
    }
    /// Scrolls to the given row.
    fn scroll_to_row(&self, row: i32) -> bool {
        self.grid_data().scroll_to_row(self.as_igz_win_grid(), row)
    }
    /// Scrolls to the given cell: `scroll_to_column` then `scroll_to_row`.
    fn scroll_to_cell(&self, col: i32, row: i32) -> bool {
        self.scroll_to_column(col);
        self.scroll_to_row(row);
        true
    }
    /// Gets the selection rule and maximum selection size, as (rule, max).
    fn get_selection_rules(&self) -> (i32, i32) {
        (self.grid_data().rd(|s| s.selection_rule), self.grid_data().rd(|s| s.max_selection))
    }
    /// Sets the selection rule and maximum selection size, then `clear_selection`.
    fn set_selection_rules(&self, rule: i32, max: i32) -> bool {
        self.grid_data().set_selection_rules(self.as_igz_win_grid(), rule, max)
    }
    fn get_selection_count(&self) -> i32 {
        self.grid_data().selection.borrow().len().trunc::<i32>()
    }
    /// Returns the first selected cell, if any.
    fn get_selection(&self) -> Option<CellCoordinates> {
        self.grid_data().selection.borrow().first().copied()
    }
    /// Returns the selected cells, with `count` clamped to the selection size; with an array,
    /// the first `count` cells.
    fn get_selection_array(&self, out: Option<&mut Vec<CellCoordinates>>, count: &mut i32) -> bool {
        self.grid_data().get_selection_array(out, count)
    }
    /// Sets the selection to the cell at the given column and row.
    fn set_selection(&self, col: i32, row: i32) -> bool {
        self.grid_data().set_selection(self.as_igz_win_grid(), col, row)
    }
    /// Adds the given cell to the selection with the `select` flag.
    fn add_cell_to_selection(&self, col: i32, row: i32, select: bool) -> bool {
        self.grid_data().add_cell_to_selection(self.as_igz_win_grid(), col, row, select)
    }
    /// Returns whether the given cell is selected.
    fn get_cell_is_selected(&self, col: i32, row: i32) -> bool {
        self.grid_data().get_cell_is_selected(col, row)
    }
    fn clear_selection(&self) -> bool {
        self.grid_data().clear_selection(self.as_igz_win_grid())
    }
    /// Enables fixed ranges for the columns and rows.
    fn enable_fixed_ranges(&self, columns: bool, rows: bool) -> bool {
        self.grid_data().enable_fixed_ranges(self.as_igz_win_grid(), columns, rows)
    }
    /// Sets the column and row limits of the cells.
    fn set_cell_limits(&self, columns: i32, rows: i32) -> bool {
        self.grid_data().upd(|s| s.col_limit = columns);
        self.grid_data().upd(|s| s.row_limit = rows);
        true
    }
    /// Gets the column and row limits of the cells.
    fn get_cell_limits(&self) -> (i32, i32) {
        (self.grid_data().rd(|s| s.col_limit), self.grid_data().rd(|s| s.row_limit))
    }
    framework::delegate! { to self.grid_data();
        /// Gets the used range of cells into `r`: (min col, min row, max col, max
        /// row), inclusive; (0, 0, 0, 0) and false when there are no cells.
        fn get_cell_used_range(&self, r: &mut Rect) -> bool;
        /// Gets the visible range: the first cell and first + visible.
        fn get_cell_visible_range(&self) -> Rect;
        /// Checks whether the column is within bounds.
        fn is_column_within_bounds(&self, col: i32) -> bool;
        /// Checks whether the row is within bounds.
        fn is_row_within_bounds(&self, row: i32) -> bool;
    }
    /// Checks the column with `is_column_within_bounds`, then the row with `is_row_within_bounds`.
    fn is_cell_within_bounds(&self, col: i32, row: i32) -> bool {
        if !self.is_column_within_bounds(col) {
            return false;
        }
        self.is_row_within_bounds(row)
    }
    /// Writes the most recently added cell into `col` and `row`, and returns true when `col` is
    /// not -1.
    fn get_most_recently_added_cell(&self, col: &mut i32, row: &mut i32) -> bool {
        let (c, r) = self.grid_data().rd(|s| s.last_added);
        *col = c;
        *row = r;
        c != -1
    }
    /// Sets the background color; the fill color is set through `set_fill_color_native`.
    fn set_background_color(&self, color: u32) -> bool {
        self.set_fill_color_native(color);
        true
    }
    /// Sets the background bitmap to the given buffer.
    fn set_background_bitmap(&self, bmp: Option<Rc<dyn BufferInterface>>) -> bool {
        *self.grid_data().background_bitmap.borrow_mut() = bmp;
        true
    }
    /// Sets the vertical and horizontal grid colors, both converted through
    /// `convert_native_to_packed_rgb`.
    fn set_grid_colors(&self, vertical: u32, horizontal: u32) -> bool {
        let v = self.convert_native_to_packed_rgb(vertical);
        self.grid_data().upd(|s| s.vline_color = v);
        let h = self.convert_native_to_packed_rgb(horizontal);
        self.grid_data().upd(|s| s.hline_color = h);
        true
    }
    /// Returns the two grid line colors.
    fn get_grid_colors(&self) -> (u32, u32) {
        (self.grid_data().rd(|s| s.vline_color), self.grid_data().rd(|s| s.hline_color))
    }
    /// Sets the default text alignment.
    fn set_default_text_alignment(&self, align: i32) -> bool {
        self.grid_data().upd(|s| s.default_text_alignment = align);
        true
    }
    framework::delegate! { to self.grid_data();
        /// Sets the default text alignment for `count` columns starting at `col`.
        fn set_default_text_alignment_by_columns(&self, col: i32, count: i32, align: i32) -> bool;
        /// Sets the default text alignment for `count` rows starting at `row`.
        fn set_default_text_alignment_by_rows(&self, row: i32, count: i32, align: i32) -> bool;
    }
    fn get_default_text_alignment(&self) -> i32 {
        self.grid_data().rd(|s| s.default_text_alignment)
    }
    /// Sets the default column width. Does not invalidate the grid.
    fn set_default_column_width(&self, w: i32) {
        self.grid_data().upd(|s| s.default_col_width = w);
    }
    /// Sets the width of `count` columns starting at `col`.
    fn set_column_width(&self, col: i32, count: i32, width: i32) -> bool {
        self.grid_data().set_column_width(col, count, width)
    }
    /// Sets the default row height. Does not invalidate the grid.
    fn set_default_row_height(&self, h: i32) {
        self.grid_data().upd(|s| s.default_row_height = h);
    }
    /// Sets the height of `count` rows starting at `row`.
    fn set_row_height(&self, row: i32, count: i32, height: i32) -> bool {
        self.grid_data().set_row_height(row, count, height)
    }
    fn get_default_column_width(&self) -> i32 {
        self.grid_data().rd(|s| s.default_col_width)
    }
    fn get_default_row_height(&self) -> i32 {
        self.grid_data().rd(|s| s.default_row_height)
    }
    /// Gets the widths of `count` columns starting at `col`.
    fn get_column_width(&self, col: i32, count: i32) -> i32 {
        self.grid_data().get_column_width(col, count)
    }
    /// Gets the height of `count` rows starting at `row`.
    fn get_row_height(&self, row: i32, count: i32) -> i32 {
        self.grid_data().get_row_height(self.as_igz_win_grid(), row, count)
    }
    /// The column header rect; -1 = the whole band. `None` when column headers are off.
    fn column_header_area(&self, col: i32) -> Option<Rect> {
        self.grid_data().column_header_area(self.as_igz_win_grid(), col)
    }
    /// The row header rect; -1 = the whole band. `None` when row headers are off.
    fn row_header_area(&self, row: i32) -> Option<Rect> {
        self.grid_data().row_header_area(self.as_igz_win_grid(), row)
    }
    /// Enables headers for the given columns and rows. Returns false.
    fn enable_headers(&self, columns: bool, rows: bool) -> bool {
        self.grid_data().enable_headers(self.as_igz_win_grid(), columns, rows)
    }
    /// Returns the column header height and the row header width, in that order.
    fn get_header_sizes(&self) -> (i32, i32) {
        (self.grid_data().rd(|s| s.col_header_height), self.grid_data().rd(|s| s.row_header_width))
    }
    /// Sets the column header height and the row header width.
    fn set_header_sizes(&self, height: i32, width: i32) -> bool {
        self.grid_data().set_header_sizes(self.as_igz_win_grid(), height, width)
    }
    /// Sets the format used for headings, from a `CellFormat`.
    fn set_heading_format(&self, f: &CellFormat) -> bool {
        self.grid_data().set_heading_format(self.as_igz_win_grid(), f)
    }
    /// Returns the heading for a column. A missing entry is inserted.
    fn get_column_heading(&self, col: i32) -> String {
        self.grid_data().col_headings.borrow_mut().entry(col.cast_unsigned()).or_default().clone()
    }
    /// Sets the heading for a column.
    fn set_column_heading(&self, col: i32, s: &str) -> bool {
        *self.grid_data().col_headings.borrow_mut().entry(col.cast_unsigned()).or_default() = s.to_string();
        true
    }
    /// Returns the heading for a row.
    fn get_row_heading(&self, row: i32) -> String {
        self.grid_data().row_headings.borrow_mut().entry(row.cast_unsigned()).or_default().clone()
    }
    /// Sets the heading for a row.
    fn set_row_heading(&self, row: i32, s: &str) -> bool {
        *self.grid_data().row_headings.borrow_mut().entry(row.cast_unsigned()).or_default() = s.to_string();
        true
    }
    /// Clears all row headings.
    fn clear_all_row_headings(&self) -> bool {
        self.grid_data().row_headings.borrow_mut().clear();
        true
    }
    /// Clears all column headings.
    fn clear_all_column_headings(&self) -> bool {
        self.grid_data().col_headings.borrow_mut().clear();
        true
    }
    /// The default, row, column and cell formats merged.
    fn cell_format(&self, col: i32, row: i32) -> CellFormat {
        self.grid_data().cell_format(self.as_igz_win_grid(), col, row)
    }
    /// Sets the format of a cell, from a `CellFormat`. -1/-1 = the default.
    fn set_cell_format(&self, col: i32, row: i32, f: &CellFormat) -> bool {
        self.grid_data().set_cell_format(self.as_igz_win_grid(), col, row, f)
    }
    /// Clears the format of a cell.
    fn clear_cell_format(&self, col: i32, row: i32) -> bool {
        self.grid_data().clear_cell_format(self.as_igz_win_grid(), col, row)
    }
    /// Returns the extra cell format of a column (a copy here).
    fn get_col_cell_format_extra(&self, col: i32) -> Option<CellFormatExtra> {
        self.grid_data().col_formats.borrow().get_cell_ptr(col, 0).cloned()
    }
    /// Returns the extra cell format of a row.
    fn get_row_cell_format_extra(&self, row: i32) -> Option<CellFormatExtra> {
        self.grid_data().row_formats.borrow().get_cell_ptr(0, row).cloned()
    }
    /// Returns the extra cell format of a column and row: the column's, else the row's.
    fn get_col_row_cell_format_extra(&self, col: i32, row: i32) -> Option<CellFormatExtra> {
        if let Some(c) = self.get_col_cell_format_extra(col) {
            return Some(c);
        }
        self.get_row_cell_format_extra(row)
    }
    /// Sets the font of a cell. The font may be none.
    fn set_cell_font(&self, col: i32, row: i32, font: Option<Rc<dyn FontInterface>>) -> bool {
        self.grid_data().set_cell_font(self.as_igz_win_grid(), col, row, font)
    }
    /// Sets a color of a cell, by index.
    fn set_cell_colors(&self, col: i32, row: i32, idx: i32, color: u32) -> bool {
        self.grid_data().set_cell_colors(self.as_igz_win_grid(), col, row, idx, color)
    }
    /// Sets the wrapping of a cell.
    fn set_cell_wrapping(&self, col: i32, row: i32, wrap: i32) -> bool {
        self.grid_data().set_cell_wrapping(self.as_igz_win_grid(), col, row, wrap)
    }
    /// Sets the horizontal and vertical alignment of a cell.
    fn set_cell_alignment(&self, col: i32, row: i32, h: i32, v: i32) -> bool {
        self.grid_data().set_cell_alignment(self.as_igz_win_grid(), col, row, h, v)
    }
    /// Sets the border and border color of a cell.
    fn set_cell_border(&self, col: i32, row: i32, border: i32, color: u32) -> bool {
        self.grid_data().set_cell_border(self.as_igz_win_grid(), col, row, border, color)
    }
    /// Returns the type of a cell.
    fn get_cell_type(&self, col: i32, row: i32) -> Option<i32> {
        self.grid_data().get_cell_type(col, row)
    }
    /// Clears a cell.
    fn clear_cell(&self, col: i32, row: i32) -> bool {
        self.grid_data().clear_cell(self.as_igz_win_grid(), col, row)
    }
    /// Clears a rectangle of cells starting at a column and row, spanning a number of columns and
    /// rows.
    fn clear_cell_rect(&self, col: i32, row: i32, columns: i32, rows: i32) -> bool {
        self.grid_data().clear_cell_rect(self.as_igz_win_grid(), col, row, columns, rows)
    }
    /// Clears all cells.
    fn clear_all_cells(&self) -> bool {
        self.grid_data().clear_all_cells(self.as_igz_win_grid())
    }
    /// Returns 0.
    fn delete_cell(&self, _a: i32, _b: i32, _c: i32, _d: i32) -> bool {
        false
    }
    /// Deletes a number of columns starting at a column, with a shift mode.
    fn delete_columns(&self, col: i32, count: i32, mode: i32) -> bool {
        self.grid_data().delete_columns(self.as_igz_win_grid(), col, count, mode)
    }
    /// Deletes a number of rows starting at a row, with a shift mode.
    fn delete_rows(&self, row: i32, count: i32, mode: i32) -> bool {
        self.grid_data().delete_rows(self.as_igz_win_grid(), row, count, mode)
    }
    /// Copies a number of columns from a source to a destination. Moves them when the flag is true.
    fn copy_columns(&self, src: i32, dst: i32, count: i32, mv: bool) -> bool {
        self.grid_data().copy_columns(self.as_igz_win_grid(), src, dst, count, mv)
    }
    /// Copies a number of rows from a source to a destination. Moves them when the flag is true.
    fn copy_rows(&self, src: i32, dst: i32, count: i32, mv: bool) -> bool {
        self.grid_data().copy_rows(self.as_igz_win_grid(), src, dst, count, mv)
    }
    /// Returns whether a cell is visible.
    fn is_cell_visible(&self, col: i32, row: i32) -> bool {
        self.grid_data().is_cell_visible(col, row)
    }
    /// Makes a cell visible.
    fn make_cell_visible(&self, col: i32, row: i32) -> bool {
        self.grid_data().make_cell_visible(self.as_igz_win_grid(), col, row)
    }
    /// Returns the rectangle of a cell, in window coordinates.
    fn get_cell_rect(&self, col: i32, row: i32) -> Rect {
        self.grid_data().get_cell_rect(self.as_igz_win_grid(), col, row)
    }
    /// Returns the first visible column and row.
    fn get_first_visible_cell(&self) -> (i32, i32) {
        (self.grid_data().rd(|s| s.first_col), self.grid_data().rd(|s| s.first_row))
    }
    /// Sets the first visible column and row.
    fn set_first_visible_cell(&self, col: i32, row: i32) -> bool {
        self.grid_data().set_first_visible_cell(self.as_igz_win_grid(), col, row)
    }
    /// Returns the visible column and row counts.
    fn get_visible_column_and_row_count(&self) -> (f32, f32) {
        (self.grid_data().rd(|s| s.visible_cols), self.grid_data().rd(|s| s.visible_rows))
    }
    /// Hit-tests the cursor at x and y, writing the result and the cell coordinates.
    /// true when the result is not [`hit::NONE`].
    fn do_cursor_hit_test(&self, x: i32, y: i32, result: &mut i32, coords: &mut CellCoordinates) -> bool {
        self.grid_data().do_cursor_hit_test(self.as_igz_win_grid(), x, y, result, coords)
    }
    /// Returns the text value of a cell: a text cell, or the
    /// text of a text edit cell window.
    fn get_cell_text_value(&self, col: i32, row: i32) -> Option<String> {
        self.grid_data().get_cell_text_value(self.as_igz_win_grid(), col, row)
    }
    /// Sets the text value of a cell, with a length, a shift mode, and an editable flag.
    fn set_cell_text_value(
        &self,
        col: i32,
        row: i32,
        text: Option<&[u8]>,
        len: u32,
        mode: i32,
        editable: bool,
    ) -> bool {
        self.grid_data().set_cell_text_value(self.as_igz_win_grid(), col, row, text, len, mode, editable)
    }
    /// Returns the bitmap of a cell.
    fn get_cell_bitmap(&self, col: i32, row: i32) -> Option<Rc<dyn BufferInterface>> {
        self.grid_data().get_cell_bitmap(col, row)
    }
    /// Sets the bitmap of a cell, with a shift mode.
    fn set_cell_bitmap(&self, col: i32, row: i32, bmp: Option<Rc<dyn BufferInterface>>, mode: i32) -> bool {
        self.grid_data().set_cell_bitmap(self.as_igz_win_grid(), col, row, bmp, mode)
    }
    /// Returns the window in a cell.
    fn get_cell_window(&self, col: i32, row: i32) -> Option<WinRef> {
        self.grid_data().get_cell_window(col, row)
    }
    /// Sets the window shown in the cell at the given column and row. The window is fit to the
    /// cell width and height as requested, and the mode controls how it is shifted.
    fn set_cell_window(&self, col: i32, row: i32, w: Option<&WinRef>, fit_w: bool, fit_h: bool, mode: i32) -> bool {
        self.grid_data().set_cell_window(self.as_igz_win_grid(), col, row, w, fit_w, fit_h, mode)
    }
    /// Checks whether a window is a cell window. It is looked up by the window itself, or by ID
    /// when the window is null.
    fn is_window_a_cell_window(
        &self,
        w: Option<&WinRef>,
        id: u32,
        col: Option<&mut i32>,
        row: Option<&mut i32>,
    ) -> bool {
        self.grid_data().is_window_a_cell_window(w, id, col, row)
    }
    /// Resizes the column to fit its cell windows, for the given column and count.
    fn resize_column_to_fit_cell_windows(&self, col: i32, count: i32) {
        self.grid_data().resize_column_to_fit_cell_windows(self.as_igz_win_grid(), col, count);
    }
    /// Sets the extra data of the cell at the given column and row.
    fn set_cell_extra_data(&self, col: i32, row: i32, extra: ExtraSlot) -> bool {
        self.grid_data().set_cell_extra_data(self.as_igz_win_grid(), col, row, extra)
    }
    /// Gets the extra data of the cell at the given column and row.
    fn get_cell_extra_data(&self, col: i32, row: i32) -> ExtraSlot {
        self.grid_data().get_cell_extra_data(col, row)
    }
    /// Sets the extra data of the given column.
    fn set_column_extra_data(&self, col: i32, extra: ExtraSlot) -> bool {
        self.grid_data().set_column_extra_data(self.as_igz_win_grid(), col, extra)
    }
    /// Gets the extra data of the given column. A default entry is inserted when the column has
    /// none.
    fn get_column_extra_data(&self, col: i32) -> ExtraSlot {
        self.grid_data().col_extra.borrow_mut().entry(col.cast_unsigned()).or_default().clone()
    }
    /// Sets the extra data of the given row.
    fn set_row_extra_data(&self, row: i32, extra: ExtraSlot) -> bool {
        self.grid_data().set_row_extra_data(self.as_igz_win_grid(), row, extra)
    }
    /// Gets the extra data of the given row. A default entry is inserted when the row has none.
    fn get_row_extra_data(&self, row: i32) -> ExtraSlot {
        self.grid_data().row_extra.borrow_mut().entry(row.cast_unsigned()).or_default().clone()
    }
    /// Sets the extra data, using mode 1.
    fn set_extra_data(&self, extra: ExtraSlot) -> bool {
        self.grid_data().upd(|s| s.extra_data_mode = 1);
        *self.grid_data().extra_data.borrow_mut() = extra;
        true
    }
    fn get_extra_data(&self) -> ExtraSlot {
        self.grid_data().extra_data.borrow().clone()
    }
    /// Gets the extra data object of the cell at the given column and row, for the given
    /// interface ID.
    fn get_cell_extra_data_object(&self, col: i32, row: i32, iid: u32) -> Option<framework::DynObj> {
        self.grid_data().get_cell_extra_data_object(self.as_igz_win_grid(), col, row, iid)
    }
    /// Sets the extra data object of the cell at the given column and row.
    fn set_cell_extra_data_object(&self, col: i32, row: i32, obj: Option<Rc<dyn Object>>) -> bool {
        self.grid_data().set_cell_extra_data_object(self.as_igz_win_grid(), col, row, obj)
    }
    /// Gets the interface with the given ID from the extra data.
    fn get_extra_data_object(&self, iid: u32) -> Option<framework::DynObj> {
        match self.grid_data().extra_data.borrow().clone() {
            Some(ExtraData::Object(o)) => o.by_id(iid),
            _ => None,
        }
    }
    /// Sets the extra data to the given object, using mode 2.
    fn set_extra_data_object(&self, obj: Option<Rc<dyn Object>>) -> bool {
        self.grid_data().upd(|s| s.extra_data_mode = 2);
        *self.grid_data().extra_data.borrow_mut() = obj.map(ExtraData::Object);
        true
    }
    /// Sorts the column with the given order, the all columns flag and the compare function.
    fn sort_column(&self, col: i32, order: i32, all: bool, compare: Option<SortFunction>) {
        self.grid_data().sort_column(self.as_igz_win_grid(), col, order, all, compare);
    }
    /// Sorts the row with the given order, the all rows flag and the compare function.
    fn sort_row(&self, row: i32, order: i32, all: bool, compare: Option<SortFunction>) {
        self.grid_data().sort_row(self.as_igz_win_grid(), row, order, all, compare);
    }
    /// Finds a cell containing the given text, searching the given range of columns and rows.
    /// The column and row found are written to the output arguments. The sameLength flag is
    /// passed through to the search.
    #[allow(clippy::too_many_arguments)]
    fn find_cell_text(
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
        self.grid_data().find_cell_text(text, len, col, columns, row, rows, out_col, out_row, same_length)
    }
    /// Sets the message target to notify when the grid is owner drawn.
    fn set_owner_draw_notification(&self, target: Option<Rc<dyn MessageTarget>>) -> bool {
        *self.grid_data().owner_draw.borrow_mut() = target;
        true
    }
    /// The buffer drawn to and the area to draw to, both taken from the window.
    fn get_grid_buffer_to_draw_to(&self) -> (Option<Rc<dyn BufferInterface>>, Rect) {
        (self.win().buffer_to_draw_to_ref(), self.win().area_to_draw_to())
    }
    /// Sets the vertical scroll bar image. The rect is ignored.
    fn set_scroll_bar_image_vertical(&self, image: Option<Rc<dyn BufferInterface>>, rect: &Rect) -> bool {
        self.grid_data().set_scroll_bar_image(true, image, rect)
    }
    /// Sets the horizontal scroll bar image.
    fn set_scroll_bar_image_horizontal(&self, image: Option<Rc<dyn BufferInterface>>, rect: &Rect) -> bool {
        self.grid_data().set_scroll_bar_image(false, image, rect)
    }
    /// Sets the sound ID for the given index. The index must satisfy `idx <= 2` (signed).
    fn set_sound_id(&self, idx: i32, id: u32) -> bool {
        self.grid_data().set_sound_id(idx, id)
    }
    /// Sets the `grid_flag::DROP_DOWN` flag.
    fn make_drop_down(&self) -> bool {
        self.set_grid_flag(grid_flag::DROP_DOWN);
        true
    }
    /// Returns the cell matrix, which holds the cell data.
    fn get_matrix_data(&self) -> &RefCell<SparseMatrix<Option<CellRef>>> {
        &self.grid_data().cells
    }
    /// Plays the sound at the given index.
    fn play_sound(&self, idx: i32) -> bool {
        self.grid_data().play_sound(idx)
    }
}
framework::interface_id!(dyn WinGridInterface = IID_IGZWINGRID);

// ---------------------------------------------------------------------------
// WinGrid
// ---------------------------------------------------------------------------

/// The grid window: the underlying window and the grid's own data.
pub struct WinGrid {
    pub win: Window,
    pub grid: WinGridData,
}

/// The [`WinInterface`] slots WinGrid overrides, forwarded to the data, for
/// use inside `impl WinInterface for X` of WinGrid and its derived classes
/// (`$grid` is the path of the `WinGridData` field). Overrides of the
/// derived class replace the corresponding item.
#[macro_export]
macro_rules! grid_igzwin_overrides {
    ($($grid:ident).+) => {
        // Answers the grid interface query with the class's own `Rc` as the face, via the macro.
        $crate::win_interface_ids! { Self { dyn $crate::controls::grid::WinGridInterface } }
 fn as_grid_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn $crate::controls::grid::WinGridInterface>> { Some(self) }
        fn do_message(&self, m: &mut $crate::message::Message) -> bool {
            self.$($grid).+.do_message(self, m)
        }
        fn init(&self) -> bool {
            self.$($grid).+.init(self)
        }
        fn shutdown(&self) -> bool {
            self.$($grid).+.shutdown(self)
        }
        fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
            self.$($grid).+.set_area(self, l, t, r, b)
        }
        fn set_flag(&self, mask: u32, on: bool) -> u32 {
            self.$($grid).+.set_win_flag(self, mask, on)
        }
        fn set_fill_color_native(&self, native: u32) {
            self.$($grid).+.set_fill_color(self, native)
        }
        fn on_paint(&self) -> bool {
            self.$($grid).+.on_paint(self)
        }
        fn on_character(&self, ch: i8) -> bool {
            let _ = ch;
            false
        }
        fn on_key_down(&self, key: u32, flags: u32) -> bool {
            self.$($grid).+.on_key_down(self, key, flags)
        }
        fn on_key_up(&self, key: u32, flags: u32) -> bool {
            self.$($grid).+.on_key_up(self, key, flags)
        }
        fn on_set_focus(&self, old: Option<&$crate::win::WinRef>) -> bool {
            self.$($grid).+.on_set_focus(self, old)
        }
        fn on_kill_focus(&self, new: Option<&$crate::win::WinRef>) -> bool {
            self.$($grid).+.on_kill_focus(self, new)
        }
        fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
            self.$($grid).+.on_mouse_down_l(self, x, y, flags)
        }
        fn on_mouse_up_l(&self, x: i32, y: i32, flags: u32) -> bool {
            self.$($grid).+.on_mouse_up_l(self, x, y, flags)
        }
        fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool {
            self.$($grid).+.on_mouse_move(self, x, y, flags)
        }
        fn on_mouse_wheel(&self, x: i32, y: i32, flags: u32, delta: i32) -> bool {
            self.$($grid).+.on_mouse_wheel(self, x, y, flags, delta)
        }
    };
}

impl WinGrid {
    /// `new WinGrid(flags)`.
    pub fn new_with_flags(flags: u32) -> Rc<WinGrid> {
        win::finish_new(WinGrid { win: Window::new(), grid: WinGridData::new(flags) })
    }

    /// Creates a new grid with the default flags, wrapped in an `Rc`.
    pub fn new() -> Rc<WinGrid> {
        Self::new_with_flags(DEFAULT_FLAGS)
    }
}

impl WinInterface for WinGrid {
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::Grid(self))
    }
    crate::impl_win_plumbing!(win);
    crate::grid_igzwin_overrides!(grid);

    /// The WinGridInterface operations the interface lookup (`IID_IGZWINGRID`) hands out to WinFileBrowser.
    fn grid_ops_face(&self) -> Option<&dyn crate::controls::file_browser::grid::WinGridOps> {
        Some(self)
    }
}

impl WinGridInterface for WinGrid {
    fn grid_data(&self) -> &WinGridData {
        &self.grid
    }
    fn as_igz_win_grid(&self) -> &dyn WinGridInterface {
        self
    }
}

impl Drop for WinGrid {
    /// Shuts the grid down through its own implementation first, then drops the members, and finally the base window's `Drop` runs.
    fn drop(&mut self) {
        let this: &WinGrid = self;
        this.grid.shutdown(this);
    }
}

// ---------------------------------------------------------------------------
// COM registration
// ---------------------------------------------------------------------------

/// Creates a new grid window object.
// Registered as a class factory, whose signature returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create_grid() -> Option<WinObject> {
    Some(WinObject::Win(WinGrid::new()))
}

/// Registers the grid class under class ID -626607681 with the window factory, and with the script interpreter for grid properties.
pub fn register() {
    com::add_cls(CLSID_GZWIN_GRID, create_grid);
    crate::script_props::register_interpreter(IID_IGZWINGRID, script::interpret_properties);
}
