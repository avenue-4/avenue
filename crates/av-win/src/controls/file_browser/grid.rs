//! The WinGridInterface calls WinFileBrowser makes. WinGrid is ported
//! separately: the browser reaches a grid window through [`query_grid`]
//! ([`WinInterface::grid_ops_face`], the Rust form of
//! The interface lookup (0xDAA6CE3E)), and makes one with [`create_grid`]
//! (`COM()->GetClassObject(0xDAA6CE3F, 0xDAA6CE3E)`, else the
//! constructor installed with [`set_grid_ctor`], the `new
//! WinGrid(105471)` fallback).
//!
//! The grid's notifications reach the browser as messages whose p1 is the
//! grid (its window handle here) and whose p2 points at a record of the
//! grid; the records travel in [`Message::obj`] as [`CellCoordinates`]
//! (selection changed) and [`GridHit`] (click, double click).

use std::cell::RefCell;
use std::rc::Rc;

use framework::math::Rect;

use crate::com::{self, WinObject};
use crate::draw::{BufferInterface, FontInterface};
use crate::ids;
use crate::message::Message;
use crate::win::{WinInterface, WinRef};

/// AddCls(-626607681, `CreateWinGrid`).
pub const CLSID_GZWIN_GRID: u32 = ids::CLSID_GZWIN_GRID;
/// WinGridInterface.
pub const IID_IGZWINGRID: u32 = ids::IID_IGZWINGRID;
/// `AddControls` / `PullDriveListDown`: `new WinGrid(105471)`.
pub const GRID_CTOR_FLAGS: u32 = 105471;

/// WinGrid's notifications (the message types; p1 = the grid).
pub mod notify {
    /// `DoArrowKey` / `OnMouseUpL`: the selection moved; p2 → `CellCoordinates`.
    pub const SELECTION_CHANGED: u32 = 0x9A15_52D2;
    /// `OnMouseDownL`: a hit; p2 → the hit record {result, column, row}.
    pub const CLICK: u32 = 0x9A15_52D3;
    /// `OnMouseUpL`: a double click; p2 → the hit record.
    pub const DOUBLE_CLICK: u32 = 0x9A15_52D4;
    /// `OnKeyDown`: p2 = the key.
    pub const KEY: u32 = 0x9A15_52D5;
    /// `OnMouseDownL` of a capturing grid (flag 0x40000) outside itself.
    pub const CLICK_OUTSIDE: u32 = 0x9A15_52D7;
}

/// Hit-test result for a click on a cell. The file browser only acts on clicks that return this value.
pub const HIT_CELL: i32 = 5;

/// Coordinates identifying a single cell in the grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellCoordinates {
    pub column: i32,
    pub row: i32,
}

/// The hit record the grid keeps and passes with its click notifications:
/// `{CursorHitTestResult, column, row}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GridHit {
    pub result: i32,
    pub column: i32,
    pub row: i32,
}

/// The value that means "no colour" / "default" in the grid's formats
/// (`0x40000000`, the `CellFormat` ctor and `SetGridColors` arguments).
pub const COLOR_DEFAULT: u32 = 0x4000_0000;

/// Formatting for a grid cell: a font, four colours, and two highlight colours (both 0x40000000). It also holds an alignment setting, a 0xFF byte, a zero byte, and a trailing 0x40000000 value.
#[derive(Clone)]
pub struct CellFormat {
    pub font: Option<Rc<dyn FontInterface>>,
    pub colors: [u32; 4],
    pub highlight: [u32; 2],
    pub byte_0x20: u8,
    pub alignment: i8,
    pub byte_0x22: u8,
    pub byte_0x23: u8,
    pub word_0x24: u32,
}

impl Default for CellFormat {
    fn default() -> Self {
        CellFormat {
            font: None,
            colors: [COLOR_DEFAULT; 4],
            highlight: [COLOR_DEFAULT; 2],
            byte_0x20: 0xFF,
            alignment: 0,
            byte_0x22: 0,
            byte_0x23: 0,
            word_0x24: COLOR_DEFAULT,
        }
    }
}

impl std::fmt::Debug for CellFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CellFormat")
            .field("font", &self.font.is_some())
            .field("colors", &self.colors)
            .field("highlight", &self.highlight)
            .field("byte_0x20", &self.byte_0x20)
            .field("alignment", &self.alignment)
            .field("byte_0x22", &self.byte_0x22)
            .finish_non_exhaustive()
    }
}

/// The WinGridInterface slots the browser calls (offsets of the interface,
/// which is the grid's primary vtable).
pub trait WinGridOps {
    fn refresh(&self) -> bool;
    fn set_grid_flag(&self, f: u32);
    fn clear_grid_flag(&self, f: u32);
    fn set_default_font(&self, font: Option<Rc<dyn FontInterface>>);
    fn set_default_font_color(&self, color: u32, index: i32);
    fn set_gutters(&self, l: i32, t: i32, r: i32, b: i32);
    fn set_outline_use(&self, on: bool, color: u32);
    fn act_like_a_listbox(&self, columns: i32, a: i32, b: bool);
    fn scroll_to_row(&self, row: i32);
    fn get_selection(&self) -> (bool, i32, i32);
    fn set_selection(&self, column: i32, row: i32);
    fn add_cell_to_selection(&self, column: i32, row: i32, select: bool);
    fn clear_selection(&self);
    fn get_cell_used_range(&self) -> Rect;
    fn set_background_color(&self, color: u32);
    fn set_grid_colors(&self, a: u32, b: u32);
    fn set_column_width(&self, column: i32, count: i32, width: i32);
    fn set_row_height(&self, row: i32, count: i32, height: i32);
    fn set_cell_format(&self, column: i32, row: i32, format: &CellFormat);
    fn clear_all_cells(&self);
    fn is_cell_visible(&self, column: i32, row: i32) -> bool;
    fn set_first_visible_cell(&self, column: i32, row: i32);
    fn get_cell_text_value(&self, column: i32, row: i32) -> Option<String>;
    fn set_cell_text_value(&self, column: i32, row: i32, text: &[u8], len: i32, a: i32, b: bool);
    fn set_cell_bitmap(&self, column: i32, row: i32, image: Option<Rc<dyn BufferInterface>>, a: i32);
    fn make_drop_down(&self);
}

/// `new WinGrid(flags)`.
pub type GridCtor = fn(flags: u32) -> Option<WinRef>;

thread_local! {
    static CTOR: RefCell<Option<GridCtor>> = const { RefCell::new(None) };
}

/// Installs the `new WinGrid(flags)` the browser falls back to.
pub fn set_grid_ctor(f: Option<GridCtor>) {
    let _ = CTOR.try_with(|c| *c.borrow_mut() = f);
}

/// The grid operations of a window, when it is a grid ([`WinInterface::grid_ops_face`]).
pub fn query_grid(w: &dyn WinInterface) -> Option<&dyn WinGridOps> {
    w.grid_ops_face()
}

/// `GetClassObject(-626607681, -626607682)`, else `new WinGrid(105471)`.
pub fn create_grid() -> Option<WinRef> {
    if let Some(WinObject::Win(w)) = com::get_class_object(CLSID_GZWIN_GRID, IID_IGZWINGRID) {
        return Some(w);
    }
    let ctor = CTOR.try_with(|c| *c.borrow()).ok().flatten()?;
    ctor(GRID_CTOR_FLAGS)
}

/// The grid record of a notification.
pub fn coordinates(m: &Message) -> Option<CellCoordinates> {
    if let Some(c) = m.file_browser_cell() {
        return Some(c);
    }
    // The record WinGrid itself sends (controls::grid).
    crate::controls::grid::coords_of(m).map(|c| {
        let c = c.borrow();
        CellCoordinates { column: c.col, row: c.row }
    })
}

/// The hit record of a click notification.
pub fn hit(m: &Message) -> Option<GridHit> {
    if let Some(h) = m.grid_hit() {
        return Some(h);
    }
    crate::controls::grid::hit_info_of(m).map(|h| {
        let h = h.borrow();
        GridHit { result: h.area, column: h.col, row: h.row }
    })
}
