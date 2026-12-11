//! Tabbed folder strip: a `WinFolders` keeps the folder list (name and ID) and lays it out in rows of tabs.
//! `RecalcTabs` deletes the old rows, measures each folder (text width + twice the edge width + 10), and creates `ceil(total / width)` rows (at least one) of `WinFolderRow` children. Folders are handed out round robin: a full row passes the folder on, and past the last row a new row is made. Every row is stretched to the full width, and the strip height is `rows * (image height - 4) + 4`.
//! `Paint` stacks the rows from the last one (at y 0) to the first (at the bottom), each overlapping the previous by 4 pixels, and paints them.
//! `WinFolderRow` draws its tabs from the outline image: the left half is a normal tab and the right half a selected one. Each tab is a left edge, a tiled middle and a right edge, the edge being `max(half / 8, 4)` wide. The selected tab is drawn last and is 2 pixels wider on each side that is not the strip's end. The name is centred in the tab with `DrawTextParagraph`.
//! A click selects the tab under the cursor and forwards the event to the parent folders window as a type-7 message in its coordinates. The folders window then clears the other rows' selections, moves the clicked row to the front of its list (the bottom of the strip), and sends notification `{3, 0xE87111BE (-395243074), GetID(), 0}`.
//! Both classes use the interface as their primary base and the window base at offset 8, so field offsets below are relative to the object.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::math::Rect;
use framework::variant::VariantValue;

use super::value_support as vs;
use crate::com::{self, WinObject};
use crate::draw::{BufferInterface, FontInterface};
use crate::flags::SORTABLE;
use crate::ids;
use crate::message::msg;
use crate::script_props::{self, ScriptParam};
use crate::services;
use crate::win::{self, WinInterface, WinRef, Window, base};
use framework::cast::*;

/// Registers the folders class with the COM director under its class ID, created via `CreateWinFolders`.
pub const CLSID_GZWIN_FOLDERS: u32 = ids::CLSID_GZWIN_FOLDERS;
/// The interface lookup accepts the folders interface ID that the UI script layer requests.
pub const IID_IGZWINFOLDERS: u32 = ids::IID_IGZWINFOLDERS;
/// The interface lookup accepts the folder row interface ID.
pub const IID_IGZWINFOLDERROW: u32 = ids::IID_IGZWINFOLDERROW;

/// A left mouse-down sends notification type 3 with `NOTIFY_FOLDER_SELECTED` and this object's ID.
pub const NOTIFY_FOLDER_SELECTED: u32 = 0xE871_11BE;
/// Init (both classes): `WCM()->SystemBMP(0xE8963EDF)` when no outline image is set.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_wrap)]
pub const SYS_BMP_OUTLINE: i32 = 0xE896_3EDFu32 as i32;
/// When no font is set, the default system font is applied during init, but only when the font and window-manager services are available.
pub const SYS_FONT_DEFAULT: i32 = 0x6896_3C4C;
/// When no font is set, `Init` acquires the default tab font (ID 9, size 15, flags 0, 0, 1) from the font system.
pub const ROW_FONT_ID: i32 = 9;
pub const ROW_FONT_SIZE: u32 = 15;
/// The default area is (16, 16) to (32, 32).
pub const DEFAULT_AREA: Rect = Rect { left: 16, top: 16, right: 32, bottom: 32 };
/// Tab metrics: the edge is `max(half width >> 3, 4)`; a tab is its string
/// width + 2 edges + 10 (`AddTab`, `CanThisTabBeAdded`, `RecalcTabs`).
pub const MIN_EDGE: u32 = 4;
pub const TAB_PADDING: i32 = 10;
/// Rows overlap by 4 pixels (`Paint`, `OnMouseDownL`, `RecalcTabs`' `SetH`).
pub const ROW_OVERLAP: i32 = 4;
/// `DrawTab`: the selected tab reaches 2 pixels past its rect on the sides
/// that are not the ends of the strip.
pub const SELECTED_EXTENSION: i32 = 2;
/// `DrawTab`: `DrawTextParagraph`(…, 1, 0x8000000, 0x8000000, 0, 0).
pub const TEXT_ALIGN: i32 = 1;
pub const TEXT_COLOR: u32 = 0x0800_0000;
pub const TEXT_FLAGS: u32 = 0x0800_0000;
/// The row constructor (inlined in `RecalcTabs`) stores 5 in `field_0x180`; nothing reads it.
pub const ROW_FIELD_0X180: i32 = 5;

/// tFolderTab (0x40 bytes): an EngineString name, an IntRect (the tab's place in
/// its row; left / right are what the hit test and layout use) and an ID.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderTab {
    /// A string.
    pub name: String,
    /// A rectangle (the list in `WinFolders` leaves it unset; 0 here).
    pub rect: Rect,
    pub id: u32,
}

/// `max(half >> 3, 4)` with the unsigned compare the binary makes (`cmovbe`).
fn edge_width(half: u32) -> u32 {
    let e = half >> 3;
    if e <= MIN_EDGE { MIN_EDGE } else { e }
}

// ---------------------------------------------------------------------------
// WinFolderRow
// ---------------------------------------------------------------------------

/// The WinFolderRow data (object offsets; the Window is at +8).
/// The plain-data scalar state of [`WinFolderRow`], kept in one `Copy` cell so reads and writes never hold a borrow.
#[derive(Clone, Copy)]
struct FolderRowState {
    /// Half the image width (`shrl`).
    half_width: u32,
    /// The image height.
    bmp_height: i32,
    /// Set to 5 by the constructor and never read.
    field_0x180: i32,
    /// Set to -1 by the constructor.
    selection: i32,
    /// The number of tabs added by `add_tab`.
    tab_count: i32,
}

const _: fn() = || {
    fn assert<T: Send + Sync>() {}
    assert::<FolderRowState>();
};

pub struct WinFolderRow {
    pub win: Window,
    /// The outline image (a new reference is taken).
    outline_bmp: RefCell<Option<Rc<dyn BufferInterface>>>,
    st: Cell<FolderRowState>,
    /// A list of tabs.
    tabs: RefCell<Vec<FolderTab>>,
    /// The font (a new reference is taken).
    font: RefCell<Option<Rc<dyn FontInterface>>>,
}

impl WinFolderRow {
    /// Applies `f` to the scalar state and stores the result.
    fn upd(&self, f: impl FnOnce(&mut FolderRowState)) {
        let mut v = self.st.get();
        f(&mut v);
        self.st.set(v);
    }

    /// Builds a fresh row with empty tab storage, fields at their initial values, and no selection.
    pub fn construct() -> WinFolderRow {
        WinFolderRow {
            win: Window::new(),
            outline_bmp: RefCell::new(None),
            st: Cell::new(FolderRowState {
                half_width: 0,
                bmp_height: 0,
                field_0x180: ROW_FIELD_0X180,
                selection: -1,
                tab_count: 0,
            }),
            tabs: RefCell::new(Vec::new()),
            font: RefCell::new(None),
        }
    }

    /// `new WinFolderRow`.
    pub fn new() -> Rc<WinFolderRow> {
        win::finish_new(Self::construct())
    }

    /// The tabs, in order.
    pub fn tabs(&self) -> Vec<FolderTab> {
        self.tabs.borrow().clone()
    }
    pub fn tab_count(&self) -> i32 {
        self.st.get().tab_count
    }
    pub fn outline_bmp(&self) -> Option<Rc<dyn BufferInterface>> {
        self.outline_bmp.borrow().clone()
    }
    pub fn outline_metrics(&self) -> (u32, i32) {
        (self.st.get().half_width, self.st.get().bmp_height)
    }
    pub fn font(&self) -> Option<Rc<dyn FontInterface>> {
        self.font.borrow().clone()
    }
    /// `field_0x180`, the field the constructor sets and nothing reads.
    pub fn field_0x180(&self) -> i32 {
        self.st.get().field_0x180
    }

    /// The sum of the tab widths (`right - left` over the list), as
    /// `AddTab`, `CanThisTabBeAdded` and `StretchToFit` add it up.
    fn used_width(&self) -> i32 {
        self.tabs.borrow().iter().fold(0i32, |a, t| a.wrapping_add(t.rect.right).wrapping_sub(t.rect.left))
    }

    /// Setting the outline image does nothing if it is the same image. Otherwise the new image is retained, the old one released, and the tab half-width and height are taken from the new image (zero if there is none).
    pub fn set_outline_bmp(&self, bmp: Option<Rc<dyn BufferInterface>>) {
        let same = match (&*self.outline_bmp.borrow(), &bmp) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = std::mem::replace(&mut *self.outline_bmp.borrow_mut(), bmp);
        drop(old);
        let cur = self.outline_bmp.borrow().clone();
        if let Some(b) = cur {
            self.upd(|state| state.half_width = b.width() >> 1);
            self.upd(|state| state.bmp_height = b.height().cast_signed());
        } else {
            self.upd(|state| state.half_width = 0);
            self.upd(|state| state.bmp_height = 0);
        }
    }

    /// Draws one tab. The source is the left half of the outline image, or the right half when selected. A selected tab extends 2 pixels further left unless it is first, and 2 pixels further right unless it is last.
    /// The left edge, a tiled middle and the right edge are drawn across the tab area. With a font, the name is centred vertically, at `(height - char height) / 2`, via `DrawTextParagraph` onto the target buffer.
    pub fn draw_tab(&self, tab: &FolderTab, selected: bool, first: bool, last: bool) {
        let half = self.st.get().half_width;
        let e = edge_width(half).cast_signed();
        let left_ext = if selected { (i32::from(first)) * 2 - SELECTED_EXTENSION } else { 0 };
        let right_ext = if selected { if last { 0 } else { SELECTED_EXTENSION } } else { 0 };
        let h = self.st.get().bmp_height;
        let mut src = Rect::new(0, 0, e, h);
        let l0 = tab.rect.left.wrapping_add(left_ext);
        let r0 = l0.wrapping_add(e);
        if selected {
            src = Rect::new(half.cast_signed(), 0, (half.cast_signed()).wrapping_add(e), h);
        }
        let a = self.win.area_to_draw_to();
        // `outline_bmp` is used without checks; without a draw context or an image there is nothing
        // to blit here.
        let dc = self.win.draw_context_ref();
        let bmp = self.outline_bmp.borrow().clone();
        let dst = Rect::new(l0.wrapping_add(a.left), a.top, r0.wrapping_add(a.left), h.wrapping_add(a.top));
        if let (Some(dc), Some(b)) = (dc.as_ref(), bmp.as_ref()) {
            dc.blt(b, &src, &dst);
        }
        src.left = src.left.wrapping_add(e);
        src.right = src.right.wrapping_add(e);
        let ml = left_ext.wrapping_add(e).wrapping_add(tab.rect.left);
        let mr = right_ext.wrapping_sub(e).wrapping_add(tab.rect.right);
        let dst = Rect::new(ml.wrapping_add(a.left), a.top, mr.wrapping_add(a.left), h.wrapping_add(a.top));
        if let (Some(dc), Some(b)) = (dc.as_ref(), bmp.as_ref()) {
            dc.blt_tiled(b, &src, &dst, 0, 0);
        }
        let d = (half.cast_signed()).wrapping_sub(e.wrapping_mul(2));
        src.left = src.left.wrapping_add(d);
        src.right = src.right.wrapping_add(d);
        let rr = right_ext.wrapping_add(tab.rect.right);
        let dst =
            Rect::new(rr.wrapping_sub(e).wrapping_add(a.left), a.top, rr.wrapping_add(a.left), h.wrapping_add(a.top));
        if let (Some(dc), Some(b)) = (dc.as_ref(), bmp.as_ref()) {
            dc.blt(b, &src, &dst);
        }
        let font = self.font.borrow().clone();
        let Some(font) = font else { return };
        let mut r = tab.rect;
        let span = r.bottom.wrapping_sub(r.top).wrapping_sub(font.char_height(&[]));
        r.left = r.left.wrapping_add(a.left);
        r.right = r.right.wrapping_add(a.left);
        r.top = (span / 2).wrapping_add(tab.rect.top).wrapping_add(a.top);
        r.bottom = tab.rect.bottom.wrapping_add(a.top);
        // The buffer drawn to (`buffer_to_draw_to_ref`) is used without a check in the original.
        if let Some(target) = self.win.buffer_to_draw_to_ref() {
            font.draw_text_paragraph(&target, &r, tab.name.as_bytes(), TEXT_ALIGN, TEXT_COLOR, TEXT_FLAGS, None, None);
        }
    }
}

impl WinInterface for WinFolderRow {
    // Interface lookup checks the row interface ID first, then falls back to the base window's interfaces.
    crate::win_interface_ids! { WinFolderRow { dyn WinFolderRowInterface } }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::FolderRow(self))
    }
    crate::impl_win_plumbing!(win);

    /// Initialises the base window first and ignores its result. Without a font, acquires the default tab font. Without an image, takes the system outline image and stores it directly, with half-width and height. Always returns true.
    fn init(&self) -> bool {
        base::init(self);
        if self.font.borrow().is_none() {
            // GetSystemService(0x20673960, 0x673960) is dereferenced
            // without a check in the original.
            let f = services::font_sys().and_then(|fs| fs.font_acquire_by_id(ROW_FONT_ID, ROW_FONT_SIZE, 0, 0, true));
            *self.font.borrow_mut() = f;
        }
        if self.outline_bmp.borrow().is_none() {
            // WCM() without a check in the original.
            let b = services::wcm().and_then(|m| m.system_bmp(SYS_BMP_OUTLINE));
            *self.outline_bmp.borrow_mut() = b.clone();
            if let Some(b) = b {
                self.upd(|state| state.half_width = b.width() >> 1);
                self.upd(|state| state.bmp_height = b.height().cast_signed());
            }
        }
        true
    }

    /// Shutdown releases the image and font, then shuts down the base window.
    fn shutdown(&self) -> bool {
        let b = self.outline_bmp.borrow_mut().take();
        drop(b);
        let f = self.font.borrow_mut().take();
        drop(f);
        base::shutdown(self)
    }

    /// Paints the unselected tabs in order from first to last, then paints the selected tab on top.
    fn on_paint(&self) -> bool {
        let tabs = self.tabs.borrow().clone();
        if tabs.is_empty() {
            return true;
        }
        let last = self.st.get().tab_count.wrapping_sub(1);
        let sel = self.st.get().selection;
        let mut selected: Option<&FolderTab> = None;
        for (i, t) in tabs.iter().enumerate() {
            let i = i.trunc::<i32>();
            if i == sel {
                selected = Some(t);
            } else {
                self.draw_tab(t, false, i == 0, last == i);
            }
        }
        if let Some(t) = selected {
            let sel = self.st.get().selection;
            self.draw_tab(t, true, sel == 0, sel == last);
        }
        true
    }
    /// Only in Avenue (live play): the paint is pure. Hashes everything it reads: the tabs (name, rectangle,
    /// id), the selection, the tab count, the outline image with its cell size and the font.
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        use crate::controls::paint_hash;
        use std::hash::Hash;
        let st = self.st.get();
        (st.half_width, st.bmp_height, st.field_0x180, st.selection, st.tab_count).hash(h);
        for t in self.tabs.borrow().iter() {
            (&t.name, t.id).hash(h);
            paint_hash::rect(&t.rect, h);
        }
        self.tabs.borrow().len().hash(h);
        paint_hash::buffer(self.outline_bmp.borrow().as_ref(), h);
        paint_hash::font(self.font.borrow().as_ref(), h);
        true
    }

    /// A left click selects the first tab whose horizontal span contains x. The point is converted to parent window coordinates and forwarded to the parent as a type-7 message, and the parent's result is returned.
    fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        let hit = self.tabs.borrow().iter().position(|t| t.rect.left <= x && t.rect.right >= x);
        if let Some(i) = hit {
            self.upd(|state| state.selection = i.trunc::<i32>());
        }
        let parent = self.win.parent();
        let (mut px, mut py) = (x, y);
        self.window_to_window_coordinates(parent.as_ref(), &mut px, &mut py);
        match parent {
            Some(p) => self.send_msg5(
                &p,
                msg::MOUSE_DOWN_L,
                i64::from(px).cast_unsigned(),
                i64::from(py).cast_unsigned(),
                u64::from(flags),
            ),
            None => false,
        }
    }
}

/// The row's primary interface, `WinFolderRowInterface`. Init, Shutdown, `Paint` and `OnMouseDownL`
/// are the window overrides, reached here through `WinInterface`.
pub trait WinFolderRowInterface: WinInterface {
    /// Reports whether a tab with the given name can be added (`can_this_tab_be_added`).
    fn can_this_tab_be_added(&self, name: &str) -> bool;
    /// Adds a tab with the given name and id (`add_tab`).
    fn add_tab(&self, name: &str, id: u32) -> bool;
    /// Stretches the tabs to fit (`stretch_to_fit`).
    fn stretch_to_fit(&self) -> bool;
    /// Sets the font (`set_font`).
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>);
    /// Clears the selection (`clear_selection`).
    fn clear_selection(&self);
    /// Gets the selection (`get_selection`).
    fn get_selection(&self) -> i32;
    /// Gets the name of the selected tab (`get_selected_tab_name`).
    fn get_selected_tab_name(&self) -> Option<String>;
    /// Gets the id of the selected tab (`get_selected_tab_id`).
    fn get_selected_tab_id(&self) -> Option<u32>;
    /// Selects the tab with the given name (`select_tab_by_name`).
    fn select_tab_by_name(&self, name: &str) -> bool;
    /// Selects the tab with the given id (`select_tab_by_id`).
    fn select_tab_by_id(&self, id: u32) -> bool;
}
framework::interface_id!(dyn WinFolderRowInterface = IID_IGZWINFOLDERROW);

impl WinFolderRowInterface for WinFolderRow {
    /// A name at least as wide as the row fits only an empty row. Otherwise the existing tab widths plus the new tab's width (text width + two edges + 10) must not exceed the row width. The font is used without a check.
    fn can_this_tab_be_added(&self, name: &str) -> bool {
        let w = self.get_w();
        let sw = self.font.borrow().as_ref().map_or(0, |f| f.get_string_width(name.as_bytes()));
        if sw >= w && self.st.get().tab_count == 0 {
            return true;
        }
        let e = edge_width(self.st.get().half_width).cast_signed();
        let used = self.used_width();
        sw.wrapping_add(e.wrapping_mul(2)).wrapping_add(used).wrapping_add(TAB_PADDING) <= w
    }

    /// Adds a tab after the existing ones, starting at their total width and spanning the full image height. Fails without a font, or if the tab would extend past the row width. On success the tab is stored, the count increases, and it returns true.
    fn add_tab(&self, name: &str, id: u32) -> bool {
        let font = self.font.borrow().clone();
        let Some(font) = font else { return false };
        let used = self.used_width();
        let e = edge_width(self.st.get().half_width).cast_signed();
        let sw = font.get_string_width(name.as_bytes());
        let right = sw.wrapping_add(e.wrapping_mul(2).wrapping_add(used)).wrapping_add(TAB_PADDING);
        let rect = Rect::new(used, 0, right, self.st.get().bmp_height);
        if right > self.get_w() {
            return false;
        }
        self.tabs.borrow_mut().push(FolderTab { name: name.to_string(), rect, id });
        self.upd(|state| state.tab_count = self.st.get().tab_count.wrapping_add(1));
        true
    }

    /// Widens the tabs to fill the row. While the total tab width is below the row width and tabs exist, one tab at a time (round robin from the first) grows by a pixel and the tabs after it shift right by one.
    fn stretch_to_fit(&self) -> bool {
        let mut total = self.used_width().cast_unsigned();
        let mut k = 0usize;
        loop {
            let w = self.get_w().cast_unsigned();
            if total >= w {
                return true;
            }
            let mut tabs = self.tabs.borrow_mut();
            if k >= tabs.len() {
                return true;
            }
            tabs[k].rect.right = tabs[k].rect.right.wrapping_add(1);
            for t in tabs.iter_mut().skip(k + 1) {
                t.rect.left = t.rect.left.wrapping_add(1);
                t.rect.right = t.rect.right.wrapping_add(1);
            }
            total = total.wrapping_add(1);
            k += 1;
            if k >= tabs.len() {
                k = 0;
            }
        }
    }

    /// Setting the same font does nothing. Otherwise the new font is retained and the old one released.
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) {
        let same = match (&*self.font.borrow(), &font) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = std::mem::replace(&mut *self.font.borrow_mut(), font);
        drop(old);
    }

    /// Clears the selection by setting it to -1.
    fn clear_selection(&self) {
        self.upd(|state| state.selection = -1);
    }

    fn get_selection(&self) -> i32 {
        self.st.get().selection
    }

    /// Returns the selected tab's name, or none if nothing is selected. The lookup walks from the head to the selection index; the selection is always a valid index, so there is no end check.
    fn get_selected_tab_name(&self) -> Option<String> {
        let sel = self.st.get().selection;
        if sel < 0 {
            return None;
        }
        self.tabs.borrow().get(sel.wrap::<usize>()).map(|t| t.name.clone())
    }

    /// Returns the selected tab's ID, or none if nothing is selected.
    fn get_selected_tab_id(&self) -> Option<u32> {
        let sel = self.st.get().selection;
        if sel < 0 {
            return None;
        }
        self.tabs.borrow().get(sel.wrap::<usize>()).map(|t| t.id)
    }

    /// Selects the first tab whose name matches exactly (case-sensitive). Returns false and keeps the current selection if none matches.
    fn select_tab_by_name(&self, name: &str) -> bool {
        let pos = self.tabs.borrow().iter().position(|t| t.name == name);
        match pos {
            Some(i) => {
                self.upd(|state| state.selection = i.trunc::<i32>());
                true
            }
            None => false,
        }
    }

    /// Selects the first tab with the given ID. Returns false if none matches.
    fn select_tab_by_id(&self, id: u32) -> bool {
        let pos = self.tabs.borrow().iter().position(|t| t.id == id);
        match pos {
            Some(i) => {
                self.upd(|state| state.selection = i.trunc::<i32>());
                true
            }
            None => false,
        }
    }
}

/// The concrete [`WinFolderRow`] behind a window, when the window is one.
pub fn as_folder_row(w: &dyn WinInterface) -> Option<&WinFolderRow> {
    crate::win_class_as!(w, FolderRow)
}

// ---------------------------------------------------------------------------
// WinFolders
// ---------------------------------------------------------------------------

/// The WinFolders data (object offsets; the Window is at +8).
/// The plain-data scalar state of [`WinFolders`], kept in one `Copy` cell so reads and writes never hold a borrow.
#[derive(Clone, Copy)]
struct FoldersState {
    /// Half the image width.
    half_width: u32,
    /// The image height.
    bmp_height: i32,
    /// Set when `RecalcTabs` is due. Set to 1 by the constructor.
    dirty: bool,
    /// The number of rows `RecalcTabs` made.
    row_count: i32,
}

const _: fn() = || {
    fn assert<T: Send + Sync>() {}
    assert::<FoldersState>();
};

pub struct WinFolders {
    pub win: Window,
    /// A list of tabs.
    folders: RefCell<Vec<FolderTab>>,
    /// A list of rows. The rows are also children, which hold the references in the original.
    rows: RefCell<Vec<Rc<WinFolderRow>>>,
    /// The font (a new reference is taken).
    font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// The outline image (a new reference is taken).
    outline_bmp: RefCell<Option<Rc<dyn BufferInterface>>>,
    st: Cell<FoldersState>,
}

impl WinFolders {
    /// Applies `f` to the scalar state and stores the result.
    fn upd(&self, f: impl FnOnce(&mut FoldersState)) {
        let mut v = self.st.get();
        f(&mut v);
        self.st.set(v);
    }

    /// Constructs the folders window with empty lists, no font or image, zeroed counters, the recalculation flag set, no rows, and the default area (16, 16) to (32, 32).
    pub fn construct() -> WinFolders {
        let f = WinFolders {
            win: Window::new(),
            folders: RefCell::new(Vec::new()),
            rows: RefCell::new(Vec::new()),
            font: RefCell::new(None),
            outline_bmp: RefCell::new(None),
            st: Cell::new(FoldersState { half_width: 0, bmp_height: 0, dirty: true, row_count: 0 }),
        };
        base::set_area(&f, DEFAULT_AREA.left, DEFAULT_AREA.top, DEFAULT_AREA.right, DEFAULT_AREA.bottom);
        f
    }

    /// `new WinFolders`.
    pub fn new() -> Rc<WinFolders> {
        win::finish_new(Self::construct())
    }

    /// The folder list, in order.
    pub fn folders(&self) -> Vec<FolderTab> {
        self.folders.borrow().clone()
    }
    /// The row list, front first.
    pub fn rows(&self) -> Vec<Rc<WinFolderRow>> {
        self.rows.borrow().clone()
    }
    pub fn row_count(&self) -> i32 {
        self.st.get().row_count
    }
    pub fn is_dirty(&self) -> bool {
        self.st.get().dirty
    }
    pub fn font(&self) -> Option<Rc<dyn FontInterface>> {
        self.font.borrow().clone()
    }
    pub fn outline_bmp(&self) -> Option<Rc<dyn BufferInterface>> {
        self.outline_bmp.borrow().clone()
    }
    pub fn outline_metrics(&self) -> (u32, i32) {
        (self.st.get().half_width, self.st.get().bmp_height)
    }

    /// Creates a row with the font, the image, an area spanning the full width and image height, and adds it as a child. Rows from the first pass are marked sortable; rows added during distribution are not.
    fn make_row(&self, sortable: bool) -> Rc<WinFolderRow> {
        let row = WinFolderRow::new();
        let font = self.font.borrow().clone();
        if sortable {
            WinFolderRowInterface::set_font(&*row, font);
        } else if let Some(f) = font {
            // The inlined SetFont: AddRef, release the row's (null) font, store.
            *row.font.borrow_mut() = Some(f);
        }
        row.set_outline_bmp(self.outline_bmp.borrow().clone());
        let w = self.get_w();
        row.set_area(0, 0, w, self.st.get().bmp_height);
        let rw: WinRef = row.clone();
        self.child_add(&rw);
        if sortable {
            row.set_flag(SORTABLE, true);
        }
        self.rows.borrow_mut().push(row.clone());
        self.upd(|state| state.row_count = self.st.get().row_count.wrapping_add(1));
        row
    }

    /// The row at `idx` of the list (a clone, so no borrow is held while it
    /// runs).
    fn row_at(&self, idx: usize) -> Option<Rc<WinFolderRow>> {
        self.rows.borrow().get(idx).cloned()
    }

    /// `rows.remove(row); rows.push_front(row)` (`std::list::remove` takes
    /// every node holding the pointer).
    fn move_row_to_front(&self, row: &Rc<WinFolderRow>) {
        let mut rows = self.rows.borrow_mut();
        rows.retain(|r| !Rc::ptr_eq(r, row));
        rows.insert(0, row.clone());
    }
}

impl WinInterface for WinFolders {
    // Interface lookup matches the folders interface ID against the object itself, then falls back to the base window's interfaces.
    crate::win_interface_ids! { WinFolders { dyn WinFoldersInterface } }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::Folders(self))
    }
    crate::impl_win_plumbing!(win);

    /// Initialises the base window first. Without a font (and with the services available), sets the system font. Without an image, stores the system outline image directly. Recalculates the tabs if due. Returns true.
    fn init(&self) -> bool {
        base::init(self);
        if self.font.borrow().is_none()
            && services::font_sys().is_some()
            && let Some(wcm) = services::wcm()
        {
            WinFoldersInterface::set_font(self, wcm.system_font(SYS_FONT_DEFAULT));
        }
        if self.outline_bmp.borrow().is_none()
            && let Some(wcm) = services::wcm()
        {
            let b = wcm.system_bmp(SYS_BMP_OUTLINE);
            *self.outline_bmp.borrow_mut() = b.clone();
            if let Some(b) = b {
                self.upd(|state| state.half_width = b.width() >> 1);
                self.upd(|state| state.bmp_height = b.height().cast_signed());
            }
        }
        if self.st.get().dirty {
            WinFoldersInterface::recalc_tabs(self);
        }
        true
    }

    /// Shutdown releases the image and font, then shuts down the base window.
    fn shutdown(&self) -> bool {
        let b = self.outline_bmp.borrow_mut().take();
        drop(b);
        let f = self.font.borrow_mut().take();
        drop(f);
        base::shutdown(self)
    }

    /// Recalculates the tabs if due. Then the rows are positioned from the last to the first, each at vertical offset `(image height - 4) * index`, so the last row sits at the top, and each is painted.
    fn on_paint(&self) -> bool {
        if self.st.get().dirty {
            WinFoldersInterface::recalc_tabs(self);
        }
        let rows = self.rows.borrow().clone();
        let step = self.st.get().bmp_height.wrapping_sub(ROW_OVERLAP);
        for (i, row) in rows.iter().rev().enumerate() {
            row.win_move_to(0, step.wrapping_mul(i.trunc::<i32>()));
            row.on_paint();
        }
        true
    }

    /// Forwards a left mouse-down to the rows, in this window's coordinates. Clicks below the strip are ignored.
    /// The clicked row is counted from the front of the list as `rows - y / (height - 4) - 1`, floored at 0. Every other row's selection is cleared, the clicked row moves to the front, notification `{3, NOTIFY_FOLDER_SELECTED, GetID(), 0}` goes to the notification target, and the window repaints. Returns false.
    fn on_mouse_down_l(&self, _x: i32, y: i32, _flags: u32) -> bool {
        let step = self.st.get().bmp_height.wrapping_sub(ROW_OVERLAP);
        let n = self.st.get().row_count;
        if step.wrapping_mul(n).wrapping_add(ROW_OVERLAP) <= y {
            return false;
        }
        // `divl %ecx`: a zero step faults in the original.
        let Some(q) = (y.cast_unsigned()).checked_div(step.cast_unsigned()) else { return false };
        let k = n.wrapping_sub(q.cast_signed()).wrapping_sub(1);
        let sel = if k >= 0 { k } else { 0 };
        let rows = self.rows.borrow().clone();
        for (i, row) in rows.iter().enumerate() {
            if i.trunc::<i32>() != sel {
                row.clear_selection();
            }
        }
        // `testl %r15d, %r15d; jle`: the head for k <= 0, else `sel` steps.
        let idx = if k <= 0 { 0 } else { sel.wrap::<usize>() };
        // With no rows the original reads the list's size word (0) as the
        // row and pushes that null pointer to the front (the next Paint
        // faults on it); here nothing moves.
        if let Some(row) = self.row_at(idx) {
            self.move_row_to_front(&row);
        }
        vs::send_command(self, NOTIFY_FOLDER_SELECTED);
        self.invalidate_self_and_parents();
        false
    }
}

/// `WinFoldersInterface`, the primary interface of `WinFolders` (IID 0xA13351B8). Init, Shutdown,
/// `Paint` and `OnMouseDownL` are the window overrides, reached through `WinInterface`.
pub trait WinFoldersInterface: WinInterface {
    /// Returns this object as a window (`as_igzwin`): `this + 8`.
    fn as_igzwin(&self) -> Option<WinRef>;
    fn add_folder(&self, name: &str, id: u32) -> bool;
    fn set_selected_folder_by_name(&self, name: &str) -> bool;
    fn set_selected_folder_by_id(&self, id: u32) -> bool;
    fn delete_all_folders(&self);
    fn get_selected_folder_name(&self) -> Option<String>;
    fn get_selected_folder_id(&self) -> Option<u32>;
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>);
    fn set_outline_bmp(&self, bmp: Option<Rc<dyn BufferInterface>>);
    fn recalc_tabs(&self) -> bool;
    /// The number of folders.
    fn get_count(&self) -> u32;
    fn get_folder_by_index(&self, index: u32) -> Option<String>;
}
framework::interface_id!(dyn WinFoldersInterface = IID_IGZWINFOLDERS);

impl WinFoldersInterface for WinFolders {
    fn as_igzwin(&self) -> Option<WinRef> {
        self.win.this()
    }

    /// Appends the folder with its name and ID. The tab rectangle is left at zero, the recalculation is marked due, and it returns true.
    fn add_folder(&self, name: &str, id: u32) -> bool {
        self.folders.borrow_mut().push(FolderTab { name: name.to_string(), rect: Rect::new(0, 0, 0, 0), id });
        self.upd(|state| state.dirty = true);
        true
    }

    /// Recalculates the tabs if due, then asks each row in order to select the named tab. Rows without it have their selection cleared. The row that has it moves to the front, and rows after it keep their selection. No repaint or notification.
    fn set_selected_folder_by_name(&self, name: &str) -> bool {
        if self.st.get().dirty {
            WinFoldersInterface::recalc_tabs(self);
        }
        let mut i = 0;
        while let Some(row) = self.row_at(i) {
            if row.select_tab_by_name(name) {
                self.move_row_to_front(&row);
                return true;
            }
            row.clear_selection();
            i += 1;
        }
        false
    }

    /// Same as the name version, selecting the folder by ID.
    fn set_selected_folder_by_id(&self, id: u32) -> bool {
        if self.st.get().dirty {
            WinFoldersInterface::recalc_tabs(self);
        }
        let mut i = 0;
        while let Some(row) = self.row_at(i) {
            if row.select_tab_by_id(id) {
                self.move_row_to_front(&row);
                return true;
            }
            row.clear_selection();
            i += 1;
        }
        false
    }

    /// Clears the folder list and marks the recalculation as due. Existing rows remain until then.
    fn delete_all_folders(&self) {
        let old = std::mem::take(&mut *self.folders.borrow_mut());
        drop(old);
        self.upd(|state| state.dirty = true);
    }

    /// Returns the name selected in the front row, or none if there are no rows.
    fn get_selected_folder_name(&self) -> Option<String> {
        let row = self.row_at(0)?;
        row.get_selected_tab_name()
    }

    /// Returns the ID selected in the front row.
    fn get_selected_folder_id(&self) -> Option<u32> {
        let row = self.row_at(0)?;
        row.get_selected_tab_id()
    }

    /// Setting the same font does nothing. Otherwise the font is swapped, the recalculation marked due, and the window repainted.
    fn set_font(&self, font: Option<Rc<dyn FontInterface>>) {
        let same = match (&*self.font.borrow(), &font) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = std::mem::replace(&mut *self.font.borrow_mut(), font);
        drop(old);
        self.upd(|state| state.dirty = true);
        self.invalidate_self_and_parents();
    }

    /// Setting the same image does nothing. Otherwise the image is swapped and its half-width and height stored (zero if none). The recalculation is marked due and the window repainted.
    fn set_outline_bmp(&self, bmp: Option<Rc<dyn BufferInterface>>) {
        let same = match (&*self.outline_bmp.borrow(), &bmp) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = std::mem::replace(&mut *self.outline_bmp.borrow_mut(), bmp);
        drop(old);
        let cur = self.outline_bmp.borrow().clone();
        if let Some(b) = cur {
            self.upd(|state| state.half_width = b.width() >> 1);
            self.upd(|state| state.bmp_height = b.height().cast_signed());
        } else {
            self.upd(|state| state.half_width = 0);
            self.upd(|state| state.bmp_height = 0);
        }
        self.upd(|state| state.dirty = true);
        self.invalidate_self_and_parents();
    }

    /// Lays out the folder tabs in rows. Returns true when no relayout is due, and false before initialisation.
    /// Every existing row is shut down and deleted, the row list is emptied, and the row count is reset to 0.
    /// Each folder's width is its string width plus 2 edges plus 10. The font is used without a check. Returns false when the total overflows to negative or the widest folder is wider than the control's width.
    /// The number of rows is max(ceil(total / width), 1). Folders are handed out round robin. A folder that a row refuses moves to the next row, and past the last row a new row is appended (the search then restarts at the first row).
    /// Every row is stretched, and the height becomes rows * (image height - 4) + 4. The control repaints and the relayout is marked as no longer due. Returns true.
    fn recalc_tabs(&self) -> bool {
        if !self.st.get().dirty {
            return true;
        }
        if !vs::get_init_flag(self) {
            return false;
        }
        let old_rows = self.rows.borrow().clone();
        for row in &old_rows {
            row.shutdown();
            let rw: WinRef = row.clone();
            self.child_delete(&rw);
        }
        drop(old_rows);
        self.rows.borrow_mut().clear();
        self.upd(|state| state.row_count = 0);
        let folders = self.folders.borrow().clone();
        let mut total: i32 = 0;
        let mut widest: i32 = 0;
        if !folders.is_empty() {
            let font = self.font.borrow().clone();
            // `(*f188)->GetStringWidth` without a null check: the original
            // faults here without a font; stop at the same point.
            let Some(font) = font else { return false };
            for f in &folders {
                let sw = font.get_string_width(f.name.as_bytes());
                let e = edge_width(self.st.get().half_width).cast_signed();
                let w = sw.wrapping_add(e.wrapping_mul(2));
                let wp = w.wrapping_add(TAB_PADDING);
                if widest < wp {
                    widest = wp;
                }
                total = total.wrapping_add(w).wrapping_add(TAB_PADDING);
            }
            if total < 0 {
                return false;
            }
        }
        if widest > self.get_w() {
            return false;
        }
        let q = total.to_f32_lossy() / self.get_w().to_f32_lossy();
        let n = vs::cvttss2si(q.ceil());
        let n = if n > 0 { n } else { 1 };
        for _ in 0..n.cast_unsigned() {
            self.make_row(true);
        }
        if !folders.is_empty() {
            let mut ri = 0usize;
            for f in &folders {
                if ri >= self.rows.borrow().len() {
                    ri = 0;
                }
                let row = self.row_at(ri).expect("a row");
                let mut ok = row.add_tab(&f.name, f.id);
                ri += 1;
                while !ok {
                    if ri >= self.rows.borrow().len() {
                        self.make_row(false);
                        ri = 0;
                    }
                    let row = self.row_at(ri).expect("a row");
                    ok = row.add_tab(&f.name, f.id);
                    ri += 1;
                }
            }
        }
        let rows = self.rows.borrow().clone();
        for row in &rows {
            row.stretch_to_fit();
        }
        let h = self
            .st
            .get()
            .bmp_height
            .wrapping_sub(ROW_OVERLAP)
            .wrapping_mul(self.st.get().row_count)
            .wrapping_add(ROW_OVERLAP);
        self.set_h(h);
        self.invalidate_self_and_parents();
        self.upd(|state| state.dirty = false);
        true
    }

    /// Returns the number of folders in the list.
    fn get_count(&self) -> u32 {
        self.folders.borrow().len().trunc::<u32>()
    }

    /// Returns a copy of the name of the folder at `index`.
    fn get_folder_by_index(&self, index: u32) -> Option<String> {
        self.folders.borrow().get(index as usize).map(|f| f.name.clone())
    }
}

/// The concrete [`WinFolders`] behind a window, when the window is one.
pub fn as_folders(w: &dyn WinInterface) -> Option<&WinFolders> {
    crate::win_class_as!(w, Folders)
}

/// Creates a new `Window` folders control object.
// Registered as a class factory, whose signature returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create() -> Option<WinObject> {
    Some(WinObject::Win(WinFolders::new()))
}

/// AddCls(126779477, `CreateWinFolders`) and the script interpreter under
/// 0xA13351B8 (the interface `InterpretPropertiesWinFolders` asks for).
pub fn register() {
    com::add_cls(CLSID_GZWIN_FOLDERS, create);
    script_props::register_interpreter(IID_IGZWINFOLDERS, interpret_properties);
}

/// Script property IDs `InterpretPropertiesWinFolders` reads.
pub mod props {
    /// 1282 (string, repeatable, post pass): AddFolder(text, 0), after
    /// `DeleteAllFolders`.
    pub const FOLDER: u32 = 1282;
    /// 61440 (pre pass): a system font ID (uint32, `SetFont`) or a name
    /// (string, only recorded with `SetWinFont`).
    pub const FONT: u32 = 61440;
    /// 61462 (0xF016, string "{%x,%x}", pre pass): the outline image.
    pub const OUTLINE_IMAGE: u32 = 61462;
}

/// Applies the folder properties to the window. The post pass (`pre` false) deletes all existing folders and adds every string property (variant type 1282) with ID 0.
/// The pre pass sets the font and the outline image. The parse result of the sscanf call is not checked: an unparsed value becomes 0.
/// The parameter with the fixed ID is then set to {group, instance} in either case.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(f) = as_folders(&**win) else { return };
    let f: &dyn WinFoldersInterface = f;
    if !pre {
        f.delete_all_folders();
        for (id, v) in params {
            if *id == props::FOLDER
                && let Some(VariantValue::String(s)) = v
            {
                f.add_folder(s, 0);
            }
        }
        return;
    }
    match script_props::get_property_u32(params, props::FONT) {
        Some(id) => {
            let font = services::wcm().and_then(|m| m.system_font(id.cast_signed()));
            f.set_font(font);
            script_props::set_gzwin_font_id(win, id, 0);
        }
        None => {
            if let Some(name) = script_props::get_property_string(params, props::FONT) {
                script_props::set_gzwin_font_name(win, name, 0);
            }
        }
    }
    if let Some(text) = script_props::get_property_string(params, props::OUTLINE_IMAGE) {
        let (_, group, instance) = vs::scan_hex_pair(text);
        let buf = vs::load_buffer(group, instance);
        if let Some(b) = buf.as_ref() {
            f.set_outline_bmp(Some(b.clone()));
        }
        vs::set_gzwin_image(&**win, group, instance, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_is_an_eighth_of_the_half_with_a_minimum_of_4() {
        assert_eq!(edge_width(0), 4);
        assert_eq!(edge_width(39), 4);
        assert_eq!(edge_width(40), 5);
        assert_eq!(edge_width(80), 10);
    }
}
