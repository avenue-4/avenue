//! These tests check the file browser's behaviour, including how it interprets properties.
//! The grids are a recording stand-in (the real grid is implemented separately), and directories come from a fake tree behind `fs::FileSystem`.

mod common;
mod value_common;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use av_win::com::{self, WinObject};
use av_win::controls::btn::{self, WinBtnInterface};
use av_win::controls::combo::{self, WinComboInterface};
use av_win::controls::file_browser::fs::{self as bfs, FileSystem};
use av_win::controls::file_browser::grid::{self, CellCoordinates, CellFormat, GridHit, WinGridOps};
use av_win::controls::file_browser::props::prop;
use av_win::controls::file_browser::{
    self as fb, FileListEntry, Selection, WinFileBrowser, WinFileBrowserInterface, as_file_browser, control,
    entry_type, flag, selection_type,
};
use av_win::controls::text_edit;
use av_win::draw::FontInterface;
use av_win::flags::{ENABLED, MODAL, PRIVATE_BUFFER, PRIVATE_BUFFER_ERASE, PRIVATE_BUFFER_TRANSPARENT};
use av_win::ids;
use av_win::message::{Message, WinPayload, msg};
use av_win::platform::{CanvasEvent, WinEventQueue};
use av_win::script_props::{self, ScriptParam};
use av_win::services;
use av_win::testing::MemBuffer;
use av_win::win::{self, WinInterface, WinRef, Window};
use framework::math::Rect;
use framework::variant::VariantValue;

use common::RecFont;
use framework::cast::*;
use value_common::*;

// ---------------------------------------------------------------------------
// The grid stand-in
// ---------------------------------------------------------------------------

/// A window answering WinGridInterface (0xDAA6CE3E) that records the calls and
/// keeps the cell texts.
struct FakeGrid {
    win: Window,
    ctor_flags: u32,
    log: RefCell<Vec<String>>,
    texts: RefCell<BTreeMap<(i32, i32), String>>,
    selection: Cell<(i32, i32)>,
    visible: Cell<bool>,
}

impl WinInterface for FakeGrid {
    av_win::impl_win_plumbing!(win);

    // the WinGridInterface IID a grid answers (the fake has no face for it)
    av_win::win_interface_ids! { FakeGrid { iid grid::IID_IGZWINGRID } }
    fn grid_ops_face(&self) -> Option<&dyn WinGridOps> {
        Some(self)
    }
}

impl FakeGrid {
    fn rec(&self, s: String) {
        self.log.borrow_mut().push(s);
    }
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.borrow_mut())
    }
    fn calls(&self, prefix: &str) -> Vec<String> {
        self.log.borrow().iter().filter(|s| s.starts_with(prefix)).cloned().collect()
    }
    fn text(&self, c: i32, r: i32) -> Option<String> {
        self.texts.borrow().get(&(c, r)).cloned()
    }
    fn column(&self, c: i32) -> Vec<String> {
        self.texts.borrow().iter().filter(|(k, _)| k.0 == c).map(|(_, v)| v.clone()).collect()
    }
}

impl WinGridOps for FakeGrid {
    fn refresh(&self) -> bool {
        self.rec("Refresh".into());
        true
    }
    fn set_grid_flag(&self, f: u32) {
        self.rec(format!("SetFlag({f:#x})"));
    }
    fn clear_grid_flag(&self, f: u32) {
        self.rec(format!("ClearFlag({f:#x})"));
    }
    fn set_default_font(&self, font: Option<Rc<dyn FontInterface>>) {
        self.rec(format!("SetDefaultFont({})", font.is_some()));
    }
    fn set_default_font_color(&self, color: u32, index: i32) {
        self.rec(format!("SetDefaultFontColor({color:#x},{index})"));
    }
    fn set_gutters(&self, l: i32, t: i32, r: i32, b: i32) {
        self.rec(format!("SetGutters({l},{t},{r},{b})"));
    }
    fn set_outline_use(&self, on: bool, color: u32) {
        self.rec(format!("SetOutlineUse({on},{color:#x})"));
    }
    fn act_like_a_listbox(&self, columns: i32, a: i32, b: bool) {
        self.rec(format!("ActLikeAListbox({columns},{a},{b})"));
    }
    fn scroll_to_row(&self, row: i32) {
        self.rec(format!("ScrollToRow({row})"));
    }
    fn get_selection(&self) -> (bool, i32, i32) {
        let (c, r) = self.selection.get();
        (true, c, r)
    }
    fn set_selection(&self, column: i32, row: i32) {
        self.rec(format!("SetSelection({column},{row})"));
        self.selection.set((column, row));
    }
    fn add_cell_to_selection(&self, column: i32, row: i32, select: bool) {
        self.rec(format!("AddCellToSelection({column},{row},{select})"));
        self.selection.set((column, row));
    }
    fn clear_selection(&self) {
        self.rec("ClearSelection".into());
    }
    fn get_cell_used_range(&self) -> Rect {
        let bottom = self.texts.borrow().keys().map(|k| k.1).max().unwrap_or(-1);
        Rect::new(0, 0, 0, bottom)
    }
    fn set_background_color(&self, color: u32) {
        self.rec(format!("SetBackgroundColor({color:#x})"));
    }
    fn set_grid_colors(&self, a: u32, b: u32) {
        self.rec(format!("SetGridColors({a:#x},{b:#x})"));
    }
    fn set_column_width(&self, column: i32, count: i32, width: i32) {
        self.rec(format!("SetColumnWidth({column},{count},{width})"));
    }
    fn set_row_height(&self, row: i32, count: i32, height: i32) {
        self.rec(format!("SetRowHeight({row},{count},{height})"));
    }
    fn set_cell_format(&self, column: i32, row: i32, format: &CellFormat) {
        self.rec(format!("SetCellFormat({column},{row},{})", format.byte_0x22));
    }
    fn clear_all_cells(&self) {
        self.rec("ClearAllCells".into());
        self.texts.borrow_mut().clear();
    }
    fn is_cell_visible(&self, column: i32, row: i32) -> bool {
        self.rec(format!("IsCellVisible({column},{row})"));
        self.visible.get()
    }
    fn set_first_visible_cell(&self, column: i32, row: i32) {
        self.rec(format!("SetFirstVisibleCell({column},{row})"));
    }
    fn get_cell_text_value(&self, column: i32, row: i32) -> Option<String> {
        self.text(column, row)
    }
    fn set_cell_text_value(&self, column: i32, row: i32, text: &[u8], len: i32, a: i32, b: bool) {
        let t = if len < 0 { text } else { &text[..(len.wrap::<usize>()).min(text.len())] };
        let s = String::from_utf8_lossy(t).into_owned();
        self.rec(format!("SetCellText({column},{row},{s:?},{len},{a},{b})"));
        self.texts.borrow_mut().insert((column, row), s);
    }
    fn set_cell_bitmap(&self, column: i32, row: i32, image: Option<Rc<dyn av_win::draw::BufferInterface>>, a: i32) {
        self.rec(format!("SetCellBitmap({column},{row},{},{a})", image.is_some()));
    }
    fn make_drop_down(&self) {
        self.rec("MakeDropDown".into());
    }
}

thread_local! {
    static GRID_FLAGS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

/// The `new WinGrid(flags)` the browser falls back to.
// The browser's grid factory hook returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn fake_grid(flags: u32) -> Option<WinRef> {
    GRID_FLAGS.with(|g| g.borrow_mut().push(flags));
    let g = win::finish_new(FakeGrid {
        win: Window::new(),
        ctor_flags: flags,
        log: RefCell::new(Vec::new()),
        texts: RefCell::new(BTreeMap::new()),
        selection: Cell::new((0, 0)),
        visible: Cell::new(true),
    });
    Some(g as WinRef)
}

fn fake(w: &WinRef) -> &FakeGrid {
    (&**w as &dyn std::any::Any).downcast_ref::<FakeGrid>().expect("fake grid")
}

// ---------------------------------------------------------------------------
// The directory stand-in
// ---------------------------------------------------------------------------

/// Directory path to its (sub-directories, files).
type FakeTree = BTreeMap<String, (Vec<String>, Vec<String>)>;

/// Directories (with a trailing '/') and their entries in directory order.
#[derive(Default)]
struct FakeFs {
    tree: RefCell<FakeTree>,
    log: RefCell<Vec<String>>,
}

fn norm(p: &str) -> String {
    if p.ends_with('/') { p.to_string() } else { format!("{p}/") }
}

impl FakeFs {
    fn new(dirs: &[(&str, &[&str], &[&str])]) -> Rc<FakeFs> {
        let f = FakeFs::default();
        for (p, d, files) in dirs {
            f.tree.borrow_mut().insert(
                norm(p),
                (
                    d.iter().map(std::string::ToString::to_string).collect(),
                    files.iter().map(std::string::ToString::to_string).collect(),
                ),
            );
        }
        Rc::new(f)
    }
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.borrow_mut())
    }
}

impl FileSystem for FakeFs {
    fn does_directory_exist(&self, path: &str) -> bool {
        self.tree.borrow().contains_key(&norm(path))
    }
    fn create_directory(&self, path: &str) -> bool {
        self.log.borrow_mut().push(format!("create {path}"));
        let p = norm(path);
        let trimmed = p.trim_end_matches('/');
        let Some(cut) = trimmed.rfind('/') else { return false };
        let (parent, name) = (trimmed[..=cut].to_string(), trimmed[cut + 1..].to_string());
        let mut t = self.tree.borrow_mut();
        if t.contains_key(&p) || !t.contains_key(&parent) {
            return false;
        }
        t.get_mut(&parent).unwrap().0.push(name);
        t.insert(p, (Vec::new(), Vec::new()));
        true
    }
    fn remove_directory(&self, path: &str, recursive: bool) -> bool {
        self.log.borrow_mut().push(format!("remove {path} {recursive}"));
        let p = norm(path);
        let mut t = self.tree.borrow_mut();
        if !t.contains_key(&p) {
            return false;
        }
        t.retain(|k, _| !k.starts_with(&p));
        let trimmed = p.trim_end_matches('/');
        if let Some(cut) = trimmed.rfind('/') {
            let (parent, name) = (trimmed[..=cut].to_string(), &trimmed[cut + 1..]);
            if let Some(e) = t.get_mut(&parent) {
                e.0.retain(|d| d != name);
            }
        }
        true
    }
    fn read_entries(&self, path: &str, directories: bool) -> Vec<String> {
        self.log.borrow_mut().push(format!("read {path} {directories}"));
        self.tree
            .borrow()
            .get(&norm(path))
            .map(|(d, f)| if directories { d.clone() } else { f.clone() })
            .unwrap_or_default()
    }
}

// ---------------------------------------------------------------------------
// The notification target
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Payload {
    None,
    Selection(Selection),
    Path(String),
}

/// A parent that records every message with what its `obj` carries.
struct Notes {
    win: Window,
    log: RefCell<Vec<(u32, u64, u64, Payload)>>,
}

impl WinInterface for Notes {
    av_win::impl_win_plumbing!(win);

    fn do_message(&self, m: &mut Message) -> bool {
        let p = match m.obj.as_ref() {
            Some(o) => {
                if let Some(s) = m.file_browser_selection() {
                    Payload::Selection((*s).clone())
                } else if let Some(s) = m.file_browser_path() {
                    Payload::Path((*s).clone())
                } else {
                    let _ = o;
                    Payload::None
                }
            }
            None => Payload::None,
        };
        self.log.borrow_mut().push((m.msg_type, m.p1, m.p2, p));
        win::base::do_message(self, m)
    }
}

impl Notes {
    fn of(&self, t: u32) -> Vec<(u64, u64, Payload)> {
        self.log.borrow().iter().filter(|m| m.0 == t).map(|m| (m.1, m.2, m.3.clone())).collect()
    }
    fn browser_notes(&self) -> Vec<(u32, Payload)> {
        self.log
            .borrow()
            .iter()
            .filter(|m| {
                matches!(
                    m.0,
                    fb::NOTIFY_SELECTION_CHANGED | fb::NOTIFY_SELECTION_DOUBLE_CLICK | fb::NOTIFY_PATH_CHANGED
                )
            })
            .map(|m| (m.0, m.3.clone()))
            .collect()
    }
    fn clear(&self) {
        self.log.borrow_mut().clear();
    }
}

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

struct Setup {
    e: Env,
    _font: Rc<RecFont>,
    fs: Rc<FakeFs>,
    notes: Rc<Notes>,
}

/// The tree the tests browse. `SplitDirectory` drops the leading '/' of a Mac-style path: "/home/" has no parent, so browsing happens one level down; "c:/" is a Windows-style drive.
fn tree() -> Rc<FakeFs> {
    FakeFs::new(&[
        ("/", &["home"], &["root.txt"]),
        ("/home/", &["data"], &[]),
        ("/home/data/", &["zeta", "Alpha", "beta"], &["b.txt", "A.SC4", "c.sc4", "notes"]),
        ("/home/data/Alpha/", &[], &["x.sc4"]),
        ("/home/data/beta/", &[], &[]),
        ("/home/data/zeta/", &[], &[]),
        ("c:/", &["games"], &[]),
        ("c:/games/", &["maps"], &[]),
        ("c:/games/maps/", &[], &["m.sc4"]),
    ])
}

/// The screen, an 8 x 12 system font (0x68963C4C), the grid stand-in, the
/// fake tree and a recording parent at (0, 0) .. (640, 480).
fn setup() -> Setup {
    let e = env();
    let font = RecFont::new(8, 12);
    services::wcm().expect("wcm").set_system_font(fb::SYS_FONT_DEFAULT, Some(font.clone()));
    grid::set_grid_ctor(Some(fake_grid));
    // GetClassObject(WinGrid) answers first: the stand-in replaces the
    // real grid class for these tests.
    av_win::com::add_cls(av_win::ids::CLSID_GZWIN_GRID, || {
        fake_grid(grid::GRID_CTOR_FLAGS).map(av_win::com::WinObject::Win)
    });
    let fs = tree();
    bfs::set_file_system(Some(fs.clone()));
    let notes = win::finish_new(Notes { win: Window::new(), log: RefCell::new(Vec::new()) });
    let n: WinRef = notes.clone();
    let main = e.wm.get_main_window().expect("main");
    assert!(main.child_add(&n));
    n.set_area(0, 0, 640, 480);
    Setup { e, _font: font, fs, notes }
}

/// A browser, ID 77, prepared by `before` and then added (Init) to the
/// recording parent.
fn browser_with(s: &Setup, before: impl FnOnce(&WinFileBrowser)) -> Rc<WinFileBrowser> {
    let b = WinFileBrowser::new();
    b.set_id(77);
    before(&b);
    let w: WinRef = b.clone();
    let n: WinRef = s.notes.clone();
    assert!(n.child_add(&w));
    b
}

fn browser(s: &Setup) -> Rc<WinFileBrowser> {
    browser_with(s, |_| {})
}

fn names(b: &WinFileBrowser) -> Vec<(u32, String)> {
    b.file_list().into_iter().map(|e| (e.kind, e.name)).collect()
}

fn selection_note(n: &Notes) -> Option<Selection> {
    n.browser_notes().into_iter().rev().find_map(|(t, p)| match (t, p) {
        (fb::NOTIFY_SELECTION_CHANGED, Payload::Selection(s)) => Some(s),
        _ => None,
    })
}

fn grid_msg(t: u32, g: &WinRef, p2: u64) -> Message {
    Message::new(t, g.win().handle(), p2, 0)
}

fn command(code: u32, id: u32) -> Message {
    Message::new(msg::COMMAND, u64::from(code), u64::from(id), 0)
}

const P: u32 = entry_type::PARENT;
const D: u32 = entry_type::DIRECTORY;
const F: u32 = entry_type::FILE;

fn txt(v: &str) -> String {
    v.to_string()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn constants_match_the_binary() {
    assert_eq!(fb::CLSID_GZWIN_FILE_BROWSER, 447032996);
    assert_eq!(fb::IID_IGZWINFILEBROWSER, 0x3AA5_2E64);
    assert_eq!(fb::IID_IGZWINFILEBROWSER, 983903844);
    // HandleSelectionChange / DoMessage: 2059301379; HandleSelectionDoubleClick and UpdatePath.
    assert_eq!(fb::NOTIFY_SELECTION_CHANGED, 2059301379);
    assert_eq!((fb::NOTIFY_SELECTION_DOUBLE_CLICK, fb::NOTIFY_PATH_CHANGED), (0x7ABE_7204, 0x7ABE_7205));
    // The control IDs set when the controls are added, as signed immediates: -1163567792 ...
    assert_eq!(control::DRIVE_LIST.cast_signed(), -1163567792);
    assert_eq!(control::FILE_LIST.cast_signed(), -1163567787);
    assert_eq!(control::FILE_TYPE_TEXT.cast_signed(), -1163567780);
    assert_eq!(control::COUNT, 13);
    // FileListEntry types (UpdateFileList: -1163361023 / -1163361022 / -1163361021).
    assert_eq!(
        (P.cast_signed(), D.cast_signed(), F.cast_signed(), entry_type::FILE_ALT.cast_signed()),
        (-1163361023, -1163361022, -1163361021, -1163361005)
    );
    // The rect constants (__ZL…Default in __TEXT,__const).
    assert_eq!(fb::rect_default::DRIVE_LIST, Rect::new(64, 4, 310, 26));
    assert_eq!(fb::rect_default::FILE_LIST, Rect::new(4, 32, 390, 170));
    assert_eq!(fb::rect_default::OK, Rect::new(316, 178, 390, 200));
    assert_eq!(fb::rect_default::DRIVE_BUTTON, Rect::new(312, 7, 326, 25));
    // The SZ_DEFAULT_* strings (__DATA,__data pointers).
    assert_eq!((fb::text_default::PARENT_DIRECTORY, fb::text_default::NEW_DIRECTORY_NAME), ("..", "New Folder"));
    assert_eq!(
        (fb::text_default::DIRECTORY, fb::text_default::FILE_NAME, fb::text_default::FILE_TYPE),
        ("Look in:", "File name:", "Files of type:")
    );
    assert_eq!((fb::text_default::ELLIPSIS, fb::text_default::ALL_FILES), ("...", "*"));
    // Init: SetW(396), SetH(236), f4ac = -8613633, SystemFont(1754676300).
    assert_eq!((fb::DEFAULT_W, fb::DEFAULT_H), (396, 236));
    assert_eq!(fb::BACKGROUND_COLOR.cast_signed(), -8613633);
    assert_eq!(fb::SYS_FONT_DEFAULT, 1754676300);
    assert_eq!((fb::SYS_BMP_PARENT_BUTTON, fb::SYS_BMP_NEW_DIRECTORY_BUTTON), (1748874469, 1748874470));
    assert_eq!(fb::SYS_BMP_DOWN_ARROW, 1754676952);
    assert_eq!(fb::TEXT_ELLIPSIS, 1400356401);
    // The grid: GetClassObject(-626607681, -626607682), else new WinGrid(105471).
    assert_eq!(
        (grid::CLSID_GZWIN_GRID.cast_signed(), grid::IID_IGZWINGRID.cast_signed(), grid::GRID_CTOR_FLAGS),
        (-626607681, -626607682, 105471)
    );
    assert_eq!(grid::notify::SELECTION_CHANGED.cast_signed(), -1709878574);
    assert_eq!(grid::notify::CLICK_OUTSIDE.cast_signed(), -1709878569);
}

#[test]
fn ctor_defaults_and_interfaces() {
    let _s = setup();
    let b = WinFileBrowser::new();
    assert_eq!(b.get_browser_flags(), flag::DEFAULT);
    assert_eq!(b.get_file_sort(), (0, 2));
    assert_eq!(b.get_directory_sort(), 0);
    assert_eq!((b.get_row_height(), b.get_drive_list_size(), b.column_count()), (20, 8, 0));
    assert_eq!(b.get_gutters(), (0, 0, 0));
    assert_eq!(b.get_parent_directory_text(), "..");
    assert!(!b.get_outline_use());
    assert!(b.get_background_transparent());
    assert_eq!(b.get_line_grid(), (true, 0));
    for id in control::FIRST..control::FIRST + control::COUNT.trunc::<u32>() {
        assert!(b.is_control_enabled(id));
        assert!(b.control(id).is_none());
    }
    let lay = b.layout();
    assert_eq!((lay[0].used, lay[0].column, lay[0].width), (true, 0, 10));
    assert_eq!((lay[1].used, lay[1].column), (true, 2));
    assert_eq!((lay[5].used, lay[5].column, lay[5].width), (true, 1, 2));
    assert!(!lay[2].used && lay[2].column == -1);
    // Before Init the column count is 0: the three-field getter returns its
    // {5, 5, 5} start values untouched.
    assert_eq!(b.get_file_list_layout3(), (5, 5, 5));
    assert!(b.query_interface(fb::IID_IGZWINFILEBROWSER));
    assert!(b.query_interface(ids::IID_IGZWIN));
    let w: WinRef = b.clone();
    assert!(as_file_browser(&*w).is_some());
    assert!(Rc::ptr_eq(&b.as_igzwin().unwrap(), &w));
    let made = com::create_window(fb::CLSID_GZWIN_FILE_BROWSER).expect("director class");
    assert!(as_file_browser(&*made).is_some());
}

#[test]
fn init_builds_the_children_and_lists_the_known_directory() {
    let s = setup();
    let b = browser_with(&s, |b| {
        b.add_filter_set_description("All files", 0);
        b.add_filter_set_description("Cities", 1);
        b.add_filter("*.sc4", None, 3, 1);
    });
    assert_eq!((b.get_w(), b.get_h()), (396, 236));
    // No drives on the Mac: the known initial directory is "/", and the
    // empty current directory takes it.
    assert!(b.drives().is_empty());
    assert_eq!(b.known_initial_directory(), "/");
    assert_eq!(b.current_directory(), "/");
    // Every control but the drive popup, in AddControls' order.
    // children() is front to back: the last added first.
    let kids: Vec<u32> = b.win().children().iter().rev().map(|c| c.get_id()).collect();
    assert_eq!(
        kids,
        [
            control::DRIVE_LIST,
            control::DRIVE_BUTTON,
            control::FILE_LIST,
            control::PARENT_BUTTON,
            control::NEW_DIRECTORY_BUTTON,
            control::FILE_NAME_EDIT,
            control::FILE_TYPE_COMBO,
            control::OK_BUTTON,
            control::CANCEL_BUTTON,
            control::DIRECTORY_TEXT,
            control::FILE_NAME_TEXT,
            control::FILE_TYPE_TEXT,
        ]
    );
    assert!(b.control(control::DRIVE_POPUP).is_none());
    assert_eq!(b.control(control::OK_BUTTON).unwrap().get_caption(), "OK");
    assert_eq!(b.control(control::FILE_TYPE_TEXT).unwrap().get_caption(), "Files of type:");
    assert_eq!(b.control(control::FILE_LIST).unwrap().get_area(), Rect::new(4, 32, 390, 170));
    // Both grids came from `new WinGrid(105471)`.
    assert_eq!(GRID_FLAGS.with(|g| g.borrow().clone()), [105471, 105471]);
    assert_eq!(fake(&b.control(control::FILE_LIST).unwrap()).ctor_flags, 105471);
    // The drive list: a two-column list one row high.
    let dl = b.control(control::DRIVE_LIST).unwrap();
    assert_eq!(dl.get_h(), 22);
    let white = 0xFFFFFF;
    assert_eq!(
        fake(&dl).take(),
        [
            txt("ActLikeAListbox(2,0,true)"),
            txt("SetDefaultFont(true)"),
            txt("SetGridColors(0x40000000,0x40000000)"),
            format!("SetBackgroundColor({white:#x})"),
            txt("SetGutters(1,1,1,1)"),
            txt("SetOutlineUse(true,0x0)"),
            txt("SetDefaultFontColor(0x0,0)"),
            format!("SetDefaultFontColor({white:#x},1)"),
            txt("ClearFlag(0x800)"),
            txt("ClearFlag(0x2)"),
            txt("ClearFlag(0x4)"),
            txt("SetFlag(0x20000)"),
            txt("SetCellFormat(-1,-1,6)"),
        ]
    );
    // The filter sets went to the combo; the current set is shown.
    let cw = b.control(control::FILE_TYPE_COMBO).unwrap();
    let c = combo::as_combo(&*cw).unwrap();
    assert_eq!(
        (c.get_string_from_index(0), c.get_string_from_index(1), c.get_string_from_index(2)),
        (Some(txt("All files")), Some(txt("Cities")), None)
    );
    assert_eq!(c.get_selection(), 0);
    assert!(!c.get_editable());
    // The defaults Init sets.
    assert_eq!(b.get_gutters(), (5, 5, 5));
    assert_eq!((b.get_icon_column_width(), b.get_type_column_width()), (20, 20));
    assert_eq!(b.get_line_grid(), (false, grid::COLOR_DEFAULT));
    assert!(b.get_outline_use());
    assert_eq!(b.get_highlight_color(), (0xFFFFFF, av_win::types::pack_rgb(8, 36, 107)));
    let f = b.cell_formats();
    assert_eq!((f[2].byte_0x22, f[3].byte_0x22, f[0].byte_0x22), (6, 6, 0));
    assert!(b.get_flag(PRIVATE_BUFFER_TRANSPARENT) && b.get_flag(PRIVATE_BUFFER_ERASE));
    for k in 0..fb::ICON_COUNT {
        assert!(b.icon(k).is_some(), "icon {k}");
    }
    assert!(b.button_image(2).is_some() && b.button_image(3).is_some());
    assert!(!b.is_layout_due());
    // "/" has no parent: no parent entry, the parent button disabled.
    assert_eq!(names(&b), [(D, txt("home")), (F, txt("root.txt"))]);
    assert!(!b.control(control::PARENT_BUTTON).unwrap().get_flag(ENABLED));
    // UpdatePath notified the path, HandleSelectionChange the first row.
    let n = s.notes.browser_notes();
    assert_eq!(n[0], (fb::NOTIFY_PATH_CHANGED, Payload::Path(txt("/"))));
    assert_eq!(
        n.last().unwrap(),
        &(
            fb::NOTIFY_SELECTION_CHANGED,
            Payload::Selection(Selection {
                kind: 1,
                filter: 0,
                path: txt("/home/"),
                directory: txt("/"),
                file_name: txt("home/")
            })
        )
    );
}

#[test]
fn file_list_rows_columns_and_sort() {
    let s = setup();
    let b = browser(&s);
    let g = b.control(control::FILE_LIST).unwrap();
    fake(&g).take();
    s.notes.clear();
    assert!(b.change_directory("/home/data/"));
    // The parent entry, the directories by lowered name, the files by name.
    assert_eq!(
        names(&b),
        [
            (P, txt("..")),
            (D, txt("Alpha")),
            (D, txt("beta")),
            (D, txt("zeta")),
            (F, txt("A.SC4")),
            (F, txt("b.txt")),
            (F, txt("c.sc4")),
            (F, txt("notes"))
        ]
    );
    assert!(b.control(control::PARENT_BUTTON).unwrap().get_flag(ENABLED));
    let log = fake(&g).take();
    // Cleared first; the columns (icon 0, spacer 1, name 2): 386 - 2, less
    // the scrollbar (8 rows > 138 / 20), the icon and the spacer.
    assert_eq!(&log[..2], ["ClearSelection", "ClearAllCells"]);
    let widths: Vec<&String> = log.iter().filter(|l| l.starts_with("SetColumnWidth")).collect();
    assert_eq!(widths, ["SetColumnWidth(0,1,20)", "SetColumnWidth(1,1,2)", "SetColumnWidth(2,1,342)"]);
    assert_eq!(b.layout()[1].width, 342);
    // One row: spacer format, icon, icon format, name text, name format.
    let row0: Vec<&String> = log
        .iter()
        .filter(|l| l.starts_with("SetCell") && (l.contains("(1,0,") || l.contains("(0,0,") || l.contains("(2,0,")))
        .collect();
    assert_eq!(
        row0,
        [
            "SetCellFormat(1,0,6)",
            "SetCellBitmap(0,0,true,1)",
            "SetCellFormat(0,0,6)",
            "SetCellText(2,0,\"..\",-1,1,false)",
            "SetCellFormat(2,0,0)"
        ]
    );
    assert_eq!(fake(&g).column(2), ["..", "Alpha", "beta", "zeta", "A.SC4", "b.txt", "c.sc4", "notes"]);
    let tail: Vec<&String> = log.iter().skip_while(|l| !l.starts_with("SetRowHeight")).collect();
    assert_eq!(
        tail,
        ["SetRowHeight(0,8,20)", "ScrollToRow(0)", "AddCellToSelection(0,0,true)", "Refresh", "IsCellVisible(0,0)"]
    );
    // The path notification, then the selection of row 0 (the parent).
    assert_eq!(
        s.notes.browser_notes(),
        [
            (fb::NOTIFY_PATH_CHANGED, Payload::Path(txt("/home/data/"))),
            (
                fb::NOTIFY_SELECTION_CHANGED,
                Payload::Selection(Selection {
                    kind: 0,
                    filter: 0,
                    path: txt("/home/data/../"),
                    directory: txt("/home/data/"),
                    file_name: txt("../")
                })
            ),
        ]
    );
    // Extension sort, descending; directories descending (order 1) after
    // nothing changes the type order (0 / 1: directories first).
    b.set_file_sort(3, 0);
    b.set_directory_sort(1);
    b.update_file_list();
    assert_eq!(
        names(&b),
        [
            (P, txt("..")),
            (D, txt("zeta")),
            (D, txt("beta")),
            (D, txt("Alpha")),
            (F, txt("b.txt")),
            (F, txt("A.SC4")),
            (F, txt("c.sc4")),
            (F, txt("notes"))
        ]
    );
    // Directory order 2: files first, directories ascending.
    b.set_file_sort(1, 0);
    b.set_directory_sort(2);
    b.update_file_list();
    assert_eq!(
        names(&b),
        [
            (P, txt("..")),
            (F, txt("notes")),
            (F, txt("c.sc4")),
            (F, txt("b.txt")),
            (F, txt("A.SC4")),
            (D, txt("Alpha")),
            (D, txt("beta")),
            (D, txt("zeta"))
        ]
    );
    // Flags: without 1 no parent entry, without 4 no directories, without 8 no files.
    b.set_directory_sort(0);
    b.set_file_sort(0, 2);
    b.clear_browser_flag(flag::SHOW_PARENT);
    assert_eq!(names(&b)[0], (D, txt("Alpha")));
    b.clear_browser_flag(flag::SHOW_FILES);
    assert_eq!(names(&b), [(D, txt("Alpha")), (D, txt("beta")), (D, txt("zeta"))]);
    b.set_browser_flags(flag::SHOW_FILES);
    assert_eq!(names(&b).len(), 4);
}

#[test]
fn sort_function_matches_file_browser_sort_function() {
    let e = |kind: u32, name: &str| FileListEntry { kind, name: name.into(), ..Default::default() };
    let (parent, dir_a, dir_b, f1, f2) = (e(P, ".."), e(D, "a"), e(D, "B"), e(F, "x.TXT"), e(F, "X.dat"));
    // The parent entry is before everything (also before itself).
    assert!(fb::file_browser_sort(&parent, &parent, 0, 0, 0));
    assert!(!fb::file_browser_sort(&dir_a, &parent, 0, 0, 0));
    // Types by their low nibble: directories first for orders 0 / 1.
    assert!(fb::file_browser_sort(&dir_a, &f1, 0, 0, 1) && !fb::file_browser_sort(&dir_a, &f1, 0, 0, 2));
    // Directories: lowered names, descending for orders 1 / 3.
    assert!(fb::file_browser_sort(&dir_a, &dir_b, 0, 0, 0) && fb::file_browser_sort(&dir_b, &dir_a, 0, 0, 3));
    // Files: the primary key on lowered names ("x.dat" < "x.txt"), or
    // descending.
    assert!(fb::file_browser_sort(&f2, &f1, 0, 2, 0));
    assert!(fb::file_browser_sort(&f1, &f2, 1, 3, 0));
    // Equal lowered names fall to the secondary key, which then finds them
    // equal too (the extension is part of the name).
    let (h1, h2) = (e(F, "Readme.TXT"), e(F, "README.txt"));
    assert!(!fb::file_browser_sort(&h1, &h2, 0, 2, 0) && !fb::file_browser_sort(&h2, &h1, 0, 2, 0));
    // Equal extensions under an extension key fall to the secondary key.
    let (g1, g2) = (e(F, "b.sc4"), e(F, "a.SC4"));
    assert!(fb::file_browser_sort(&g2, &g1, 2, 0, 0) && !fb::file_browser_sort(&g1, &g2, 2, 0, 0));
    assert!(fb::file_browser_sort(&g1, &g2, 3, 1, 0));
    // Unknown keys are "not before".
    assert!(!fb::file_browser_sort(&f2, &f1, 9, 0, 0));
    assert!(!fb::file_browser_sort(&g2, &g1, 2, 9, 0));
    // The alternative file type sorts like a file.
    let alt = e(entry_type::FILE_ALT, "a.txt");
    assert!(fb::file_browser_sort(&alt, &f1, 0, 0, 0));
}

#[test]
fn filters_sets_and_the_type_combo() {
    let s = setup();
    let b = browser_with(&s, |b| {
        b.add_filter_set_description("All", 0);
        b.add_filter_set_description("Cities", 1);
        b.add_filter("*.SC4", None, 3, 1);
        b.add_filter("notes", None, 4, 1);
    });
    b.change_directory("/home/data/");
    assert_eq!(names(&b).len(), 8);
    // The combo's change notification selects the set (case-insensitive match).
    let cw = b.control(control::FILE_TYPE_COMBO).unwrap();
    combo::as_combo(&*cw).unwrap().set_selection(1, false);
    let mut m = command(combo::NOTIFY_COMBO_CHANGED, control::FILE_TYPE_COMBO);
    b.do_message(&mut m);
    assert_eq!(b.current_filter_set(), 1);
    assert!(b.is_layout_due());
    b.update_file_list();
    let files: Vec<String> = b.file_list().into_iter().filter(|e| e.kind == F).map(|e| e.name).collect();
    assert_eq!(files, ["A.SC4", "c.sc4", "notes"]);
    // Case-sensitive patterns.
    b.set_case_sensitive_filters(true);
    b.update_file_list();
    let files: Vec<String> = b.file_list().into_iter().filter(|e| e.kind == F).map(|e| e.name).collect();
    assert_eq!(files, ["A.SC4", "notes"]);
    // GetFilter / RemoveFilter; set -1 is the current one.
    assert_eq!(b.get_filter(1, u32::MAX).map(|f| (f.0, f.2)), Some((txt("notes"), 4)));
    assert!(b.remove_filter_by_pattern("notes", 1));
    assert!(!b.remove_filter_by_pattern("NOTES", 1));
    assert!(b.remove_filter_by_id(3, u32::MAX));
    assert!(!b.remove_filter_by_id(3, 1));
    // An empty set passes everything; a set past the end is refused.
    b.update_file_list();
    assert_eq!(names(&b).len(), 8);
    assert!(!b.set_current_filter_set(2));
    // RemoveAllFilters: no sets, set 0 (the descriptions stay).
    assert!(b.remove_all_filters());
    assert_eq!(b.current_filter_set(), 0);
    let (sets, descs) = b.filter_sets();
    assert!(sets.is_empty());
    assert_eq!(descs, ["All", "Cities"]);
}

#[test]
fn navigation_double_clicks_and_the_parent_button() {
    let s = setup();
    let b = browser(&s);
    b.change_directory("/home/data/");
    s.notes.clear();
    let g = b.control(control::FILE_LIST).unwrap();
    // A double click on a cell (hit 5) of the "Alpha" row (1).
    let mut m = grid_msg(grid::notify::DOUBLE_CLICK, &g, 0).with_payload(WinPayload::GridHit(Rc::new(GridHit {
        result: grid::HIT_CELL,
        column: 2,
        row: 1,
    })));
    b.do_message(&mut m);
    assert_eq!(b.current_directory(), "/home/data/Alpha/");
    let n = s.notes.browser_notes();
    assert_eq!(
        n[0],
        (
            fb::NOTIFY_SELECTION_DOUBLE_CLICK,
            Payload::Selection(Selection {
                kind: 1,
                filter: 0,
                path: txt("/home/data/Alpha/"),
                directory: txt("/home/data/"),
                file_name: txt("Alpha/")
            })
        )
    );
    assert_eq!(n[1], (fb::NOTIFY_PATH_CHANGED, Payload::Path(txt("/home/data/Alpha/"))));
    assert_eq!(names(&b), [(P, txt("..")), (F, txt("x.sc4"))]);
    // A hit that is not a cell does nothing.
    s.notes.clear();
    let mut m = grid_msg(grid::notify::DOUBLE_CLICK, &g, 0).with_payload(WinPayload::GridHit(Rc::new(GridHit {
        result: 4,
        column: 2,
        row: 0,
    })));
    b.do_message(&mut m);
    assert!(s.notes.browser_notes().is_empty());
    // A double click on a file only notifies.
    let mut m = grid_msg(grid::notify::DOUBLE_CLICK, &g, 0).with_payload(WinPayload::GridHit(Rc::new(GridHit {
        result: grid::HIT_CELL,
        column: 2,
        row: 1,
    })));
    b.do_message(&mut m);
    assert_eq!(b.current_directory(), "/home/data/Alpha/");
    assert_eq!(
        s.notes.browser_notes(),
        [(
            fb::NOTIFY_SELECTION_DOUBLE_CLICK,
            Payload::Selection(Selection {
                kind: 2,
                filter: 0,
                path: txt("/home/data/Alpha/x.sc4"),
                directory: txt("/home/data/Alpha/"),
                file_name: txt("x.sc4")
            })
        )]
    );
    // The parent entry goes up.
    let mut m = grid_msg(grid::notify::DOUBLE_CLICK, &g, 0).with_payload(WinPayload::GridHit(Rc::new(GridHit {
        result: grid::HIT_CELL,
        column: 0,
        row: 0,
    })));
    b.do_message(&mut m);
    assert_eq!(b.current_directory(), "/home/data/");
    // The parent button (activation notification of 0xBAA55D53) too.
    let mut m = command(btn::NOTIFY_ACTIVATED, control::PARENT_BUTTON);
    b.do_message(&mut m);
    assert_eq!(b.current_directory(), "/home/");
    // SplitDirectory gives "/home/" one part: no parent entry, no way up,
    // the parent button disabled.
    assert!(!b.go_to_parent_directory());
    assert_eq!(names(&b), [(D, txt("data"))]);
    assert!(!b.control(control::PARENT_BUTTON).unwrap().get_flag(ENABLED));
    // ChangeDirectory refuses a missing directory; the default location
    // falls back to the known initial directory.
    assert!(!b.change_directory("/nowhere/"));
    assert_eq!(b.current_directory(), "/home/");
    assert!(b.set_default_directory_location("/home/data/zeta/"));
    assert_eq!(b.get_current_directory_location(), "/home/data/zeta/");
    assert!(!b.set_default_directory_location("/gone/"));
    assert_eq!(b.get_default_directory_location(), "/");
    // A current directory that vanished falls back on UpdatePath.
    b.set_current_directory_location("/home/data/beta/");
    s.fs.tree.borrow_mut().remove("/home/data/beta/");
    b.update_path();
    assert_eq!(b.current_directory(), "/");
}

#[test]
fn new_directory_flow() {
    let s = setup();
    let b = browser(&s);
    b.change_directory("/home/data/");
    s.fs.take();
    let g = b.control(control::FILE_LIST).unwrap();
    fake(&g).take();
    // The new-directory button (0xBAA55D54).
    let mut m = command(btn::NOTIFY_ACTIVATED, control::NEW_DIRECTORY_BUTTON);
    b.do_message(&mut m);
    assert_eq!(s.fs.take()[0], "create /home/data/New Folder/");
    assert!(names(&b).contains(&(D, txt("New Folder"))));
    // The lists were rebuilt and the grid scrolled to the new row (3:
    // "..", "Alpha", "beta", "New Folder").
    let log = fake(&g).take();
    assert_eq!(&log[log.len() - 2..], ["ScrollToRow(3)", "IsCellVisible(0,3)"]);
    // Taken names get " (2)", " (3)", …
    assert!(b.create_new_directory());
    assert!(b.create_new_directory());
    let created: Vec<String> = s.fs.take().into_iter().filter(|l| l.starts_with("create")).collect();
    assert_eq!(created, ["create /home/data/New Folder (2)/", "create /home/data/New Folder (3)/"]);
    // Another name; a refused creation is false.
    b.set_new_directory_name("Saves");
    fake(&g).visible.set(false);
    assert!(b.create_new_directory());
    let log = fake(&g).take();
    let row = names(&b).iter().position(|n| n.1 == "Saves").unwrap().trunc::<i32>();
    assert_eq!(
        &log[log.len() - 3..],
        [format!("ScrollToRow({row})"), format!("IsCellVisible(0,{row})"), format!("SetFirstVisibleCell(0,{row})")]
    );
    assert!(!b.change_directory("/nowhere/"));
    s.fs.tree.borrow_mut().remove("/home/data/");
    assert!(!b.create_new_directory());
}

#[test]
fn delete_directory_only_below_the_current_one() {
    let s = setup();
    let b = browser(&s);
    b.change_directory("/home/data/");
    s.fs.take();
    assert!(!b.delete_directory("/elsewhere/zeta/"));
    assert!(!b.delete_directory("/home/data/"));
    assert!(s.fs.take().is_empty());
    assert!(b.delete_directory("/home/data/zeta/"));
    assert_eq!(s.fs.take()[0], "remove /home/data/zeta/ true");
    assert!(!names(&b).contains(&(D, txt("zeta"))));
    // Missing: RemoveDirectoryA fails.
    assert!(!b.delete_directory("/home/data/zeta/"));
}

#[test]
fn selection_changes_fill_the_name_field_and_notify() {
    let s = setup();
    let b = browser(&s);
    b.change_directory("/home/data/");
    s.notes.clear();
    let g = b.control(control::FILE_LIST).unwrap();
    let edit = b.control(control::FILE_NAME_EDIT).unwrap();
    // The grid's selection notification for row 5 ("b.txt").
    let mut m = grid_msg(grid::notify::SELECTION_CHANGED, &g, 0)
        .with_payload(WinPayload::FileBrowserCell(Rc::new(CellCoordinates { column: 2, row: 5 })));
    b.do_message(&mut m);
    assert_eq!(b.selected_row(), 5);
    let sel = Selection {
        kind: selection_type::FILE,
        filter: 0,
        path: txt("/home/data/b.txt"),
        directory: txt("/home/data/"),
        file_name: txt("b.txt"),
    };
    assert_eq!(selection_note(&s.notes), Some(sel.clone()));
    assert_eq!(text_edit::query_text_edit(&*edit).unwrap().get_text_string(), "b.txt");
    assert_eq!(b.get_selection(), sel);
    // The same row again does nothing; another grid's notification neither.
    s.notes.clear();
    b.do_message(&mut m);
    let dl = b.control(control::DRIVE_LIST).unwrap();
    let mut other = grid_msg(grid::notify::SELECTION_CHANGED, &dl, 0)
        .with_payload(WinPayload::FileBrowserCell(Rc::new(CellCoordinates { column: 0, row: 1 })));
    b.do_message(&mut other);
    assert!(s.notes.browser_notes().is_empty());
    // A directory row: the name field keeps its text.
    let mut m = grid_msg(grid::notify::SELECTION_CHANGED, &g, 0)
        .with_payload(WinPayload::FileBrowserCell(Rc::new(CellCoordinates { column: 2, row: 2 })));
    b.do_message(&mut m);
    assert_eq!(selection_note(&s.notes).unwrap().file_name, "beta/");
    assert_eq!(text_edit::query_text_edit(&*edit).unwrap().get_text_string(), "b.txt");
    // GetSelection: a typed name makes a directory selection a file (the
    // stored type stays 1).
    let r = b.get_selection();
    assert_eq!((r.kind, r.file_name.as_str(), r.path.as_str()), (2, "b.txt", "/home/data/b.txt"));
    assert_eq!(b.get_selection_internal().kind, 1);
    // Typing notifies the selection (0x9B1552D8 from the name field).
    s.notes.clear();
    text_edit::query_text_edit(&*edit).unwrap().set_text(b"city.sc4", 8, true);
    assert_eq!(selection_note(&s.notes).map(|x| x.file_name), Some(txt("b.txt")));
    assert_eq!(b.get_selection().path, "/home/data/city.sc4");
    // Out of range rows are refused.
    assert!(!b.handle_selection_change(99));
    assert!(!b.handle_selection_double_click(-1));
}

#[test]
fn set_selection_and_default_selection() {
    let s = setup();
    let b = browser(&s);
    assert!(!b.set_selection("/missing/file.sc4"));
    assert!(b.set_selection("/home/data/Alpha/x.sc4"));
    assert_eq!(b.current_directory(), "/home/data/Alpha/");
    let sel = b.get_selection_internal();
    assert_eq!((sel.kind, sel.directory.as_str(), sel.file_name.as_str()), (2, "/home/data/Alpha/", "x.sc4"));
    assert!(b.is_layout_due());
    // The default selection picks the row UpdateFileList selects: a file by
    // lowered name, or the first entry of the type when the name is empty.
    b.set_default_selection(selection_type::FILE, "C.", "SC4");
    assert_eq!(b.get_default_selection(), (2, txt("C.SC4")));
    let g = b.control(control::FILE_LIST).unwrap();
    b.change_directory("/home/data/");
    assert_eq!(fake(&g).calls("AddCellToSelection").last().unwrap(), "AddCellToSelection(0,6,true)");
    assert_eq!(b.selected_row(), 6);
    b.set_default_selection(selection_type::DIRECTORY, "", "");
    b.update_file_list();
    assert_eq!(b.selected_row(), 1);
    // No match: row 0.
    b.set_default_selection(selection_type::FILE, "none", "");
    b.update_file_list();
    assert_eq!(b.selected_row(), 0);
}

#[test]
fn buttons_are_forwarded_and_the_drive_list_pops() {
    let s = setup();
    let b = browser(&s);
    s.notes.clear();
    let mut ok = command(btn::NOTIFY_ACTIVATED, control::OK_BUTTON);
    b.do_message(&mut ok);
    let mut cancel = command(btn::NOTIFY_ACTIVATED, control::CANCEL_BUTTON);
    b.do_message(&mut cancel);
    let cmds: Vec<(u64, u64)> = s.notes.of(msg::COMMAND).into_iter().map(|c| (c.0, c.1)).collect();
    assert_eq!(
        cmds,
        [
            (u64::from(btn::NOTIFY_ACTIVATED), u64::from(control::OK_BUTTON)),
            (u64::from(btn::NOTIFY_ACTIVATED), u64::from(control::CANCEL_BUTTON))
        ]
    );
    // Past 0xBAA55D52 + 7 (and other codes) nothing happens.
    s.notes.clear();
    let mut far =
        Message::new(msg::COMMAND, u64::from(btn::NOTIFY_ACTIVATED), (1u64 << 32) | u64::from(control::OK_BUTTON), 0);
    b.do_message(&mut far);
    assert!(s.notes.of(msg::COMMAND).is_empty());
    // The drive button pulls the popup down under the drive list.
    let mut m = command(btn::NOTIFY_ACTIVATED, control::DRIVE_BUTTON);
    b.do_message(&mut m);
    let pw = b.control(control::DRIVE_POPUP).expect("popup");
    assert_eq!(pw.get_id(), control::DRIVE_POPUP);
    assert!(b.get_child_control(control::DRIVE_POPUP).is_some());
    // No drives: two rows of nothing (2 px of border), as wide as the list.
    assert_eq!((pw.get_w(), pw.get_h()), (246, 2));
    assert_eq!((pw.get_l(), pw.get_t()), (64, 25));
    let log = fake(&pw).take();
    assert_eq!(&log[..2], ["ActLikeAListbox(10,1,false)", "SetDefaultFont(true)"]);
    assert!(log.contains(&txt("SetFlag(0x80000)")));
    assert!(log.contains(&txt("SetColumnWidth(0,2,11)")) && log.contains(&txt("SetColumnWidth(2,1,300)")));
    assert_eq!(
        &log[log.len() - 6..],
        [
            "SetRowHeight(0,0,20)",
            "ScrollToRow(0)",
            "SetSelection(0,0)",
            "Refresh",
            "IsCellVisible(0,0)",
            "MakeDropDown"
        ]
    );
    assert!(Rc::ptr_eq(&s.e.wm.get_focus().unwrap(), &pw));
    // A click outside closes it.
    let mut m = grid_msg(grid::notify::CLICK_OUTSIDE, &pw, 0);
    b.do_message(&mut m);
    assert!(b.control(control::DRIVE_POPUP).is_none());
    assert!(b.get_child_control(control::DRIVE_POPUP).is_none());
    // A click on the drive list clears its selection and pulls it down
    // again; Escape in the popup closes it.
    let dl = b.control(control::DRIVE_LIST).unwrap();
    fake(&dl).take();
    let mut m = grid_msg(grid::notify::CLICK, &dl, 0).with_payload(WinPayload::GridHit(Rc::new(GridHit {
        result: grid::HIT_CELL,
        column: 1,
        row: 0,
    })));
    b.do_message(&mut m);
    assert_eq!(fake(&dl).take(), ["ClearSelection"]);
    let pw = b.control(control::DRIVE_POPUP).expect("popup again");
    let mut esc = grid_msg(grid::notify::KEY, &pw, 27);
    b.do_message(&mut esc);
    assert!(b.control(control::DRIVE_POPUP).is_none());
}

#[test]
fn drive_entries_build_the_path_list_and_navigate() {
    let s = setup();
    let b = browser_with(&s, |b| {
        // What an InitDriveList of a platform with drives adds (the Mac's
        // adds nothing).
        b.push_drive_entry(fb::DriveListEntry { name: txt("c:"), word_0x28: 3, icon: None, depth: 0 });
        b.push_drive_entry(fb::DriveListEntry { name: txt("/"), word_0x28: 3, icon: None, depth: 0 });
    });
    // InitKnownInitialDirectory: the first drive with two bytes, plus '/'.
    assert_eq!(b.known_initial_directory(), "c:/");
    assert_eq!(b.current_directory(), "c:/");
    let dl = b.control(control::DRIVE_LIST).unwrap();
    assert_eq!(fake(&dl).text(1, 0).as_deref(), Some("c:"));
    // The drive whose first byte matches gets the components after it
    // (the last SplitDirectory part is the drive itself).
    assert!(b.change_directory("c:/games/maps/"));
    let d: Vec<(String, u32)> = b.drives().into_iter().map(|d| (d.name, d.depth)).collect();
    assert_eq!(d, [(txt("c:"), 0), (txt("games"), 1), (txt("maps"), 2), (txt("/"), 0)]);
    assert_eq!((b.current_drive_row(), b.drive_column_base()), (2, 4));
    assert!(b.drives()[1].icon.is_some() && b.drives()[1].word_0x28 == 5);
    // The drive list shows the deepest entry; its icon column is icon + 2 wide.
    let log = fake(&dl).take();
    assert!(log.contains(&txt("SetColumnWidth(0,1,20)")), "{log:?}");
    assert_eq!(fake(&dl).text(1, 0).as_deref(), Some("maps"));
    // The popup: one row per entry, the text at depth + 2, the icon at the
    // depth; rows x 20 + 2 high.
    let mut m = command(btn::NOTIFY_ACTIVATED, control::DRIVE_BUTTON);
    b.do_message(&mut m);
    let pw = b.control(control::DRIVE_POPUP).unwrap();
    assert_eq!(pw.get_h(), 82);
    assert_eq!(
        (fake(&pw).text(2, 0), fake(&pw).text(3, 1), fake(&pw).text(4, 2), fake(&pw).text(2, 3)),
        (Some(txt("c:")), Some(txt("games")), Some(txt("maps")), Some(txt("/")))
    );
    assert!(fake(&pw).calls("SetCellBitmap").contains(&txt("SetCellBitmap(2,2,true,1)")));
    assert!(fake(&pw).calls("SetSelection").contains(&txt("SetSelection(0,2)")));
    // A click on row 1 ("games") rebuilds the path up to it.
    let mut click = grid_msg(grid::notify::CLICK, &pw, 0).with_payload(WinPayload::GridHit(Rc::new(GridHit {
        result: grid::HIT_CELL,
        column: 3,
        row: 1,
    })));
    b.do_message(&mut click);
    assert_eq!(b.current_directory(), "c:/games/");
    assert!(b.control(control::DRIVE_POPUP).is_none());
    // Return in the popup takes its selected row.
    let mut m = command(btn::NOTIFY_ACTIVATED, control::DRIVE_BUTTON);
    b.do_message(&mut m);
    let pw = b.control(control::DRIVE_POPUP).unwrap();
    fake(&pw).selection.set((0, 0));
    let mut ret = grid_msg(grid::notify::KEY, &pw, 13);
    b.do_message(&mut ret);
    assert_eq!(b.current_directory(), "c:/");
    assert!(b.control(control::DRIVE_POPUP).is_none());
    // The current drive row itself does nothing.
    assert!(b.handle_drive_list_click(b.current_drive_row()));
    // A Mac-style "/" drive: its one byte gives no known directory, and the
    // first component of a path is taken as the drive part.
    let b = browser_with(&s, |b| {
        b.push_drive_entry(fb::DriveListEntry { name: txt("/"), word_0x28: 3, icon: None, depth: 0 });
    });
    assert_eq!(b.known_initial_directory(), "/");
    assert!(b.change_directory("/home/data/"));
    let d: Vec<(String, u32)> = b.drives().into_iter().map(|d| (d.name, d.depth)).collect();
    assert_eq!(d, [(txt("/"), 0), (txt("data"), 1)]);
}

#[test]
fn end_dialog_posts_by_modality() {
    let s = setup();
    let b = browser(&s);
    // Not modal: {1, this} posted to the parent.
    s.notes.clear();
    assert!(!b.end_dialog(7));
    s.e.tick();
    assert_eq!(s.notes.of(msg::CHILD_DELETE), [(b.win().handle(), 0, Payload::None)]);
    // Modal: WinMsgPost(15, this, code) (the canvas event 1792).
    let b = browser(&s);
    let (q, _sender) = WinEventQueue::new();
    s.e.wm.set_canvas(Some(q.clone()));
    b.set_flag(MODAL, true);
    assert!(!b.end_dialog(9));
    assert_eq!(q.pop(), Some(CanvasEvent::Private { code: 1792, data1: b.win().handle(), data2: 9 }));
}

#[test]
fn enable_child_control_before_and_after_init() {
    let s = setup();
    let b = browser_with(&s, |b| {
        b.enable_child_control(control::OK_BUTTON, false);
        b.enable_child_control(control::FILE_LIST, false);
    });
    assert!(b.control(control::OK_BUTTON).is_none() && b.get_child_control(control::OK_BUTTON).is_none());
    assert!(b.control(control::FILE_LIST).is_none());
    // Without a file list the lists are still built.
    assert_eq!(names(&b).len(), 2);
    // After Init a disabled control is removed and dropped.
    assert!(b.get_child_control(control::CANCEL_BUTTON).is_some());
    b.enable_child_control(control::CANCEL_BUTTON, false);
    assert!(b.control(control::CANCEL_BUTTON).is_none() && b.get_child_control(control::CANCEL_BUTTON).is_none());
    assert!(!b.is_control_enabled(control::CANCEL_BUTTON));
    // The drive popup / file list have no removal case; IDs out of range are ignored.
    b.enable_child_control(control::FIRST + 13, false);
    b.enable_child_control(control::CANCEL_BUTTON, true);
    assert!(b.is_control_enabled(control::CANCEL_BUTTON) && b.control(control::CANCEL_BUTTON).is_none());
}

#[test]
fn button_buffers_and_icons() {
    let s = setup();
    let b = browser(&s);
    // Without control-manager bitmaps Init draws its own: 18 x 17 icons,
    // 84 x 22 button strips (CreateDefaultButtonBuffer, four frames).
    let icon = b.icon(0).unwrap();
    assert_eq!((icon.width(), icon.height()), (18, 17));
    let strip = b.button_image(3).unwrap();
    assert_eq!((strip.width(), strip.height()), (84, 22));
    let img = MemBuffer::new(20, 20);
    b.set_button_buffer(0, Some(img.clone()));
    let okw = b.control(control::OK_BUTTON).unwrap();
    let ok = btn::as_btn(&*okw).unwrap();
    assert!(Rc::ptr_eq(&ok.get_buffer().unwrap(), &(img.clone() as Rc<dyn av_win::draw::BufferInterface>)));
    b.set_button_buffer(9, Some(img.clone()));
    b.set_icon_buffer(7, Some(img.clone()));
    b.set_icon_buffer(2, Some(img.clone()));
    assert!(Rc::ptr_eq(&b.icon(2).unwrap(), &(img as Rc<dyn av_win::draw::BufferInterface>)));
}

#[test]
fn paint_fills_or_tiles_the_background_and_runs_a_due_layout() {
    let s = setup();
    let b = browser(&s);
    let r = b.win().area_to_draw_to();
    let _ = s.e.take_log();
    // Transparent by default: nothing drawn.
    assert!(b.on_paint());
    assert!(s.e.take_log().is_empty());
    b.set_background_color(av_win::types::pack_rgb(1, 2, 3));
    assert!(!b.get_background_transparent());
    assert_eq!(b.get_background_color(), av_win::types::pack_rgb(1, 1, 1));
    b.on_paint();
    let log = s.e.take_log();
    assert_eq!(
        log,
        [format!("SetColor({:#x})", 0xFF01_0203u32), format!("Fill({},{},{},{})", r.left, r.top, r.right, r.bottom)]
    );
    // With an image it is tiled.
    let img = MemBuffer::new(8, 8);
    b.set_background_image(Some(img));
    b.on_paint();
    let log = s.e.take_log();
    assert_eq!(log.len(), 1);
    assert!(log[0].starts_with("BltTiled"), "{log:?}");
    // SetArea makes the layout due; Paint runs UpdatePath.
    s.notes.clear();
    b.set_area(0, 0, 400, 240);
    assert!(b.is_layout_due());
    b.on_paint();
    assert!(!b.is_layout_due());
    assert_eq!(s.notes.browser_notes()[0], (fb::NOTIFY_PATH_CHANGED, Payload::Path(txt("/"))));
    // Transparent again: the buffer flags.
    b.set_background_transparent(true);
    assert!(b.get_background_transparent());
}

#[test]
fn opaque_flag_switches_the_buffer_flags() {
    let s = setup();
    let b = browser_with(&s, |b| b.set_browser_flag(flag::OPAQUE));
    assert!(!b.get_flag(PRIVATE_BUFFER_TRANSPARENT) && !b.get_flag(PRIVATE_BUFFER_ERASE) && b.get_flag(PRIVATE_BUFFER));
    s.notes.clear();
    b.clear_browser_flag(flag::OPAQUE);
    assert!(b.get_flag(PRIVATE_BUFFER_TRANSPARENT) && b.get_flag(PRIVATE_BUFFER_ERASE));
    // A change of 2 alone does not list again.
    assert!(s.notes.browser_notes().is_empty());
    assert!(b.is_flag_set(flag::SHOW_FILES));
}

#[test]
fn fit_string_into_width_cuts_and_appends_the_ellipsis() {
    let _s = setup();
    let font: Rc<dyn FontInterface> = RecFont::new(8, 12);
    let fit = |t: &str, w: i32| {
        let mut x = t.to_string();
        WinFileBrowser::fit_string_into_width(&mut x, w, Some(&font));
        x
    };
    assert_eq!(fit("abcdefghij", 80), "abcdefghij");
    // 40 px less "..." (24) leaves two characters.
    assert_eq!(fit("abcdefghij", 40), "ab...");
    // Trailing blanks before the ellipsis are trimmed.
    assert_eq!(fit("a bcdefghij", 40), "a...");
    // Nothing fits / only the ellipsis would.
    assert_eq!(fit("abcdefghij", 7), "");
    assert_eq!(fit("abcdefghij", 24), "");
    // The control manager's ellipsis text (0x5377BE31) wins.
    services::wcm().unwrap().set_default_text(fb::TEXT_ELLIPSIS, Some("~"));
    assert_eq!(fit("abcdefghij", 40), "abcd~");
    // Without a font nothing changes.
    let mut x = txt("abcdefghij");
    WinFileBrowser::fit_string_into_width(&mut x, 8, None);
    assert_eq!(x, "abcdefghij");
}

#[test]
fn layout_getters_walk_past_the_table_like_the_original() {
    let s = setup();
    let b = browser(&s);
    // Init's layout (icon 0, spacer 1, name 2): the walk finds column 2
    // only past the six entries, at the drive column base, which is 2.
    assert_eq!(b.column_count(), 3);
    assert_eq!(b.drive_column_base(), 2);
    assert_eq!(b.get_file_list_layout3(), (fb::field::ICON, fb::field::SPACER, 7));
    let mut v = [9u32; 3];
    let mut n = 5;
    assert!(b.get_file_list_layout(&mut v, &mut n));
    assert_eq!((n, v), (3, [0, 5, 7]));
    // A layout in field order reads back exactly.
    assert!(b.set_file_list_layout3(0, 1, 2));
    assert_eq!(b.get_file_list_layout3(), (0, 1, 2));
    // Without the name field the icon / name default comes back (false);
    // fields past 5 are skipped.
    assert!(!b.set_file_list_layout(&[0, 9]));
    assert_eq!(b.column_count(), 2);
    let lay = b.layout();
    assert_eq!((lay[0].column, lay[1].column, lay[1].used), (0, 1, true));
    assert!(!b.set_file_list_layout(&[]));
    // The type column shows the lowered extension without its dot, fitted
    // into its width less 2 ("..." alone does not fit the default 20).
    assert!(b.set_file_list_layout(&[0, 1, 2]));
    b.change_directory("/home/data/");
    let g = b.control(control::FILE_LIST).unwrap();
    assert_eq!(fake(&g).text(2, 4).as_deref(), Some(""));
    b.set_type_column_width(60);
    b.update_file_list();
    assert_eq!(fake(&g).text(2, 4).as_deref(), Some("sc4"));
    // A file without an extension gets an empty type, a directory none.
    assert_eq!(fake(&g).text(2, 7).as_deref(), Some(""));
    assert_eq!(fake(&g).text(2, 1), None);
    assert_eq!(fake(&g).text(1, 4).as_deref(), Some("A.SC4"));
    // The name column takes the rest: 386 - 2 - 20 (scrollbar) - 20 - 60.
    assert_eq!(b.layout()[1].width, 284);
}

#[test]
fn field_setters_and_odd_getters() {
    let s = setup();
    let b = browser(&s);
    b.set_name_field_colors(4, 0x11);
    b.set_type_field_colors(0, 0x22);
    b.set_drive_field_colors(5, 0x33);
    b.set_name_field_colors(7, 0x44);
    assert_eq!(
        (b.get_name_field_colors(4), b.get_type_field_colors(0), b.get_drive_field_colors(5)),
        (0x11, 0x22, 0x33)
    );
    assert_eq!(b.get_name_field_colors(7), 0);
    b.set_type_field_alignment(3);
    assert_eq!(b.get_type_field_alignment(), 3);
    let f: Rc<dyn FontInterface> = RecFont::new(6, 10);
    b.set_drive_field_font(Some(f.clone()));
    assert!(Rc::ptr_eq(&b.get_drive_field_font().unwrap(), &f));
    // SetHighlightColor writes all four formats.
    b.set_highlight_color(1, 2);
    assert!(b.cell_formats().iter().all(|c| c.highlight == [1, 2]));
    b.set_drive_list_size(2);
    assert_eq!(b.get_drive_list_size(), 4);
    b.set_line_grid(true, 0x55);
    assert_eq!(b.get_line_grid(), (true, 0x55));
    b.set_column_grid(false, 0x55);
    assert_eq!(b.get_column_grid(), (false, grid::COLOR_DEFAULT));
    b.set_parent_directory_text("<up>");
    b.change_directory("/home/data/");
    assert_eq!(names(&b)[0], (P, txt("<up>")));
    assert!(b.refresh());
}

#[test]
fn grid_from_gzcom_comes_first() {
    let s = setup();
    fn gzcom_grid() -> Option<WinObject> {
        fake_grid(1).map(WinObject::Win)
    }
    com::add_cls(grid::CLSID_GZWIN_GRID, gzcom_grid);
    let b = browser(&s);
    assert_eq!(fake(&b.control(control::FILE_LIST).unwrap()).ctor_flags, 1);
    assert_eq!(fake(&b.control(control::DRIVE_LIST).unwrap()).ctor_flags, 1);
}

/// The parameters a UI script line hands the interpreter.
fn u(id: u32, v: u32) -> ScriptParam {
    (id, Some(VariantValue::Uint32(v)))
}
fn st(id: u32, v: &str) -> ScriptParam {
    (id, Some(VariantValue::String(v.into())))
}

#[test]
fn interpret_properties_pre_pass() {
    let s = setup();
    let loaded = Rc::new(RefCell::new(Vec::new()));
    let l2 = loaded.clone();
    av_win::controls::value_support::set_buffer_loader(Some(Rc::new(move |g, i| {
        l2.borrow_mut().push((g, i));
        Some(MemBuffer::new(4, 4) as Rc<dyn av_win::draw::BufferInterface>)
    })));
    let named = RecFont::new(5, 9);
    services::wcm().unwrap().set_system_font(77, Some(named.clone()));
    let b = WinFileBrowser::new();
    let w: WinRef = b.clone();
    let params = vec![
        st(prop::DEFAULT_DIRECTORY, "/home/data/"),
        u(prop::DEFAULT_SELECTION_TYPE, prop::DEFAULT_SELECTION_FILE),
        st(prop::DEFAULT_SELECTION_A, "c"),
        st(prop::DEFAULT_SELECTION_B, ".sc4"),
        u(prop::FILE_SORT_PRIMARY, 4875),
        u(prop::DIRECTORY_SORT, 4879),
        u(prop::LAYOUT_COLUMN_0, prop::LAYOUT_ICON),
        u(prop::LAYOUT_COLUMN_1, prop::LAYOUT_NAME),
        u(prop::NAME_FONT, 77),
        st(prop::TYPE_FONT, "Cooper"),
        st(prop::NAME_COLOR_FIRST + 4, "(10,20,30)"),
        u(prop::NAME_ALIGNMENT, prop::ALIGN_61448),
        u(prop::DRIVE_ALIGNMENT, 12345),
        u(prop::ICON_COLUMN_WIDTH, 24),
        u(prop::ROW_HEIGHT, 22),
        u(prop::LINE_GRID, 1),
        st(prop::LINE_GRID_COLOR, "(1,2,3)"),
        st(prop::HIGHLIGHT_BACK, "(9,9,9)"),
        st(prop::PARENT_TEXT, "Up"),
        u(prop::DRIVE_LIST_SIZE, 12),
        st(prop::BACKGROUND_COLOR, "(4,5,6)"),
        u(prop::OUTLINE, 1),
        st(prop::FILTER, "*.sc4:5:{a,b}"),
        st(prop::BACKGROUND_IMAGE, "{12,34}"),
        st(prop::FILTER, "*.txt:6"),
        u(prop::FILTER, 3),
    ];
    // The post pass does nothing.
    fb::interpret_properties(&w, &params, false);
    assert_eq!(b.get_parent_directory_text(), "..");
    fb::interpret_properties(&w, &params, true);
    assert_eq!(b.current_directory(), "/home/data/");
    assert_eq!(b.get_default_selection(), (2, txt("c.sc4")));
    // 4875 is key 3; the secondary keeps its 2.
    assert_eq!(b.get_file_sort(), (3, 2));
    assert_eq!(b.get_directory_sort(), 1);
    // The three-field getter starts at {5, 5, 5} before Init: icon, name, spacer.
    let lay = b.layout();
    assert_eq!((lay[0].column, lay[1].column, lay[5].column, b.column_count()), (0, 1, 2, 3));
    // Fonts: a system font ID sets the field font and the window parameter;
    // a name only the parameter.
    assert!(Rc::ptr_eq(&b.get_name_field_font().unwrap(), &(named as Rc<dyn FontInterface>)));
    assert!(b.get_type_field_font().is_none());
    assert_eq!(w.get_param(script_props::PARAM_GZWIN_FONT).map(|v| v.borrow().clone()), Some(VariantValue::Uint32(77)));
    assert_eq!(
        w.get_param(script_props::PARAM_GZWIN_FONT + 1).map(|v| v.borrow().clone()),
        Some(VariantValue::String(txt("Cooper")))
    );
    assert_eq!(b.get_name_field_colors(4), av_win::types::pack_rgb(10, 20, 30));
    assert_eq!(b.get_name_field_alignment(), 3);
    assert_eq!(b.get_drive_field_alignment(), 0);
    assert_eq!((b.get_icon_column_width(), b.get_row_height()), (24, 22));
    assert_eq!(b.get_line_grid(), (true, av_win::types::pack_rgb(1, 2, 3)));
    assert_eq!(b.get_column_grid(), (true, 0));
    // Name colour 4 is the name format's highlight, which `get_highlight_color`
    // reads back as the foreground.
    assert_eq!(b.get_highlight_color(), (av_win::types::pack_rgb(10, 20, 30), av_win::types::pack_rgb(9, 9, 9)));
    assert_eq!(b.get_background_color(), av_win::types::pack_rgb(4, 4, 4));
    assert_eq!(b.get_parent_directory_text(), "Up");
    assert_eq!(b.get_drive_list_size(), 12);
    assert!(b.get_outline_use());
    // The background image is loaded and recorded as image parameter 0; the
    // 4930 strings (pattern:id:{group,instance}) become filters of set 0,
    // their images recorded under the parameter's index + 1 (the uint32
    // 4930 is skipped).
    assert_eq!(loaded.borrow().as_slice(), [(0x12, 0x34), (0xa, 0xb)]);
    assert!(b.get_background_image().is_some());
    assert!(w.get_param(script_props::PARAM_GZWIN_IMAGE).is_some());
    assert!(w.get_param(script_props::PARAM_GZWIN_IMAGE + 23).is_some());
    let (sets, _) = b.filter_sets();
    let f: Vec<(String, u32, bool)> = sets[0].iter().map(|f| (f.pattern.clone(), f.id, f.icon.is_some())).collect();
    // "*.txt:6" has no second ':' : the second SplitToken finds nothing and
    // returns "", so the ID is 0.
    assert_eq!(f, [(txt("*.sc4"), 5, true), (txt("*.txt"), 0, false)]);
    // Without 4928 the 4930 filters are not read.
    let b2 = WinFileBrowser::new();
    let w2: WinRef = b2.clone();
    fb::interpret_properties(&w2, &[st(prop::FILTER, "*.sc4:5:{a,b}"), u(prop::BACKGROUND_TRANSPARENT, 0)], true);
    assert!(b2.filter_sets().0.is_empty());
    assert!(!b2.get_background_transparent());
    // Not a browser: nothing.
    let other: WinRef = s.notes.clone();
    fb::interpret_properties(&other, &params, true);
    drop(s);
}

// ---------------------------------------------------------------------------
// CreateDefaultIcon against the original switch
// ---------------------------------------------------------------------------

/// A BufferInterface over a `MemBuffer` that records the drawing calls in the
/// format of `fixtures/file_browser/default_icons.txt`.
struct IconLog {
    inner: Rc<MemBuffer>,
    log: Rc<RefCell<Vec<String>>>,
}

impl IconLog {
    fn rec(&self, s: String) {
        self.log.borrow_mut().push(s);
    }
}

impl av_win::draw::BufferInterface for IconLog {
    framework::delegate! { to self.inner;
        fn init(&self, width: u32, height: u32, color_type: u32) -> bool;
        fn shutdown(&self) -> bool;
        fn uninitialize(&self) -> bool;
    }
    fn lock(&self, flags: u32) -> bool {
        self.rec(format!("Lock {flags:#x}"));
        self.inner.lock(flags)
    }
    fn unlock(&self, flags: u32) -> bool {
        self.rec(format!("Unlock {flags:#x}"));
        self.inner.unlock(flags)
    }
    framework::delegate! { to self.inner;
        fn is_locked(&self) -> bool;
        fn width(&self) -> u32;
        fn height(&self) -> u32;
        fn get_buffer_area(&self) -> Rect;
        fn get_color_type(&self) -> u32;
        fn get_bits_per_pixel(&self) -> u32;
        fn get_bytes_per_pixel(&self) -> u32;
    }
    fn fill(&self, color: u32, rect: &Rect, clip: Option<&Rect>) -> bool {
        self.rec(format!("Fill {color:#x} {} {} {} {}", rect.left, rect.top, rect.right, rect.bottom));
        self.inner.fill(color, rect, clip)
    }
    fn fill_all(&self, color: u32, clip: Option<&Rect>) -> bool {
        self.rec(format!("FillAll {color:#x}"));
        self.inner.fill_all(color, clip)
    }
    framework::delegate! { to self.inner;
        fn get_pixel(&self, x: u32, y: u32) -> u32;
        fn set_pixel(&self, x: u32, y: u32, value: u32);
    }
    fn set_transparency(&self, color: u32) {
        self.rec(format!("SetTransparency {color:#x}"));
        self.inner.set_transparency(color);
    }
    framework::delegate! { to self.inner;
        fn get_transparency(&self) -> bool;
        fn is_pixel_transparent(&self, x: u32, y: u32) -> bool;
        fn get_transparent_color(&self) -> Option<u32>;
        fn remove_transparency(&self);
    }
    fn draw_line(&self, x1: i32, y1: i32, x2: i32, y2: i32, color: u32, thickness: u32) -> bool {
        self.rec(format!("Line {x1} {y1} {x2} {y2} {color:#x} {thickness}"));
        self.inner.draw_line(x1, y1, x2, y2, color, thickness)
    }
    framework::delegate! { to self.inner;
        fn blt(&self, src: &dyn av_win::draw::BufferInterface, src_rect: &Rect, dst_rect: &Rect, clip: Option<&Rect>) -> bool;
        fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> u32;
        fn convert_native_value_to_rgb(&self, value: u32) -> (u8, u8, u8);
        fn convert_rgba_value_to_native(&self, r: u8, g: u8, b: u8, a: u8) -> u32;
        fn convert_native_value_to_rgba(&self, value: u32) -> (u8, u8, u8, u8);
    }
    fn is_ready(&self) -> bool {
        true
    }
}

/// Records `DrawDrawCircle` / `FillEllipse` (Graphic routines, not `Window`).
struct IconDraw {
    log: Rc<RefCell<Vec<String>>>,
}

impl av_win::controls::graph::rzdraw::DrawSupport for IconDraw {
    fn fill_ellipse(
        &self,
        _buf: &Rc<dyn av_win::draw::BufferInterface>,
        l: i32,
        t: i32,
        r: i32,
        b: i32,
        color: u32,
    ) -> bool {
        self.log.borrow_mut().push(format!("Ellipse {l} {t} {r} {b} {color:#x}"));
        true
    }
    fn flood_fill(&self, _buf: &Rc<dyn av_win::draw::BufferInterface>, x: i32, y: i32, color: u32) -> bool {
        self.log.borrow_mut().push(format!("FloodFill {x} {y} {color:#x}"));
        true
    }
    fn draw_circle(
        &self,
        _buf: &Rc<dyn av_win::draw::BufferInterface>,
        l: i32,
        t: i32,
        r: i32,
        b: i32,
        color: u32,
        thickness: u32,
    ) -> bool {
        self.log.borrow_mut().push(format!("Circle {l} {t} {r} {b} {color:#x} {thickness}"));
        true
    }
    fn blt_tiled(
        &self,
        _dst: &Rc<dyn av_win::draw::BufferInterface>,
        _src: &Rc<dyn av_win::draw::BufferInterface>,
        _src_rect: &Rect,
        _dst_rect: &Rect,
        _ox: i32,
        _oy: i32,
        _clip: Option<&Rect>,
    ) -> bool {
        self.log.borrow_mut().push("BltTiled".into());
        true
    }
}

/// Every `IconType` must issue the same drawing calls as the default icon switch. The fixture lists them one per line: lock, fill, line, circle and ellipse calls, with the `MakeFillColor` colours.
#[test]
fn default_icons_draw_the_calls_of_the_original() {
    let s = setup();
    let b = browser(&s);
    let fixture = include_str!("fixtures/file_browser/default_icons.txt");
    let log = Rc::new(RefCell::new(Vec::new()));
    av_win::controls::graph::rzdraw::set_rz_draw_support(Some(Rc::new(IconDraw { log: log.clone() })));
    let native = |tok: &str| -> String {
        match tok.strip_prefix('#') {
            Some(h) => {
                let v = u32::from_str_radix(h, 16).unwrap();
                format!("{:#x}", b.make_fill_color((v >> 16).trunc::<u8>(), (v >> 8).trunc::<u8>(), v.trunc::<u8>()))
            }
            None => tok.to_string(),
        }
    };
    for kind in 0..7u32 {
        let want: Vec<String> = fixture
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_once(' '))
            .filter(|(k, _)| k.parse::<u32>().ok() == Some(kind))
            .map(|(_, rest)| rest.split(' ').map(native).collect::<Vec<_>>().join(" "))
            .collect();
        assert!(!want.is_empty(), "fixture has no IconType {kind}");
        let buf: Rc<dyn av_win::draw::BufferInterface> =
            Rc::new(IconLog { inner: MemBuffer::new(18, 17), log: log.clone() });
        log.borrow_mut().clear();
        assert!(b.create_default_icon(kind, Some(buf), Some(&Rect::new(0, 0, 18, 17))));
        let got = std::mem::take(&mut *log.borrow_mut());
        assert_eq!(got, want, "IconType {kind}");
    }
    av_win::controls::graph::rzdraw::set_rz_draw_support(None);
    drop(s);
}

/// `query_grid` answers only a window that says yes to WinGridInterface (0xDAA6B9BE) and hands out its
/// typed `grid_ops_face`; a plain Window has neither.
#[test]
fn query_grid_uses_the_typed_face() {
    let s = setup();
    let g = fake_grid(grid::GRID_CTOR_FLAGS).expect("fake grid");
    assert!(grid::query_grid(&*g).is_some());
    let plain: WinRef = av_win::win::new_gzwin();
    assert!(grid::query_grid(&*plain).is_none());
    drop(s);
}

/// The grid's notification records travel as typed payloads (`file_browser_cell`, `grid_hit`).
#[test]
fn grid_records_read_from_typed_payloads() {
    use av_win::message::WinPayload;
    let cell = CellCoordinates { column: 3, row: 5 };
    let m = Message::new(1, 0, 0, 0).with_payload(WinPayload::FileBrowserCell(Rc::new(cell)));
    assert_eq!(grid::coordinates(&m), Some(cell));
    let hit = GridHit { result: 2, column: 4, row: 6 };
    let m = Message::new(1, 0, 0, 0).with_payload(WinPayload::GridHit(Rc::new(hit)));
    assert_eq!(grid::hit(&m), Some(hit));
    assert!(grid::coordinates(&Message::new(1, 0, 0, 0)).is_none());
    assert!(grid::hit(&Message::new(1, 0, 0, 0)).is_none());
}
