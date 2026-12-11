//! Grid window data and small helpers shared across this module: the invalidation idiom, the notification send, the timer used for double-click detection, and the window manager calls behind the non-virtual window helpers.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use framework::math::Rect;

use crate::draw::BufferInterface;
use crate::message::{Message, WinPayload};
use crate::rz::{self, MessageTarget};
use crate::win::WinRef;

use super::WinGridInterface;
use super::matrix::SparseMatrix;
use super::types::{CellCoordinates, CellFormat, CellFormatExtra, CellRef, ExtraSlot};
use framework::cast::*;

/// A timer as the grid uses it (`click_timer`): `{units, start ticks, accumulated}`. Start 0 means
/// stopped (the running check tests it); ticks come from the platform clock on the Mac, and from
/// `rz::clock_ms` here.
#[derive(Clone, Copy, Debug)]
pub struct Timer {
    /// Timer unit codes: 3 for microseconds, 4 for milliseconds, 5 for seconds, 6 for minutes.
    units: u32,
    start: u64,
    accumulated: u64,
}

impl Timer {
    /// Creates a timer in the given units, with its start time and accumulated time both at 0.
    pub fn new(units: u32) -> Self {
        Timer { units, start: 0, accumulated: 0 }
    }

    /// Resets the timer to stopped, with no accumulated time.
    pub fn reset(&mut self) {
        self.start = 0;
        self.accumulated = 0;
    }

    /// Restarts the timer from now, clearing any accumulated time.
    pub fn restart(&mut self) {
        self.start = u64::from(rz::ticks_ms());
        self.accumulated = 0;
    }

    /// Reports whether the timer is running, i.e. its start time is non-zero.
    pub fn is_timer_running(&self) -> bool {
        self.start != 0
    }

    /// Returns the accumulated time plus the currently running interval, in the timer's units. Returns 0 for units outside 3..6.
    pub fn get_elapsed_time(&self) -> u32 {
        let mut e = self.accumulated;
        if self.start != 0 {
            e = e.wrapping_sub(self.start).wrapping_add(u64::from(rz::ticks_ms()));
        }
        let v = match self.units {
            3 => e.wrapping_mul(1000),
            4 => e,
            5 => e / 1000,
            6 => e / 60000,
            _ => 0,
        };
        v.trunc::<u32>()
    }
}

/// The `{area, col, row}` records the mouse handlers keep (`last_click`, `last_hover`) and send by
/// pointer in the click / hover notifications.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HitInfo {
    /// A [`super::hit`] value.
    pub area: i32,
    pub col: i32,
    pub row: i32,
}

/// An element of the cell-window set (held in `cell_windows`, ordered by the window pointer): the
/// window and the cell it sits in.
#[derive(Clone)]
pub struct WindowCell {
    /// `CellData::type` (always 1)
    pub cell_type: i32,
    pub col: i32,
    pub row: i32,
    pub win: WinRef,
}

/// The grid's own data.
pub struct WinGridData {
    pub(super) st: RefCell<WinGridDataState>,
    /// Background bitmap (tiled).
    pub(super) background_bitmap: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Owner-draw target (a message target).
    pub(super) owner_draw: RefCell<Option<Rc<dyn MessageTarget>>>,
    /// Double-click timer.
    pub(super) click_timer: RefCell<Timer>,
    /// A list of cell coordinates (front first; the size is stored separately).
    pub(super) selection: RefCell<Vec<CellCoordinates>>,
    /// Column formats (cells at row 0).
    pub(super) col_formats: RefCell<SparseMatrix<CellFormatExtra>>,
    /// Row formats (cells at column 0).
    pub(super) row_formats: RefCell<SparseMatrix<CellFormatExtra>>,
    /// The cells.
    pub(super) cells: RefCell<SparseMatrix<Option<CellRef>>>,
    /// The default cell format (its font is the default font).
    pub(super) default_format: RefCell<CellFormat>,
    /// The cell windows, by window.
    pub(super) cell_windows: RefCell<BTreeMap<u64, WindowCell>>,
    /// A map of row extra data.
    pub(super) row_extra: RefCell<BTreeMap<u32, ExtraSlot>>,
    /// The map from column number to extra data for that column.
    pub(super) col_extra: RefCell<BTreeMap<u32, ExtraSlot>>,
    /// Data attached to the grid as a whole.
    pub(super) extra_data: RefCell<ExtraSlot>,
    /// The vertical scrollbar window.
    pub(super) vscroll: RefCell<Option<WinRef>>,
    /// The horizontal scrollbar window.
    pub(super) hscroll: RefCell<Option<WinRef>>,
    /// The image used for the vertical scrollbar.
    pub(super) vscroll_image: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// The image used for the horizontal scrollbar.
    pub(super) hscroll_image: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// A map from column number to column heading text.
    pub(super) col_headings: RefCell<BTreeMap<u32, String>>,
    /// A map from row number to row heading text.
    pub(super) row_headings: RefCell<BTreeMap<u32, String>>,
    /// The format used for headings.
    pub(super) heading_format: RefCell<CellFormat>,
}

/// Plain-data state of [`WinGridData`]: scalar and collection fields kept in one `Send + Sync` value behind a single `RefCell`.
pub(super) struct WinGridDataState {
    /// Grid flags ([`super::grid_flag`]).
    pub(super) flags: u32,
    /// The current language, taken from the language manager at init (1 without one); never read.
    pub(super) language: u32,
    /// Whether the layout must be recalculated before painting.
    pub(super) needs_recalc: bool,
    /// Nesting depth of paused recalculations (recalculating all does nothing while above 0).
    pub(super) pause_count: i32,
    /// Set when an invalidate of this grid and its parents is pending; cleared when painting.
    pub(super) invalidate_pending: bool,
    /// Window gutters (left, top, right, bottom).
    pub(super) gutters: [i32; 4],
    /// Cell gutters (left, top, right, bottom).
    pub(super) cell_gutters: [i32; 4],
    /// Column header height.
    pub(super) col_header_height: i32,
    /// Row header width.
    pub(super) row_header_width: i32,
    /// Size of the grid area.
    pub(super) grid_size: (i32, i32),
    /// Size of the cell area.
    pub(super) cell_area_size: (i32, i32),
    pub(super) first_col: i32,
    pub(super) first_row: i32,
    /// Visible columns (fractional).
    pub(super) visible_cols: f32,
    /// Visible rows (fractional).
    pub(super) visible_rows: f32,
    /// Column limit (-1 / 0 = none).
    pub(super) col_limit: i32,
    /// Row limit (-1 / 0 = none).
    pub(super) row_limit: i32,
    pub(super) default_col_width: i32,
    pub(super) default_row_height: i32,
    /// Outline colour (native).
    pub(super) outline_color: u32,
    /// Vertical grid line colour (0x40000000 = none).
    pub(super) vline_color: u32,
    /// Horizontal grid line colour.
    pub(super) hline_color: u32,
    /// Vertical grid line thickness.
    pub(super) vline_thickness: u32,
    /// Horizontal grid line thickness.
    pub(super) hline_thickness: u32,
    /// The most recently added cell.
    pub(super) last_added: (i32, i32),
    /// Extra-data mode (1 pointers, 2 objects).
    pub(super) extra_data_mode: i32,
    /// Selection rule (0 by column, 1 by row, others by cell).
    pub(super) selection_rule: i32,
    /// Maximum selection count.
    pub(super) max_selection: i32,
    pub(super) default_text_alignment: i32,
    /// Last click {area, col, row}.
    pub(super) last_click: HitInfo,
    /// Last hover {area, col, row}.
    pub(super) last_hover: HitInfo,
    /// The vertical image rectangle (zeroed by the constructor, never written).
    pub(super) vscroll_image_rect: Rect,
    /// The horizontal image rectangle (zeroed, never written).
    pub(super) hscroll_image_rect: Rect,
    /// Sound IDs, set when a sound is assigned and used when it is played.
    pub(super) sound_ids: [u32; 3],
}

impl WinGridData {
    /// Reads plain state through a short-lived shared borrow.
    pub(super) fn rd<R>(&self, f: impl FnOnce(&WinGridDataState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Updates plain state through a short-lived exclusive borrow.
    pub(super) fn upd<R>(&self, f: impl FnOnce(&mut WinGridDataState) -> R) -> R {
        f(&mut self.st.borrow_mut())
    }
}

impl WinGridData {
    /// Creates a grid window with the given flags. The underlying window base is built by the caller.
    pub fn new(flags: u32) -> Self {
        WinGridData {
            st: RefCell::new(WinGridDataState {
                flags: flags,
                language: 0,
                needs_recalc: true,
                pause_count: 0,
                invalidate_pending: false,
                gutters: [5, 5, 5, 5],
                cell_gutters: [1, 1, 1, 1],
                col_header_height: 20,
                row_header_width: 80,
                grid_size: (1, 1),
                cell_area_size: (1, 1),
                first_col: 0,
                first_row: 0,
                visible_cols: 1.0,
                visible_rows: 1.0,
                col_limit: -1,
                row_limit: -1,
                default_col_width: 100,
                default_row_height: 20,
                outline_color: 0,
                vline_color: 0,
                hline_color: 0,
                vline_thickness: 1,
                hline_thickness: 1,
                last_added: (-1, -1),
                extra_data_mode: 0,
                selection_rule: 1,
                max_selection: i32::MAX,
                default_text_alignment: 2,
                last_click: HitInfo { area: 0, col: -1, row: -1 },
                last_hover: HitInfo { area: 0, col: -1, row: -1 },
                vscroll_image_rect: Rect::new(0, 0, 0, 0),
                hscroll_image_rect: Rect::new(0, 0, 0, 0),
                sound_ids: [0; 3],
            }),
            background_bitmap: RefCell::new(None),
            owner_draw: RefCell::new(None),
            click_timer: RefCell::new(Timer::new(4)),
            selection: RefCell::new(Vec::new()),
            col_formats: RefCell::new(SparseMatrix::new()),
            row_formats: RefCell::new(SparseMatrix::new()),
            cells: RefCell::new(SparseMatrix::new()),
            default_format: RefCell::new(CellFormat::default()),
            cell_windows: RefCell::new(BTreeMap::new()),
            row_extra: RefCell::new(BTreeMap::new()),
            col_extra: RefCell::new(BTreeMap::new()),
            extra_data: RefCell::new(None),
            vscroll: RefCell::new(None),
            hscroll: RefCell::new(None),
            vscroll_image: RefCell::new(None),
            hscroll_image: RefCell::new(None),
            col_headings: RefCell::new(BTreeMap::new()),
            row_headings: RefCell::new(BTreeMap::new()),
            heading_format: RefCell::new(CellFormat::default()),
        }
    }

    // -----------------------------------------------------------------
    // Read access for code outside the class (tests, derived classes).
    // -----------------------------------------------------------------

    pub fn flags(&self) -> u32 {
        self.rd(|s| s.flags)
    }
    pub fn language(&self) -> u32 {
        self.rd(|s| s.language)
    }
    pub fn needs_recalc(&self) -> bool {
        self.rd(|s| s.needs_recalc)
    }
    pub fn invalidate_pending(&self) -> bool {
        self.rd(|s| s.invalidate_pending)
    }
    pub fn pause_count(&self) -> i32 {
        self.rd(|s| s.pause_count)
    }
    pub fn grid_size(&self) -> (i32, i32) {
        self.rd(|s| s.grid_size)
    }
    pub fn cell_area_size(&self) -> (i32, i32) {
        self.rd(|s| s.cell_area_size)
    }
    pub fn last_click(&self) -> HitInfo {
        self.rd(|s| s.last_click)
    }
    pub fn last_hover(&self) -> HitInfo {
        self.rd(|s| s.last_hover)
    }
    pub fn extra_data_mode(&self) -> i32 {
        self.rd(|s| s.extra_data_mode)
    }
    /// The selection list, front first.
    pub fn selection_list(&self) -> Vec<CellCoordinates> {
        self.selection.borrow().clone()
    }
    pub fn vertical_scrollbar(&self) -> Option<WinRef> {
        self.vscroll.borrow().clone()
    }
    pub fn horizontal_scrollbar(&self) -> Option<WinRef> {
        self.hscroll.borrow().clone()
    }
    /// The cell windows in set order, as `(window, col, row)`.
    pub fn cell_window_list(&self) -> Vec<(WinRef, i32, i32)> {
        self.cell_windows.borrow().values().map(|c| (c.win.clone(), c.col, c.row)).collect()
    }
    /// A copy of the default format.
    pub fn default_format(&self) -> CellFormat {
        self.default_format.borrow().clone()
    }
    /// A copy of the heading format.
    pub fn heading_format(&self) -> CellFormat {
        self.heading_format.borrow().clone()
    }
    pub fn sound_ids(&self) -> [u32; 3] {
        self.rd(|s| s.sound_ids)
    }
    /// The column headings map, read without inserting new entries.
    pub fn column_headings(&self) -> BTreeMap<u32, String> {
        self.col_headings.borrow().clone()
    }
    /// The row headings map.
    pub fn row_headings(&self) -> BTreeMap<u32, String> {
        self.row_headings.borrow().clone()
    }

    // -----------------------------------------------------------------
    // Idioms the original inlines everywhere.
    // -----------------------------------------------------------------

    /// Requests a repaint of this window and its parents, but only once: if a repaint is already pending, nothing happens.
    pub(super) fn invalidate(&self, this: &dyn WinGridInterface) {
        if !self.rd(|s| s.invalidate_pending) {
            self.upd(|s| s.invalidate_pending = true);
            this.invalidate_self_and_parents();
        }
    }

    /// `needsRecalc = 1;` then [`invalidate`](Self::invalidate).
    pub(super) fn recalc_and_invalidate(&self, this: &dyn WinGridInterface) {
        self.upd(|s| s.needs_recalc = true);
        self.invalidate(this);
    }

    /// Sends the message to the notification target, doing nothing when there is no target. The window send rejects invalid windows.
    pub(super) fn notify(&self, this: &dyn WinGridInterface, m: &mut Message) -> bool {
        match this.win().notification_target() {
            Some(t) => this.send_msg(&t, m),
            None => false,
        }
    }

    /// Sends a notification to the notification target, with a type and three parameters (p1, p2,
    /// p3).
    pub(super) fn notify5(
        &self,
        this: &dyn WinGridInterface,
        msg_type: u32,
        p1: u64,
        p2: u64,
        p3: u64,
        obj: Option<WinPayload>,
    ) -> bool {
        let mut m = Message::new(msg_type, p1, p2, p3);
        if let Some(p) = obj {
            m = m.with_payload(p);
        }
        match this.win().notification_target() {
            Some(t) => this.send_msg(&t, &mut m),
            None => false,
        }
    }
}

/// Returns whether this window currently holds mouse capture, as reported by the window manager.
pub(super) fn am_capturing(this: &dyn WinGridInterface) -> bool {
    match this.win().wm() {
        Some(m) => m.get_capture().is_some_and(|c| c.win().handle() == this.win().handle()),
        None => false,
    }
}

/// Asks the window manager to make this window the capture window.
pub(super) fn set_capture(this: &dyn WinGridInterface) -> bool {
    match (this.win().wm(), this.win().this()) {
        (Some(m), Some(me)) => m.set_capture(Some(&me)),
        _ => false,
    }
}

/// Asks the window manager to release capture from this window.
pub(super) fn release_capture(this: &dyn WinGridInterface) -> bool {
    match (this.win().wm(), this.win().this()) {
        (Some(m), Some(me)) => m.release_capture(Some(&me)),
        _ => false,
    }
}

/// Returns the window currently holding focus, as reported by the window manager.
pub(super) fn get_focus(this: &dyn WinGridInterface) -> Option<WinRef> {
    this.win().wm().and_then(|m| m.get_focus())
}

/// Makes the given window the focus target, but only when the window manager knows that window.
pub(super) fn set_focus_to(this: &dyn WinGridInterface, w: Option<&WinRef>) -> bool {
    let Some(m) = this.win().wm() else { return false };
    if !m.is_window_valid(w) {
        return false;
    }
    m.set_focus(w);
    true
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<WinGridDataState>();
    }

    #[test]
    fn default_state_matches_constructor() {
        let g = WinGridData::new(0x10);
        assert_eq!(g.rd(|s| s.flags), 0x10);
        assert!(g.rd(|s| s.needs_recalc));
        assert_eq!(g.rd(|s| s.gutters), [5, 5, 5, 5]);
        assert_eq!(g.rd(|s| s.grid_size), (1, 1));
        assert_eq!(g.rd(|s| s.col_limit), -1);
    }

    #[test]
    fn accessors_round_trip_without_double_borrow() {
        let g = WinGridData::new(0);
        g.upd(|s| s.first_col = 3);
        let first = g.rd(|s| s.first_col);
        g.upd(|s| s.first_row = first + 1);
        assert_eq!((g.rd(|s| s.first_col), g.rd(|s| s.first_row)), (3, 4));
        let old = g.upd(|s| std::mem::replace(&mut s.pause_count, 2));
        assert_eq!((old, g.rd(|s| s.pause_count)), (0, 2));
    }
}
