//! The nested types of WinGridInterface: `CellFormat`, `CellFormatExtra`, `CellData`,
//! `CellCoordinates`, `OwnerDrawInfo` and the `CursorHitTestResult` values, plus
//! the extra-data slots (`void*` / Object*) cells, rows and columns carry.

use std::cell::RefCell;
use std::rc::Rc;

use framework::math::Rect;

use crate::draw::{BufferInterface, DrawContextInterface, FontInterface};
use crate::win::WinRef;

/// The "not set" value of a `CellFormat` colour or border colour. Every colour slot starts as the bit pattern of `2.0f`, and the grid checks for this integer value to detect an unset colour.
pub const UNSET_COLOR: u32 = 0x4000_0000;
/// The "not set" value of `CellFormat::wrap` (`CellFormat` ctor: 0xFF).
pub const UNSET_WRAP: u8 = 0xFF;

/// Formatting applied to a single cell: font, colours, text wrapping, alignment and borders.
#[derive(Clone)]
pub struct CellFormat {
    /// A reference-counted font pointer.
    pub font: Option<Rc<dyn FontInterface>>,
    /// The six colours, indexed the same way as the default font colour setter:
    /// 0 text, 1 background, 2 disabled text, 3 disabled background,
    /// 4 selected text, 5 selected background. [`UNSET_COLOR`] = inherit.
    pub colors: [u32; 6],
    /// Word wrap ([`UNSET_WRAP`] = inherit; the grid stores it but
    /// never reads it back for drawing).
    pub wrap: u8,
    /// Horizontal alignment: 3 centre, 4 right, others left (0 =
    /// inherit); the drawing setup maps it to the font output style.
    pub h_align: u8,
    /// Vertical alignment: 6 centre, 7 bottom (bitmaps), 5 top for text (0 = inherit).
    pub v_align: u8,
    /// Border style (stored by the cell border setter, never drawn).
    pub border: u8,
    /// Border colour ([`UNSET_COLOR`] = inherit).
    pub border_color: u32,
}

impl Default for CellFormat {
    /// Default format: font 0, every colour set to the unset sentinel, wrap 0xFF, alignments and border 0, and border colour unset.
    fn default() -> Self {
        CellFormat {
            font: None,
            colors: [UNSET_COLOR; 6],
            wrap: UNSET_WRAP,
            h_align: 0,
            v_align: 0,
            border: 0,
            border_color: UNSET_COLOR,
        }
    }
}

impl std::fmt::Debug for CellFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CellFormat")
            .field("font", &self.font.is_some())
            .field("colors", &self.colors)
            .field("wrap", &self.wrap)
            .field("h_align", &self.h_align)
            .field("v_align", &self.v_align)
            .field("border", &self.border)
            .field("border_color", &self.border_color)
            .finish()
    }
}

impl CellFormat {
    /// The field-by-field merge `GetCellFormat` applies for each layer (row
    /// format, column format, cell format): a set field overrides.
    pub fn merge_from(&mut self, o: &CellFormat) {
        if o.font.is_some() {
            self.font = o.font.clone();
        }
        // The original tests the slots in the order +8, +C, +18, +1C, +10,
        // +14; the result is the same as a straight loop.
        for i in [0usize, 1, 4, 5, 2, 3] {
            if o.colors[i] != UNSET_COLOR {
                self.colors[i] = o.colors[i];
            }
        }
        if o.wrap != UNSET_WRAP {
            self.wrap = o.wrap;
        }
        if o.h_align != 0 {
            self.h_align = o.h_align;
        }
        if o.v_align != 0 {
            self.v_align = o.v_align;
        }
        if o.border != 0 {
            self.border = o.border;
        }
        if o.border_color != UNSET_COLOR {
            self.border_color = o.border_color;
        }
    }
}

/// A `CellFormat` together with the column width and row height kept alongside the format matrices.
#[derive(Clone, Debug)]
pub struct CellFormatExtra {
    pub format: CellFormat,
    /// Explicit size. The column width and row height setters store it as a
    /// 16-bit unsigned value, and readers sign-extend it; -1 = none.
    pub size: i16,
    /// Cached actual size (set by the cached actual size setters; -1 = none).
    pub cached_size: i16,
}

impl Default for CellFormatExtra {
    /// The local the grid builds before `InsertCell`: a default `CellFormat`, with
    /// `size` set to -1 (both 16-bit fields are 0xFFFF).
    fn default() -> Self {
        CellFormatExtra { format: CellFormat::default(), size: -1, cached_size: -1 }
    }
}

/// A cell position as column and row. Used as the elements of the selection list and as the coordinates carried in notifications.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CellCoordinates {
    pub col: i32,
    pub row: i32,
}

impl CellCoordinates {
    pub const fn new(col: i32, row: i32) -> Self {
        CellCoordinates { col, row }
    }
}

/// Values for `cell_type`.
pub mod cell_type {
    /// A cell that only carries a format or extra data (`SetCellFormat`,
    /// `SetCellColors`, `SetCellExtraData` on an empty cell).
    pub const NONE: i32 = 0;
    /// A child window (`SetCellWindow`).
    pub const WINDOW: i32 = 1;
    /// An EngineString (`SetCellTextValue`).
    pub const TEXT: i32 = 2;
    /// A BufferInterface (`SetCellBitmap`).
    pub const BITMAP: i32 = 4;
}

/// What the cell value points to, interpreted by the cell type; null is
/// [`CellValue::Null`].
#[derive(Clone, Default)]
pub enum CellValue {
    #[default]
    Null,
    /// An EngineString the cell owns (bytes in the font's code page).
    Text(Vec<u8>),
    /// A WinInterface (not owned by the cell: the window set holds the reference).
    Window(WinRef),
    /// A BufferInterface (refcounted).
    Bitmap(Rc<dyn BufferInterface>),
}

impl CellValue {
    pub fn is_null(&self) -> bool {
        matches!(self, CellValue::Null)
    }

    pub fn text(&self) -> Option<&[u8]> {
        match self {
            CellValue::Text(t) => Some(t),
            _ => None,
        }
    }

    pub fn window(&self) -> Option<&WinRef> {
        match self {
            CellValue::Window(w) => Some(w),
            _ => None,
        }
    }

    pub fn bitmap(&self) -> Option<&Rc<dyn BufferInterface>> {
        match self {
            CellValue::Bitmap(b) => Some(b),
            _ => None,
        }
    }
}

impl std::fmt::Debug for CellValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CellValue::Null => write!(f, "Null"),
            CellValue::Text(t) => write!(f, "Text({:?})", String::from_utf8_lossy(t)),
            CellValue::Window(w) => write!(f, "Window({})", w.win().handle()),
            CellValue::Bitmap(_) => write!(f, "Bitmap"),
        }
    }
}

/// Object as the grid's extra-data objects use it (`SetCellExtraDataObject` /
/// SetExtraDataObject): a framework COM object, asked through its interface lookup
/// ([`framework::Object::face`]).
pub use framework::Object;

/// The raw pointer or object the grid stores as extra data (the cell's `extra`,
/// the row and column maps, the grid's own extra slot). The original keeps both
/// kinds in one pointer and a mode word (1 pointers, 2 objects) that only the
/// disposal routine looks at.
#[derive(Clone)]
pub enum ExtraData {
    /// A caller's `void*`: an opaque value the grid never touches.
    Raw(usize),
    /// A Object (`AddRef`'d / Released by the object setters).
    Object(Rc<dyn Object>),
}

impl ExtraData {
    /// The pointer value, for comparisons (`Raw` as is, objects by address).
    pub fn as_ptr(&self) -> usize {
        match self {
            ExtraData::Raw(p) => *p,
            ExtraData::Object(o) => Rc::as_ptr(o).cast::<()>() as usize,
        }
    }
}

impl std::fmt::Debug for ExtraData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExtraData::Raw(p) => write!(f, "Raw({p:#x})"),
            ExtraData::Object(_) => write!(f, "Object"),
        }
    }
}

/// The `void*` argument of the extra-data setters: null is `None`.
pub type ExtraSlot = Option<ExtraData>;

/// Per-cell data record.
#[derive(Clone, Debug, Default)]
pub struct CellData {
    /// Kind of cell; one of the values in [`cell_type`].
    pub cell_type: i32,
    pub col: i32,
    pub row: i32,
    pub data: CellValue,
    /// Heap-allocated `CellFormat`.
    pub format: Option<Box<CellFormat>>,
    /// Data attached to the cell.
    pub extra: ExtraSlot,
    /// Window sizing bits (the cell window setter: 1 = fit width, 2 = fit height;
    /// the window placement routine reads them).
    pub window_sizing: i32,
}

/// A `CellData` pointer as the cell matrix stores it.
pub type CellRef = Rc<RefCell<CellData>>;

/// A new zeroed `CellData` (`malloc(sCellDataAllocator)` + the memsets).
pub fn new_cell() -> CellRef {
    Rc::new(RefCell::new(CellData::default()))
}

/// Results of a cursor hit test on the grid.
pub mod hit {
    /// Inside the grid area but on no part (gutters; the header bands when
    /// only one header is on).
    pub const NONE: i32 = 0;
    /// Outside the grid area (the window gutters).
    pub const OUTSIDE: i32 = 1;
    /// The row header band (both headers on).
    pub const ROW_HEADER: i32 = 2;
    /// The column header band (both headers on).
    pub const COLUMN_HEADER: i32 = 3;
    /// Where the two header bands cross.
    pub const CORNER: i32 = 4;
    /// The cell area.
    pub const CELL: i32 = 5;
    /// The results for which `DoCursorHitTest` computes coordinates and the
    /// mouse handlers react: `(44 >> result) & 1` (2, 3, 5).
    // const fn: `as` is the only conversion available in a const context.
    #[allow(clippy::cast_sign_loss)]
    pub const fn has_coordinates(r: i32) -> bool {
        (r as u32) <= 5 && (44u32 >> r) & 1 != 0
    }
}

/// Describes what `DrawCell` and `DrawCellBackground` draw. It is passed to the owner-draw target through the message's `obj` as `Rc<RefCell<OwnerDrawInfo>>`.
#[derive(Clone)]
pub struct OwnerDrawInfo {
    /// The window handle of the owning control.
    pub grid: u64,
    /// -1 for row headings and the unused axis of grid lines.
    pub col: i32,
    /// -1 for column headings.
    pub row: i32,
    /// The cell's bounds in buffer coordinates.
    pub rect: Rect,
    /// The clipping area (none for no clipping).
    pub clip: Option<Rect>,
    /// The area the cell occupies.
    pub cell_area: Rect,
    /// The surface being drawn to.
    pub buffer: Option<Rc<dyn BufferInterface>>,
    /// The draw context. It is copied in only for headings and grid lines; for cells
    /// the slot keeps its previous value.
    pub dc: Option<Rc<dyn DrawContextInterface>>,
    /// Formatting for the cell, or none for grid lines.
    pub format: Option<CellFormat>,
    /// The cell, or none for headings and lines.
    pub data: Option<CellRef>,
    pub selected: bool,
    /// The owning window's state flag.
    pub enabled: bool,
}

impl OwnerDrawInfo {
    /// A zeroed `OwnerDrawInfo`.
    pub fn empty() -> Self {
        OwnerDrawInfo {
            grid: 0,
            col: 0,
            row: 0,
            rect: Rect::new(0, 0, 0, 0),
            clip: None,
            cell_area: Rect::new(0, 0, 0, 0),
            buffer: None,
            dc: None,
            format: None,
            data: None,
            selected: false,
            enabled: false,
        }
    }
}

/// The owner-draw messages `Paint` sends to the target set with
/// `SetOwnerDrawNotification` (`{type, grid, &OwnerDrawInfo, 0}`): when the
/// target's `DoMessage` returns true the grid draws the default.
pub mod owner_draw {
    /// A vertical grid line (`Paint`, -92775248).
    // const initialiser: `as` is the only conversion available in a const context.
    #[allow(clippy::cast_sign_loss)]
    pub const VERTICAL_LINE: u32 = -92775248i32 as u32;
    /// A horizontal grid line (`Paint`, -92775247).
    // const initialiser: `as` is the only conversion available in a const context.
    #[allow(clippy::cast_sign_loss)]
    pub const HORIZONTAL_LINE: u32 = -92775247i32 as u32;
    /// A cell (`Paint`, -92775246).
    // const initialiser: `as` is the only conversion available in a const context.
    #[allow(clippy::cast_sign_loss)]
    pub const CELL: u32 = -92775246i32 as u32;
}
