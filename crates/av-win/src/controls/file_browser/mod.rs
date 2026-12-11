//! The open/save dialog window. Each of its children is optional (see [`EnableChildControl`](WinFileBrowserInterface::enable_child_control)).
//! Children: the drive list (a grid acting as a one-line list) with its drop-down button and popup grid, the parent-directory and new-directory buttons, the file list grid, the file name text edit, the file type combo (one entry per filter set), OK and Cancel buttons, and three labels.
//! The current directory is listed into the file list: an entry for the parent directory, the subdirectories, and the files matching a pattern of the current filter set (`WildcardMatch`), sorted by `FileBrowserSortFunction`.
//! Choosing an entry sets the selection (type 0 parent, 1 directory, 2 file; directory, file name and full path) and notifies the target with `{0x7ABE7203, GetID(), 0, 0}`, with the selection in `obj`. A double click notifies `0x7ABE7204` and enters a directory. A new current directory notifies `0x7ABE7205`, with its path in `obj`. OK and Cancel button activations are forwarded to the notification target unchanged.
//! Directory access goes through [`fs::FileSystem`]; the grids go through [`grid::WinGridOps`].
//! On the Mac, `InitDriveList` adds nothing, so the drive list is always empty. `UpdateDirectoryList` only resets its counters, and the drive popup is an empty grid. `InitKnownInitialDirectory` falls back to `/`.
//! `SplitDirectory` keeps no part for the leading `/` of a Mac path, so `/a/` has no parent entry (there is no way up from a first-level directory). With a drive entry, the first path component is taken as the drive part.

pub mod fs;
pub mod grid;
mod icons;
mod lists;
pub mod props;
pub mod sort;

pub use lists::file_browser_sort;
pub use props::interpret_properties;

use std::cell::RefCell;
use std::rc::Rc;

use framework::math::Rect;

use self::grid::{CellFormat, WinGridOps};
use crate::com::{self, WinObject};
use crate::controls::btn::{self, WinBtnInterface};
use crate::controls::combo::{self, WinComboInterface};
use crate::controls::text;
use crate::controls::text_edit;
use crate::controls::value_support as vs;
use crate::draw::{BufferInterface, FontInterface};
use crate::flags::{MODAL, PRIVATE_BUFFER, PRIVATE_BUFFER_ERASE, PRIVATE_BUFFER_TRANSPARENT};
use crate::ids;
use crate::message::{Message, WinPayload, msg};
use crate::script_props;
use crate::services;
use crate::win::{self, WinInterface, WinRef, Window, base};
use framework::cast::*;

/// Registers the file browser class with the COM director; creating it allocates a new file browser window.
pub const CLSID_GZWIN_FILE_BROWSER: u32 = ids::CLSID_GZWIN_FILE_BROWSER;
/// Accepts the file browser interface ID (983903844) in the interface lookup.
pub const IID_IGZWINFILEBROWSER: u32 = ids::IID_IGZWINFILEBROWSER;

/// `HandleSelectionChange`: `{0x7ABE7203, GetID(), &Selection, 0}`.
pub const NOTIFY_SELECTION_CHANGED: u32 = 0x7ABE_7203;
/// `HandleSelectionDoubleClick`: `{0x7ABE7204, GetID(), &Selection, 0}`.
pub const NOTIFY_SELECTION_DOUBLE_CLICK: u32 = 0x7ABE_7204;
/// `UpdatePath`: `{0x7ABE7205, GetID(), &current directory, 0}`.
pub const NOTIFY_PATH_CHANGED: u32 = 0x7ABE_7205;

/// The child control IDs (set when the controls are added);
/// the flag byte at `base + 0x1D8 + (id - 0xBAA55D50)` enables each one.
pub mod control {
    pub const DRIVE_LIST: u32 = 0xBAA5_5D50;
    pub const DRIVE_POPUP: u32 = 0xBAA5_5D51;
    pub const DRIVE_BUTTON: u32 = 0xBAA5_5D52;
    pub const PARENT_BUTTON: u32 = 0xBAA5_5D53;
    pub const NEW_DIRECTORY_BUTTON: u32 = 0xBAA5_5D54;
    pub const FILE_LIST: u32 = 0xBAA5_5D55;
    pub const FILE_NAME_EDIT: u32 = 0xBAA5_5D56;
    pub const FILE_TYPE_COMBO: u32 = 0xBAA5_5D57;
    pub const OK_BUTTON: u32 = 0xBAA5_5D58;
    pub const CANCEL_BUTTON: u32 = 0xBAA5_5D59;
    pub const DIRECTORY_TEXT: u32 = 0xBAA5_5D5A;
    pub const FILE_NAME_TEXT: u32 = 0xBAA5_5D5B;
    pub const FILE_TYPE_TEXT: u32 = 0xBAA5_5D5C;
    pub const FIRST: u32 = DRIVE_LIST;
    pub const COUNT: usize = 13;
}

/// `FileListEntry` types.
pub mod entry_type {
    pub const PARENT: u32 = 0xBAA8_8501;
    pub const DIRECTORY: u32 = 0xBAA8_8502;
    pub const FILE: u32 = 0xBAA8_8503;
    /// Handled like a file by the selection handlers and the sort (its low
    /// nibble is 3); `UpdateFileList` never makes one.
    pub const FILE_ALT: u32 = 0xBAA8_8513;
}

/// Selection types: parent, directory, or file.
pub mod selection_type {
    pub const PARENT: u32 = 0;
    pub const DIRECTORY: u32 = 1;
    pub const FILE: u32 = 2;
}

/// The browser flags (`flags`).
pub mod flag {
    /// `UpdateFileList`: the parent-directory entry.
    pub const SHOW_PARENT: u32 = 0x1;
    /// Init / `SetFlags`: an opaque private buffer instead of a transparent
    /// erased one.
    pub const OPAQUE: u32 = 0x2;
    /// `UpdateFileList`: the subdirectories.
    pub const SHOW_DIRECTORIES: u32 = 0x4;
    /// `UpdateFileList`: the files.
    pub const SHOW_FILES: u32 = 0x8;
    pub const DEFAULT: u32 = 13;
}

/// The columns of the file list layout (`SetFileListLayout`'s field IDs).
pub mod field {
    pub const ICON: u32 = 0;
    pub const NAME: u32 = 1;
    pub const TYPE: u32 = 2;
    pub const FIELD_3: u32 = 3;
    pub const FIELD_4: u32 = 4;
    /// A narrow spacer column (width 2).
    pub const SPACER: u32 = 5;
}

/// The default texts (`SZ_DEFAULT`_*).
pub mod text_default {
    pub const PARENT_DIRECTORY: &str = "..";
    pub const NEW_DIRECTORY_NAME: &str = "New Folder";
    pub const OK: &str = "OK";
    pub const CANCEL: &str = "Cancel";
    pub const DIRECTORY: &str = "Look in:";
    pub const FILE_NAME: &str = "File name:";
    pub const FILE_TYPE: &str = "Files of type:";
    pub const ELLIPSIS: &str = "...";
    pub const ALL_FILES: &str = "*";
    /// `InitKnownInitialDirectory` without a drive: `FromChar`("/").
    pub const ROOT: &str = "/";
}

/// The default control rects (the `rect*Default` constants).
pub mod rect_default {
    use framework::math::Rect;
    pub const DRIVE_LIST: Rect = Rect { left: 64, top: 4, right: 310, bottom: 26 };
    pub const DRIVE_BUTTON: Rect = Rect { left: 312, top: 7, right: 326, bottom: 25 };
    pub const PARENT_BUTTON: Rect = Rect { left: 335, top: 4, right: 356, bottom: 26 };
    pub const NEW_DIRECTORY_BUTTON: Rect = Rect { left: 360, top: 4, right: 381, bottom: 26 };
    pub const FILE_LIST: Rect = Rect { left: 4, top: 32, right: 390, bottom: 170 };
    pub const FILE_NAME_EDIT: Rect = Rect { left: 86, top: 180, right: 302, bottom: 200 };
    pub const FILE_TYPE: Rect = Rect { left: 86, top: 210, right: 302, bottom: 230 };
    pub const OK: Rect = Rect { left: 316, top: 178, right: 390, bottom: 200 };
    pub const CANCEL: Rect = Rect { left: 316, top: 208, right: 390, bottom: 230 };
    pub const DIRECTORY_TEXT: Rect = Rect { left: 8, top: 4, right: 64, bottom: 24 };
    pub const FILE_NAME_TEXT: Rect = Rect { left: 8, top: 180, right: 86, bottom: 200 };
    pub const FILE_TYPE_TEXT: Rect = Rect { left: 8, top: 210, right: 86, bottom: 230 };
}

/// Init: SetW(396), SetH(236).
pub const DEFAULT_W: i32 = 396;
pub const DEFAULT_H: i32 = 236;
/// Init: the background colour 0xFF7C90FF.
pub const BACKGROUND_COLOR: u32 = 0xFF7C_90FF;
/// Init: SystemFont(0x68963C4C) as the default font.
pub const SYS_FONT_DEFAULT: i32 = 0x6896_3C4C;
/// Init: SystemBMP(0x683DB4E5 / 0x683DB4E6) for the parent / new-directory
/// button strips.
pub const SYS_BMP_PARENT_BUTTON: i32 = 0x683D_B4E5;
pub const SYS_BMP_NEW_DIRECTORY_BUTTON: i32 = 0x683D_B4E6;
/// `AddControls`: SystemBMP(0x68963ED8) as the drive button's arrow.
pub const SYS_BMP_DOWN_ARROW: i32 = 0x6896_3ED8;
/// `FitStringIntoWidth`: WCM()->DefaultText(0x5377BE31), the ellipsis.
pub const TEXT_ELLIPSIS: i32 = 0x5377_BE31;
/// `CreateNewDirectory`: the suffix format for a taken name.
pub const NEW_DIRECTORY_SUFFIX: &str = " (%d)";
/// `CreateNewDirectory`: names are tried while `n - 1 < 256`.
pub const NEW_DIRECTORY_LIMIT: u32 = 256;
/// The icon and button-image slots (seven icons, four button images:
/// 0 OK, 1 Cancel, 2 parent, 3 new directory).
pub const ICON_COUNT: usize = 7;
pub const BUTTON_IMAGE_COUNT: usize = 4;
/// `SetLineGrid` / `SetColumnGrid` "off" value.
pub const GRID_OFF: u32 = 0x4000_0000;
/// `SetDriveListSize`: at least 4.
pub const MIN_DRIVE_LIST_SIZE: u32 = 4;

/// A row in the file list: its type, the filter index it matched, an icon, the name, two strings, and a trailing word that nothing in the browser sets.
#[derive(Clone, Default)]
pub struct FileListEntry {
    pub kind: u32,
    pub filter: u32,
    pub icon: Option<Rc<dyn BufferInterface>>,
    pub name: String,
    pub string_0x38: String,
    pub string_0x60: String,
    pub word_0x80: i32,
}

/// A row in the drive list: its name, a word (5 for path entries), an icon, and its depth (0 for a drive).
#[derive(Clone, Default)]
pub struct DriveListEntry {
    pub name: String,
    pub word_0x28: u32,
    pub icon: Option<Rc<dyn BufferInterface>>,
    pub depth: u32,
}

/// A filter-set entry: its ID, an icon (reference-counted), and its pattern.
#[derive(Clone, Default)]
pub struct FilterListEntry {
    pub id: u32,
    pub icon: Option<Rc<dyn BufferInterface>>,
    pub pattern: String,
}

/// A copy of the selection: its type, its filter, and the three strings it refers to, copied here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub kind: u32,
    pub filter: u32,
    pub path: String,
    pub directory: String,
    pub file_name: String,
}

/// One entry of the file list layout table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayoutField {
    pub used: bool,
    pub column: i32,
    pub width: u32,
}

/// The WinFileBrowser data (object offsets; the Window is at +8).
pub struct WinFileBrowser {
    st: RefCell<WinFileBrowserState>,
    pub win: Window,
    /// A list of `FileListEntry`s.
    file_list: RefCell<Vec<FileListEntry>>,
    /// The children (see [`control`]), in ID order.
    controls: RefCell<[Option<WinRef>; control::COUNT]>,
    /// One flag byte per control.
    enabled_controls: RefCell<[bool; control::COUNT]>,
    /// A list of lists of `FilterListEntry`s (one list per filter set).
    filters: RefCell<Vec<Vec<FilterListEntry>>>,
    /// A list of strings (the filter set descriptions).
    filter_descriptions: RefCell<Vec<String>>,
    /// A list of `DriveListEntry`s (its size is tracked separately).
    drives: RefCell<Vec<DriveListEntry>>,
    /// A string.
    current_directory: RefCell<String>,
    /// A string.
    known_initial_directory: RefCell<String>,
    default_selection: RefCell<String>,
    /// A string ("..").
    parent_directory_text: RefCell<String>,
    /// A string ("New Folder").
    new_directory_name: RefCell<String>,
    /// The arrangement of icon, name, type, 3, 4, spacer.
    layout: RefCell<[LayoutField; 6]>,
    /// The name, type, icon and drive
    /// cell formats.
    name_format: RefCell<CellFormat>,
    type_format: RefCell<CellFormat>,
    icon_format: RefCell<CellFormat>,
    drive_format: RefCell<CellFormat>,
    default_font: RefCell<Option<Rc<dyn FontInterface>>>,
    /// Seven icons.
    icons: RefCell<[Option<Rc<dyn BufferInterface>>; ICON_COUNT]>,
    /// Four button images.
    button_images: RefCell<[Option<Rc<dyn BufferInterface>>; BUTTON_IMAGE_COUNT]>,
    background_image: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// The current choice.
    selection: RefCell<Selection>,
    /// Optional override of `SendMsg` installed by a subclass, such as a lot configuration editor's file browser. `None` means the base window's `SendMsg` is used.
    send_msg_override: RefCell<Option<SendMsgOverride>>,
}

/// Plain-data state of [`WinFileBrowser`]: scalar and collection fields kept in one `Send + Sync` value behind a single `RefCell`.
struct WinFileBrowserState {
    /// The sort: primary key, secondary key,
    /// directory order; the sort function.
    file_sort: (u32, u32),
    directory_sort: u32,
    current_filter_set: u32,
    /// The case flag of the wildcard matcher.
    case_sensitive_filters: bool,
    flags: u32,
    gutters: (u32, u32, u32),
    default_selection_type: u32,
    /// The drive list row of the current directory.
    current_drive_row: i32,
    row_height: u32,
    /// The number of columns of the file list.
    column_count: u32,
    /// The selected row.
    selected_row: i32,
    drive_list_size: u32,
    /// The drive popup's first text column.
    drive_column_base: i32,
    /// The column widths set at init.
    default_column_widths: (u32, u32),
    /// The line / column grid colours (0x40000000 = off).
    line_grid: u32,
    column_grid: u32,
    outline_use: bool,
    /// `Paint` fills or tiles the background.
    background_visible: bool,
    background_color: u32,
    /// The scrollbar width `UpdateFileList` and
    /// `PullDriveListDown` subtract.
    scrollbar_size: (u32, u32),
    /// `LayoutControls` + `UpdatePath` due at the next `Paint`.
    layout_due: bool,
}

impl WinFileBrowserState {
    /// Values a freshly constructed `WinFileBrowser` starts with.
    fn new() -> Self {
        Self {
            file_sort: (0, 2),
            directory_sort: 0,
            current_filter_set: 0,
            case_sensitive_filters: false,
            flags: flag::DEFAULT,
            gutters: (0, 0, 0),
            default_selection_type: 0,
            current_drive_row: 0,
            row_height: 20,
            column_count: 0,
            selected_row: 0,
            drive_list_size: 8,
            drive_column_base: 0,
            default_column_widths: (20, 20),
            line_grid: 0,
            column_grid: 0,
            outline_use: false,
            background_visible: false,
            background_color: u32::MAX,
            scrollbar_size: (20, 20),
            layout_due: false,
        }
    }
}

impl WinFileBrowser {
    /// Reads plain state through a short-lived shared borrow.
    fn rd<R>(&self, f: impl FnOnce(&WinFileBrowserState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Updates plain state through a short-lived exclusive borrow.
    fn upd<R>(&self, f: impl FnOnce(&mut WinFileBrowserState) -> R) -> R {
        f(&mut self.st.borrow_mut())
    }
}

/// A subclass's SendMsg(WinInterface* target, Message&): the browser, the target, the message.
pub type SendMsgOverride = Rc<dyn Fn(&WinFileBrowser, &WinRef, &mut Message) -> bool>;

impl WinFileBrowser {
    /// Builds a new file browser with its default fields.
    pub fn construct() -> WinFileBrowser {
        let mut formats = [CellFormat::default(), CellFormat::default(), CellFormat::default(), CellFormat::default()];
        for f in &mut formats {
            // Zero after the `CellFormat` constructors.
            f.byte_0x20 = 0;
        }
        let [nf, tf, icf, df] = formats;
        WinFileBrowser {
            win: Window::new(),
            file_list: RefCell::new(Vec::new()),
            controls: RefCell::new(Default::default()),
            enabled_controls: RefCell::new([true; control::COUNT]),
            st: RefCell::new(WinFileBrowserState::new()),
            filters: RefCell::new(Vec::new()),
            filter_descriptions: RefCell::new(Vec::new()),
            drives: RefCell::new(Vec::new()),
            current_directory: RefCell::new(String::new()),
            known_initial_directory: RefCell::new(String::new()),
            default_selection: RefCell::new(String::new()),
            parent_directory_text: RefCell::new(text_default::PARENT_DIRECTORY.to_string()),
            new_directory_name: RefCell::new(text_default::NEW_DIRECTORY_NAME.to_string()),
            layout: RefCell::new([
                LayoutField { used: true, column: 0, width: 10 },
                LayoutField { used: true, column: 2, width: 10 },
                LayoutField { used: false, column: -1, width: 10 },
                LayoutField { used: false, column: -1, width: 10 },
                LayoutField { used: false, column: -1, width: 10 },
                LayoutField { used: true, column: 1, width: 2 },
            ]),
            name_format: RefCell::new(nf),
            type_format: RefCell::new(tf),
            icon_format: RefCell::new(icf),
            drive_format: RefCell::new(df),
            default_font: RefCell::new(None),
            icons: RefCell::new(Default::default()),
            button_images: RefCell::new(Default::default()),
            background_image: RefCell::new(None),
            selection: RefCell::new(Selection::default()),
            send_msg_override: RefCell::new(None),
        }
    }

    /// Installs the `SendMsg` override of a class derived from `WinFileBrowser`; every `SendMsg`
    /// of the browser (its own notifications included) goes through it.
    pub fn set_send_msg_override(&self, f: Option<SendMsgOverride>) {
        *self.send_msg_override.borrow_mut() = f;
    }

    /// `new WinFileBrowser`.
    pub fn new() -> Rc<WinFileBrowser> {
        win::finish_new(Self::construct())
    }

    // -- accessors for tests and other code --------------------------------

    /// The file list entries (`file_list`), in list order.
    pub fn file_list(&self) -> Vec<FileListEntry> {
        self.file_list.borrow().clone()
    }
    /// The drive list.
    pub fn drives(&self) -> Vec<DriveListEntry> {
        self.drives.borrow().clone()
    }
    /// What an `InitDriveList` override adds: a drive (depth 0) at the end.
    pub fn push_drive_entry(&self, e: DriveListEntry) {
        self.drives.borrow_mut().push(e);
    }
    /// The child control with this ID, as the browser holds it.
    pub fn control(&self, id: u32) -> Option<WinRef> {
        let k = id.wrapping_sub(control::FIRST) as usize;
        self.controls.borrow().get(k).cloned().flatten()
    }
    fn set_control(&self, id: u32, w: Option<WinRef>) {
        let k = id.wrapping_sub(control::FIRST) as usize;
        if let Some(slot) = self.controls.borrow_mut().get_mut(k) {
            *slot = w;
        }
    }
    /// Whether a control is enabled.
    pub fn is_control_enabled(&self, id: u32) -> bool {
        let k = id.wrapping_sub(control::FIRST) as usize;
        self.enabled_controls.borrow().get(k).copied().unwrap_or(false)
    }
    pub fn current_directory(&self) -> String {
        self.current_directory.borrow().clone()
    }
    pub fn known_initial_directory(&self) -> String {
        self.known_initial_directory.borrow().clone()
    }
    pub fn layout(&self) -> [LayoutField; 6] {
        *self.layout.borrow()
    }
    pub fn column_count(&self) -> u32 {
        self.rd(|s| s.column_count)
    }
    pub fn selected_row(&self) -> i32 {
        self.rd(|s| s.selected_row)
    }
    pub fn current_drive_row(&self) -> i32 {
        self.rd(|s| s.current_drive_row)
    }
    pub fn drive_column_base(&self) -> i32 {
        self.rd(|s| s.drive_column_base)
    }
    pub fn is_layout_due(&self) -> bool {
        self.rd(|s| s.layout_due)
    }
    pub fn is_background_visible(&self) -> bool {
        self.rd(|s| s.background_visible)
    }
    /// The icon at index `i`.
    pub fn icon(&self, i: usize) -> Option<Rc<dyn BufferInterface>> {
        self.icons.borrow().get(i).cloned().flatten()
    }
    /// The button image at index `i`.
    pub fn button_image(&self, i: usize) -> Option<Rc<dyn BufferInterface>> {
        self.button_images.borrow().get(i).cloned().flatten()
    }
    /// The four cell formats (name, type, icon, drive).
    pub fn cell_formats(&self) -> [CellFormat; 4] {
        [
            self.name_format.borrow().clone(),
            self.type_format.borrow().clone(),
            self.icon_format.borrow().clone(),
            self.drive_format.borrow().clone(),
        ]
    }
    pub fn set_case_sensitive_filters(&self, on: bool) {
        self.upd(|s| s.case_sensitive_filters = on);
    }
    /// The filter sets (`filters`) and their descriptions (`filter_descriptions`).
    pub fn filter_sets(&self) -> (Vec<Vec<FilterListEntry>>, Vec<String>) {
        (self.filters.borrow().clone(), self.filter_descriptions.borrow().clone())
    }
    pub fn current_filter_set(&self) -> u32 {
        self.rd(|s| s.current_filter_set)
    }

    /// The window as a `WinRef`, taken from its base-window part.
    fn me(&self) -> Option<WinRef> {
        self.win.this()
    }

    /// `f4c0 = 1; InvalidateSelfAndParents()`: what every setter ends with.
    fn layout_and_invalidate(&self) {
        self.upd(|s| s.layout_due = true);
        self.invalidate_self_and_parents();
    }

    /// The grid operations of the control in a slot.
    fn grid_of(&self, id: u32) -> Option<WinRef> {
        self.control(id)
    }

    /// Sends `{type, get_id(), payload, 0}` to the notification target.
    fn notify_with(&self, msg_type: u32, payload: WinPayload) {
        if let Some(t) = self.win.notification_target() {
            let mut m = Message::new(msg_type, u64::from(self.get_id()), 0, 0).with_payload(payload);
            self.send_msg(&t, &mut m);
        }
    }

    /// A copy of the current selection.
    pub fn get_selection_internal(&self) -> Selection {
        self.selection.borrow().clone()
    }

    /// Returns true (empty in the Mac build).
    pub fn layout_controls(&self) -> bool {
        true
    }

    /// Returns true (the Mac build lists no drives).
    pub fn init_drive_list(&self) -> bool {
        true
    }

    /// Picks the initial directory. The first drive of depth 0 whose name is at least 2 bytes gives its first two bytes followed by `/`. Otherwise the directory is `/`.
    pub fn init_known_initial_directory(&self) {
        let found = self.drives.borrow().iter().find(|d| d.depth == 0 && d.name.len() >= 2).map(|d| {
            let mut s = String::from_utf8_lossy(&d.name.as_bytes()[..2]).into_owned();
            s.push('/');
            s
        });
        *self.known_initial_directory.borrow_mut() = found.unwrap_or_else(|| text_default::ROOT.to_string());
    }

    pub fn clear_file_list(&self) -> bool {
        let old = std::mem::take(&mut *self.file_list.borrow_mut());
        drop(old);
        true
    }

    pub fn clear_directory_list(&self) -> bool {
        let old = std::mem::take(&mut *self.drives.borrow_mut());
        drop(old);
        true
    }

    /// Clears the filter list: releases every filter, removes all sets, and resets the current set to 0. The descriptions are kept.
    pub fn clear_filter_list(&self) -> bool {
        let old = std::mem::take(&mut *self.filters.borrow_mut());
        drop(old);
        self.upd(|s| s.current_filter_set = 0);
        true
    }

    /// A child made through COM, else by the given constructor.
    fn make(clsid: u32, iid: u32, fallback: impl FnOnce() -> WinRef) -> WinRef {
        match com::get_class_object(clsid, iid) {
            Some(WinObject::Win(w)) => w,
            _ => fallback(),
        }
    }

    /// Creates each enabled control, from the class registry when available and otherwise directly. Each gets its ID and default rect, is set up, and is added (see the module docs). Colours are the graphics system's black and white. Returns true.
    pub fn add_controls(&self) -> bool {
        let black = services::gs().map_or(0, |gs| gs.convert_rgb_value_to_native(0, 0, 0));
        let white = services::gs().map_or(0, |gs| gs.convert_rgb_value_to_native(255, 255, 255));
        let en = |id: u32| self.is_control_enabled(id);
        let font = self.default_font.borrow().clone();
        if en(control::DRIVE_LIST)
            && let Some(gw) = grid::create_grid()
        {
            gw.set_id(control::DRIVE_LIST);
            gw.set_area_rect(&rect_default::DRIVE_LIST);
            if let Some(g) = grid::query_grid(&*gw) {
                g.act_like_a_listbox(2, 0, true);
                if font.is_some() {
                    g.set_default_font(font.clone());
                }
                g.set_grid_colors(GRID_OFF, GRID_OFF);
                g.set_background_color(white);
                g.set_gutters(1, 1, 1, 1);
                g.set_outline_use(self.rd(|s| s.outline_use), black);
                g.set_default_font_color(black, 0);
                g.set_default_font_color(white, 1);
                g.clear_grid_flag(0x800);
                g.clear_grid_flag(2);
                g.clear_grid_flag(4);
                g.set_grid_flag(0x20000);
            }
            gw.set_h(self.rd(|s| s.row_height).cast_signed() + 2);
            if let Some(g) = grid::query_grid(&*gw) {
                g.set_cell_format(-1, -1, &self.drive_format.borrow());
            }
            self.set_control(control::DRIVE_LIST, Some(gw.clone()));
            self.child_add(&gw);
        }
        if en(control::DRIVE_BUTTON) {
            let bw = Self::make(btn::CLSID_GZWINBTN, btn::IID_IGZWINBTN, || btn::WinBtn::new() as WinRef);
            bw.set_id(control::DRIVE_BUTTON);
            bw.set_area_rect(&rect_default::DRIVE_BUTTON);
            if let Some(b) = btn::as_btn(&*bw) {
                b.set_btn_flag(32, false);
                let arrow = services::wcm()
                    .and_then(|m| m.system_bmp(SYS_BMP_DOWN_ARROW))
                    .or_else(|| self.create_combo_down_arrow_buffer());
                if let Some(a) = arrow {
                    let area = a.get_buffer_area();
                    b.set_style(2, Some(a), Some(&area));
                }
            }
            self.set_control(control::DRIVE_BUTTON, Some(bw.clone()));
            self.child_add(&bw);
        }
        if en(control::FILE_LIST)
            && let Some(gw) = grid::create_grid()
        {
            gw.set_id(control::FILE_LIST);
            gw.set_area_rect(&rect_default::FILE_LIST);
            if let Some(g) = grid::query_grid(&*gw) {
                g.act_like_a_listbox(self.rd(|s| s.column_count).cast_signed(), 1, false);
                if font.is_some() {
                    g.set_default_font(font.clone());
                }
                g.set_grid_colors(self.rd(|s| s.column_grid), self.rd(|s| s.line_grid));
                g.set_background_color(white);
                g.set_default_font_color(black, 0);
                g.set_default_font_color(white, 1);
                g.set_gutters(1, 1, 1, 1);
                g.set_outline_use(self.rd(|s| s.outline_use), black);
                g.clear_grid_flag(2);
                g.set_grid_flag(0x20000);
            }
            self.set_control(control::FILE_LIST, Some(gw.clone()));
            self.child_add(&gw);
        }
        for (id, rect, slot) in [
            (control::PARENT_BUTTON, rect_default::PARENT_BUTTON, 2usize),
            (control::NEW_DIRECTORY_BUTTON, rect_default::NEW_DIRECTORY_BUTTON, 3),
        ] {
            if !en(id) {
                continue;
            }
            let bw = Self::make(btn::CLSID_GZWINBTN, btn::IID_IGZWINBTN, || btn::WinBtn::new() as WinRef);
            bw.set_id(id);
            bw.set_area_rect(&rect);
            if let Some(b) = btn::as_btn(&*bw) {
                b.set_btn_flag(32, false);
                if let Some(img) = self.button_image(slot) {
                    b.set_buffer(Some(img.clone()));
                    b.set_style(2, Some(img), None);
                }
            }
            self.set_control(id, Some(bw.clone()));
            self.child_add(&bw);
        }
        if en(control::FILE_NAME_EDIT) {
            let ew = Self::make(text_edit::CLSID_GZWIN_TEXT_EDIT, text_edit::IID_IGZWINTEXTEDIT, || {
                text_edit::new_text_edit(text_edit::DIRECTOR_CTOR_FLAGS) as WinRef
            });
            if let Some(te) = text_edit::query_text_edit(&*ew) {
                te.as_igz_win().set_id(control::FILE_NAME_EDIT);
                te.as_igz_win().set_area_rect(&rect_default::FILE_NAME_EDIT);
                te.set_edit_flag(text_edit::flag::SINGLE_LINE);
                te.set_edit_flag(text_edit::flag::NOTIFY_ON_CHANGE);
                te.set_font(font.clone());
                te.set_font_color_idx(0, black);
                te.set_font_color_idx(1, white);
                te.set_font_color_idx(4, white);
                te.set_font_color_idx(5, black);
            }
            self.set_control(control::FILE_NAME_EDIT, Some(ew.clone()));
            self.child_add(&ew);
        }
        if en(control::FILE_TYPE_COMBO) {
            let cw =
                Self::make(combo::CLSID_GZWIN_COMBO, combo::IID_IGZWINCOMBO, || combo::WinCombo::new(true) as WinRef);
            cw.set_id(control::FILE_TYPE_COMBO);
            cw.set_area_rect(&rect_default::FILE_TYPE);
            if let Some(c) = combo::as_combo(&*cw) {
                c.set_editable(false);
                WinComboInterface::set_font(c, font.clone());
            }
            cw.set_fill_color_native(white);
            self.set_control(control::FILE_TYPE_COMBO, Some(cw.clone()));
            self.child_add(&cw);
            if let Some(c) = combo::as_combo(&*cw) {
                c.set_font_color(0, black);
                c.set_font_color(2, white);
                c.set_highlight_color(black);
                let descs = self.filter_descriptions.borrow().clone();
                if !descs.is_empty() {
                    let n = descs.len().trunc::<i32>();
                    if n > 0 {
                        c.insert_string(&descs[0], 0);
                        for (i, d) in descs.iter().enumerate().skip(1) {
                            c.insert_string(d, i.trunc::<i32>());
                        }
                    }
                    WinComboInterface::set_selection(c, self.rd(|s| s.current_filter_set).cast_signed(), false);
                }
            }
        }
        for (id, rect, caption, slot) in [
            (control::OK_BUTTON, rect_default::OK, text_default::OK, 0usize),
            (control::CANCEL_BUTTON, rect_default::CANCEL, text_default::CANCEL, 1),
        ] {
            if !en(id) {
                continue;
            }
            let bw = Self::make(btn::CLSID_GZWINBTN, btn::IID_IGZWINBTN, || btn::WinBtn::new() as WinRef);
            bw.set_id(id);
            bw.set_area_rect(&rect);
            bw.set_caption(caption);
            if let Some(b) = btn::as_btn(&*bw) {
                b.set_style(2, None, None);
                b.set_btn_flag(32, false);
                if let Some(img) = self.button_image(slot) {
                    b.set_buffer(Some(img));
                }
            }
            self.set_control(id, Some(bw.clone()));
            self.child_add(&bw);
        }
        for (id, rect, caption) in [
            (control::DIRECTORY_TEXT, rect_default::DIRECTORY_TEXT, text_default::DIRECTORY),
            (control::FILE_NAME_TEXT, rect_default::FILE_NAME_TEXT, text_default::FILE_NAME),
            (control::FILE_TYPE_TEXT, rect_default::FILE_TYPE_TEXT, text_default::FILE_TYPE),
        ] {
            if !en(id) {
                continue;
            }
            let tw = Self::make(text::CLSID_GZWIN_TEXT, text::IID_IGZWINTEXT, || text::new_text() as WinRef);
            tw.set_id(id);
            tw.set_area_rect(&rect);
            tw.set_caption(caption);
            if let Some(t) = text::query_text(&*tw) {
                t.set_text_color_native(black);
                t.set_win_text_flag(4, false);
            }
            self.set_control(id, Some(tw.clone()));
            self.child_add(&tw);
        }
        true
    }
}

impl WinInterface for WinFileBrowser {
    // Interfaces are matched in order: the file browser interface first, then the base window's interfaces.
    crate::win_interface_ids! { WinFileBrowser { dyn WinFileBrowserInterface } }
    fn win_class(&self) -> Option<crate::win::WinClass<'_>> {
        Some(crate::win::WinClass::FileBrowser(self))
    }
    crate::impl_win_plumbing!(win);

    /// Handles grid, button, combo and text-edit notifications (see [`WinFileBrowser::handle_message`]), then passes every message to the base window's `DoMessage`.
    fn do_message(&self, m: &mut Message) -> bool {
        self.handle_message(m);
        base::do_message(self, m)
    }

    /// Sends a message to a target. Uses the subclass override when one is installed, otherwise the base window's `SendMsg`.
    fn send_msg(&self, target: &WinRef, m: &mut Message) -> bool {
        let f = self.send_msg_override.borrow().clone();
        match f {
            Some(f) => f(self, target, m),
            None => base::send_msg(self.as_win(), target, m),
        }
    }

    /// Initialises the window, once. Runs the base window's init and sets the size to 396 by 236. Loads the seven default icons, the drive list and the initial directory; the current directory falls back to that initial directory.
    /// Background colour is 0xFF7C90FF. The layout is icon, spacer, name. The default font is used, and the row height grows to its `CharHeight`.
    /// Gutters are 5, 5 and 5. Column widths are 20 and 20. The row height is set, and there are no grids yet.
    /// The icon and drive format records have one field set to 6.
    /// Highlight is white on (8, 36, 107). Outlines are set, and buffer flags are set to 2.
    /// The parent and new-directory button images are set. Then controls are added, the filter set is applied, the layout is run and the path is updated. Returns true.
    fn init(&self) -> bool {
        if vs::get_init_flag(self) {
            return true;
        }
        let wcm = services::wcm();
        base::init(self);
        self.set_w(DEFAULT_W);
        self.set_h(DEFAULT_H);
        for k in 0..ICON_COUNT.trunc::<u32>() {
            self.load_default_icon(k);
        }
        self.init_drive_list();
        self.init_known_initial_directory();
        if self.current_directory.borrow().is_empty() {
            let k = self.known_initial_directory.borrow().clone();
            *self.current_directory.borrow_mut() = k;
        }
        self.upd(|s| s.background_color = BACKGROUND_COLOR);
        WinFileBrowserInterface::set_file_list_layout3(self, field::ICON, field::SPACER, field::NAME);
        if let Some(m) = wcm.as_ref()
            && self.default_font.borrow().is_none()
        {
            let f = m.system_font(SYS_FONT_DEFAULT);
            *self.default_font.borrow_mut() = f.clone();
            if let Some(f) = f {
                let h = f.char_height(&[]).cast_unsigned();
                if h > self.rd(|s| s.row_height) {
                    {
                        let v = f.char_height(&[]).cast_unsigned();
                        self.upd(|s| s.row_height = v);
                    };
                }
            }
        }
        WinFileBrowserInterface::set_gutters(self, 5, 5, 5);
        let (w0, _) = self.rd(|s| s.default_column_widths);
        WinFileBrowserInterface::set_icon_column_width(self, w0);
        WinFileBrowserInterface::set_type_column_width(self, w0);
        WinFileBrowserInterface::set_row_height(self, self.rd(|s| s.row_height));
        WinFileBrowserInterface::set_line_grid(self, false, 0);
        WinFileBrowserInterface::set_column_grid(self, false, 0);
        self.icon_format.borrow_mut().byte_0x22 = 6;
        self.drive_format.borrow_mut().byte_0x22 = 6;
        let hl = self.make_fill_color(255, 255, 255);
        let hb = self.make_fill_color(8, 36, 107);
        WinFileBrowserInterface::set_highlight_color(self, hl, hb);
        WinFileBrowserInterface::set_outline_use(self, true);
        if WinFileBrowserInterface::is_flag_set(self, flag::OPAQUE) {
            self.set_flag(PRIVATE_BUFFER_TRANSPARENT, false);
            self.set_flag(PRIVATE_BUFFER_ERASE, false);
            self.set_flag(PRIVATE_BUFFER, true);
        } else {
            self.set_flag(PRIVATE_BUFFER_TRANSPARENT, true);
            self.set_flag(PRIVATE_BUFFER_ERASE, true);
        }
        // Without a control manager the original builds the first strip and
        // then calls SystemBMP on a null manager; the second strip is built
        // here instead.
        let b2 = wcm
            .as_ref()
            .and_then(|m| m.system_bmp(SYS_BMP_PARENT_BUTTON))
            .or_else(|| self.create_default_button_buffer(2));
        WinFileBrowserInterface::set_button_buffer(self, 2, b2);
        let b3 = wcm
            .as_ref()
            .and_then(|m| m.system_bmp(SYS_BMP_NEW_DIRECTORY_BUTTON))
            .or_else(|| self.create_default_button_buffer(3));
        WinFileBrowserInterface::set_button_buffer(self, 3, b3);
        if self.add_controls() {
            WinFileBrowserInterface::set_current_filter_set(self, self.rd(|s| s.current_filter_set));
            self.layout_controls();
            self.update_path();
        }
        self.upd(|s| s.layout_due = false);
        true
    }

    /// Shuts the window down. Releases the lists, every child pointer, the default font, the icons and button images, the background image, and the three field fonts. Then runs the base window's shutdown.
    fn shutdown(&self) -> bool {
        self.clear_file_list();
        self.clear_directory_list();
        self.clear_filter_list();
        let old = std::mem::take(&mut *self.controls.borrow_mut());
        drop(old);
        let f = self.default_font.borrow_mut().take();
        drop(f);
        let i = std::mem::take(&mut *self.icons.borrow_mut());
        drop(i);
        let b = std::mem::take(&mut *self.button_images.borrow_mut());
        drop(b);
        let bg = self.background_image.borrow_mut().take();
        drop(bg);
        for fmt in [&self.name_format, &self.type_format, &self.drive_format] {
            let f = fmt.borrow_mut().font.take();
            drop(f);
        }
        base::shutdown(self)
    }

    /// Sets the area. Marks the layout as due and repaints, then runs the base window's `SetArea`.
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        self.layout_and_invalidate();
        base::set_area(self, l, t, r, b);
    }

    /// Sets or clears a window flag, behaving as the base window does.
    fn set_flag(&self, mask: u32, on: bool) -> u32 {
        base::set_flag(self, mask, on)
    }

    /// Paints the window. With the background on, the area is filled with the background colour or tiled with the background image.
    /// Then, if a layout is due, the controls are laid out and the path is updated.
    fn on_paint(&self) -> bool {
        if self.rd(|s| s.background_visible) {
            let r = self.win.area_to_draw_to();
            if let Some(dc) = self.win.draw_context_ref() {
                let img = self.background_image.borrow().clone();
                match img {
                    None => {
                        dc.set_color(self.rd(|s| s.background_color));
                        dc.fill(&r);
                    }
                    Some(i) => {
                        let src = i.get_buffer_area();
                        dc.blt_tiled(&i, &src, &r, 0, 0);
                    }
                }
            }
        }
        if !self.rd(|s| s.layout_due) {
            return true;
        }
        self.layout_controls();
        self.update_path();
        self.upd(|s| s.layout_due = false);
        true
    }
}

/// A filter entry: pattern, optional icon and filter ID.
pub type FilterEntry = (String, Option<Rc<dyn BufferInterface>>, u32);

/// WinFileBrowserInterface (the primary vtable; offsets of the interface).
pub trait WinFileBrowserInterface: WinInterface {
    fn as_igzwin(&self) -> Option<WinRef>;
    fn end_dialog(&self, code: u32) -> bool;
    fn set_browser_flag(&self, f: u32);
    fn set_browser_flags(&self, f: u32);
    fn clear_browser_flag(&self, f: u32);
    fn is_flag_set(&self, f: u32) -> bool;
    fn get_browser_flags(&self) -> u32;
    fn get_child_control(&self, id: u32) -> Option<WinRef>;
    fn enable_child_control(&self, id: u32, enable: bool);
    fn set_icon_buffer(&self, index: u32, buf: Option<Rc<dyn BufferInterface>>);
    fn set_button_buffer(&self, index: u32, buf: Option<Rc<dyn BufferInterface>>);
    fn get_default_directory_location(&self) -> String;
    fn set_default_directory_location(&self, path: &str) -> bool;
    fn get_current_directory_location(&self) -> String;
    fn set_current_directory_location(&self, path: &str) -> bool;
    fn get_selection(&self) -> Selection;
    fn set_selection(&self, path: &str) -> bool;
    fn get_filter(&self, index: u32, set: u32) -> Option<FilterEntry>;
    fn add_filter(&self, pattern: &str, icon: Option<Rc<dyn BufferInterface>>, id: u32, set: u32) -> bool;
    fn add_filter_set_description(&self, text: &str, set: u32) -> bool;
    fn remove_filter_by_id(&self, id: u32, set: u32) -> bool;
    fn remove_filter_by_pattern(&self, pattern: &str, set: u32) -> bool;
    fn remove_all_filters(&self) -> bool;
    fn set_current_filter_set(&self, set: u32) -> bool;
    fn get_default_selection(&self) -> (u32, String);
    fn set_default_selection(&self, kind: u32, a: &str, b: &str) -> bool;
    fn set_new_directory_name(&self, name: &str) -> bool;
    fn go_to_parent_directory(&self) -> bool;
    fn change_directory(&self, path: &str) -> bool;
    fn create_new_directory(&self) -> bool;
    fn delete_directory(&self, path: &str) -> bool;
    fn get_file_sort(&self) -> (u32, u32);
    fn set_file_sort(&self, primary: u32, secondary: u32) -> bool;
    fn get_directory_sort(&self) -> u32;
    fn set_directory_sort(&self, order: u32) -> bool;
    fn get_file_list_layout(&self, out: &mut [u32], count: &mut u32) -> bool;
    fn set_file_list_layout(&self, fields: &[u32]) -> bool;
    fn get_file_list_layout3(&self) -> (u32, u32, u32);
    fn set_file_list_layout3(&self, a: u32, b: u32, c: u32) -> bool;
    fn get_name_field_font(&self) -> Option<Rc<dyn FontInterface>>;
    fn get_name_field_colors(&self, index: i32) -> u32;
    fn get_name_field_alignment(&self) -> i32;
    fn set_name_field_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool;
    fn set_name_field_colors(&self, index: i32, color: u32) -> bool;
    fn set_name_field_alignment(&self, a: i32) -> bool;
    fn get_type_field_font(&self) -> Option<Rc<dyn FontInterface>>;
    fn get_type_field_colors(&self, index: i32) -> u32;
    fn get_type_field_alignment(&self) -> i32;
    fn set_type_field_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool;
    fn set_type_field_colors(&self, index: i32, color: u32) -> bool;
    fn set_type_field_alignment(&self, a: i32) -> bool;
    fn get_drive_field_font(&self) -> Option<Rc<dyn FontInterface>>;
    fn get_drive_field_colors(&self, index: i32) -> u32;
    fn get_drive_field_alignment(&self) -> i32;
    fn set_drive_field_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool;
    fn set_drive_field_colors(&self, index: i32, color: u32) -> bool;
    fn set_drive_field_alignment(&self, a: i32) -> bool;
    fn get_icon_column_width(&self) -> u32;
    fn set_icon_column_width(&self, w: u32) -> bool;
    fn get_type_column_width(&self) -> u32;
    fn set_type_column_width(&self, w: u32) -> bool;
    fn get_row_height(&self) -> u32;
    fn set_row_height(&self, h: u32) -> bool;
    fn get_line_grid(&self) -> (bool, u32);
    fn set_line_grid(&self, on: bool, color: u32) -> bool;
    fn get_column_grid(&self) -> (bool, u32);
    fn set_column_grid(&self, on: bool, color: u32) -> bool;
    fn get_highlight_color(&self) -> (u32, u32);
    fn set_highlight_color(&self, a: u32, b: u32) -> bool;
    fn get_gutters(&self) -> (u32, u32, u32);
    fn set_gutters(&self, a: u32, b: u32, c: u32) -> bool;
    fn get_default_font(&self) -> Option<Rc<dyn FontInterface>>;
    fn set_default_font(&self, font: Option<Rc<dyn FontInterface>>) -> bool;
    fn get_parent_directory_text(&self) -> String;
    fn set_parent_directory_text(&self, t: &str) -> bool;
    fn get_outline_use(&self) -> bool;
    fn set_outline_use(&self, on: bool) -> bool;
    fn get_drive_list_size(&self) -> u32;
    fn set_drive_list_size(&self, n: u32) -> bool;
    fn get_background_color(&self) -> u32;
    fn set_background_color(&self, native: u32) -> bool;
    fn get_background_image(&self) -> Option<Rc<dyn BufferInterface>>;
    fn set_background_image(&self, img: Option<Rc<dyn BufferInterface>>) -> bool;
    fn get_background_transparent(&self) -> bool;
    fn set_background_transparent(&self, on: bool);
    fn refresh(&self) -> bool;
}
framework::interface_id!(dyn WinFileBrowserInterface = IID_IGZWINFILEBROWSER);

/// The concrete [`WinFileBrowser`] behind a window, when the window is one.
pub fn as_file_browser(w: &dyn WinInterface) -> Option<&WinFileBrowser> {
    crate::win_class_as!(w, FileBrowser)
}

/// Creates a new file browser window for the director.
// Registered as a class factory, whose signature returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create() -> Option<WinObject> {
    Some(WinObject::Win(WinFileBrowser::new()))
}

/// AddCls(447032996, `CreateWinFileBrowser`) and the script interpreter.
pub fn register() {
    com::add_cls(CLSID_GZWIN_FILE_BROWSER, create);
    script_props::register_interpreter(IID_IGZWINFILEBROWSER, interpret_properties);
}

/// A grid of the browser as its operations.
fn ops(w: &WinRef) -> Option<&dyn WinGridOps> {
    grid::query_grid(&**w)
}

/// Converts an RGB value to the native format through `services::gs()` for the submodules;
/// 0 without a graphic system (the original dereferences it).
pub(crate) fn gs_native(r: u8, g: u8, b: u8) -> u32 {
    services::gs().map_or(0, |gs| gs.convert_rgb_value_to_native(r, g, b))
}

/// Used by lists.rs: the window's modal flag.
pub(crate) fn is_modal(w: &dyn WinInterface) -> bool {
    w.get_flag(MODAL)
}

/// Used by lists.rs: `SendMsg` of the same message to the notification target.
pub(crate) fn forward(w: &dyn WinInterface, m: &mut Message) {
    if let Some(t) = w.win().notification_target() {
        w.send_msg(&t, m);
    }
}

/// Used by lists.rs: the message types the browser reacts to.
pub(crate) const MSG_COMMAND: u32 = msg::COMMAND;

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_is_send_sync() {
        assert_send_sync::<WinFileBrowserState>();
    }

    #[test]
    fn default_state_matches_constructor() {
        let s = WinFileBrowserState::new();
        assert_eq!(s.directory_sort, 0);
        assert_eq!(s.current_filter_set, 0);
        assert_eq!(s.case_sensitive_filters, false);
        assert_eq!(s.default_selection_type, 0);
        assert_eq!(s.current_drive_row, 0);
        assert_eq!(s.row_height, 20);
        assert_eq!(s.column_count, 0);
        assert_eq!(s.selected_row, 0);
        assert_eq!(s.drive_list_size, 8);
        assert_eq!(s.drive_column_base, 0);
        assert_eq!(s.line_grid, 0);
        assert_eq!(s.column_grid, 0);
        assert_eq!(s.outline_use, false);
        assert_eq!(s.background_visible, false);
        assert_eq!(s.layout_due, false);
    }

    #[test]
    fn accessors_round_trip_without_double_borrow() {
        let cell = RefCell::new(WinFileBrowserState::new());
        {
            let v = cell.borrow().file_sort.clone();
            cell.borrow_mut().file_sort = v;
        }
        {
            let v = cell.borrow().directory_sort.clone();
            cell.borrow_mut().directory_sort = v;
        }
        {
            let v = cell.borrow().current_filter_set.clone();
            cell.borrow_mut().current_filter_set = v;
        }
        {
            let v = cell.borrow().case_sensitive_filters.clone();
            cell.borrow_mut().case_sensitive_filters = v;
        }
        {
            let v = cell.borrow().flags.clone();
            cell.borrow_mut().flags = v;
        }
        {
            let v = cell.borrow().gutters.clone();
            cell.borrow_mut().gutters = v;
        }
        {
            let v = cell.borrow().default_selection_type.clone();
            cell.borrow_mut().default_selection_type = v;
        }
        {
            let v = cell.borrow().current_drive_row.clone();
            cell.borrow_mut().current_drive_row = v;
        }
        {
            let v = cell.borrow().row_height.clone();
            cell.borrow_mut().row_height = v;
        }
        {
            let v = cell.borrow().column_count.clone();
            cell.borrow_mut().column_count = v;
        }
        {
            let v = cell.borrow().selected_row.clone();
            cell.borrow_mut().selected_row = v;
        }
        {
            let v = cell.borrow().drive_list_size.clone();
            cell.borrow_mut().drive_list_size = v;
        }
        {
            let v = cell.borrow().drive_column_base.clone();
            cell.borrow_mut().drive_column_base = v;
        }
        {
            let v = cell.borrow().default_column_widths.clone();
            cell.borrow_mut().default_column_widths = v;
        }
        {
            let v = cell.borrow().line_grid.clone();
            cell.borrow_mut().line_grid = v;
        }
        {
            let v = cell.borrow().column_grid.clone();
            cell.borrow_mut().column_grid = v;
        }
        {
            let v = cell.borrow().outline_use.clone();
            cell.borrow_mut().outline_use = v;
        }
        {
            let v = cell.borrow().background_visible.clone();
            cell.borrow_mut().background_visible = v;
        }
        {
            let v = cell.borrow().background_color.clone();
            cell.borrow_mut().background_color = v;
        }
        {
            let v = cell.borrow().scrollbar_size.clone();
            cell.borrow_mut().scrollbar_size = v;
        }
        {
            let v = cell.borrow().layout_due.clone();
            cell.borrow_mut().layout_due = v;
        }
        let _shared = (cell.borrow(), cell.borrow());
    }
}
