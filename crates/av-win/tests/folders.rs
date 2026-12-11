//! Checks the folders window and folder row types against the reference property-interpretation logic.

mod common;
mod value_common;

use std::cell::RefCell;
use std::rc::Rc;

use av_win::com;
use av_win::controls::folders::{
    self, FolderTab, WinFolderRow, WinFolderRowInterface, WinFolders, WinFoldersInterface, as_folder_row, as_folders,
    props,
};
use av_win::draw::{FontInterface, FontSysInterface};
use av_win::flags::SORTABLE;
use av_win::ids;
use av_win::message::msg;
use av_win::script_props::ScriptParam;
use av_win::services;
use av_win::testing::MemBuffer;
use av_win::win::{WinInterface, WinRef};
use framework::math::Rect;
use framework::variant::VariantValue;

use common::RecFont;
use framework::cast::*;
use value_common::*;

const NOTE: u32 = folders::NOTIFY_FOLDER_SELECTED;

/// An 80 x 20 outline image as SystemBMP(0xE8963EDF): half width 40, so
/// the edge is max(40 >> 3, 4) = 5 and a tab is string width + 20.
fn outline_env() -> Env {
    let e = env();
    services::wcm().unwrap().set_system_bmp(folders::SYS_BMP_OUTLINE, Some(MemBuffer::new(80, 20)));
    e
}

/// A folders window, ID 66, 100 wide, in the recording parent, with an
/// 8 x 12 font and the given folders (ID 10 + index).
fn folders_with(e: &Env, names: &[&str]) -> (Rc<WinFolders>, Rc<RecFont>) {
    let f = WinFolders::new();
    f.set_id(66);
    let font = RecFont::new(8, 12);
    f.set_font(Some(font.clone()));
    for (i, n) in names.iter().enumerate() {
        f.add_folder(n, 10 + i.trunc::<u32>());
    }
    let w: WinRef = f.clone();
    let p: WinRef = e.parent.clone();
    // Init runs RecalcTabs at the ctor's 16 x 16: too narrow, so it fails
    // and stays due; the wider area below lays the rows out on recalc.
    assert!(p.child_add(&w));
    w.set_area(0, 0, 100, 16);
    (f, font)
}

fn row_tabs(r: &WinFolderRow) -> Vec<(String, i32, i32, u32)> {
    r.tabs().into_iter().map(|t| (t.name, t.rect.left, t.rect.right, t.id)).collect()
}

fn notes(e: &Env) -> Vec<(u64, u64, u64)> {
    e.parent.of_type(msg::COMMAND).into_iter().filter(|m| m.0 == u64::from(NOTE)).collect()
}

#[test]
fn constants_match_the_decompile() {
    // WinCOMDirector: AddCls(126779477, CreateWinFolders), 0x1a8 bytes.
    assert_eq!(folders::CLSID_GZWIN_FOLDERS, 126779477);
    // The folders window's interface ID is checked against 0xa13351b8 in query-interface; the row's ID is 0xa13351a3.
    assert_eq!(folders::IID_IGZWINFOLDERS.cast_signed(), -1590472264);
    assert_eq!(folders::IID_IGZWINFOLDERROW.cast_signed(), -1590472285);
    // The left mouse-down handler uses the constant 0xe87111be, which is checked as a signed value.
    assert_eq!(NOTE.cast_signed(), -395243074);
    // Init uses the system bitmap 0xe8963edf and the system font 0x68963c4c.
    // The row acquires a font with arguments (9, 15, 0, 0, 1).
    assert_eq!(folders::SYS_BMP_OUTLINE.cast_unsigned(), 0xE896_3EDF);
    assert_eq!(folders::SYS_FONT_DEFAULT, 1754676300);
    assert_eq!((folders::ROW_FONT_ID, folders::ROW_FONT_SIZE), (9, 15));
    // The constructor sets the default area to (16, 16, 32, 32).
    assert_eq!(folders::DEFAULT_AREA, Rect::new(16, 16, 32, 32));
    // DrawTab: DrawTextParagraph(…, 1, 0x8000000, 0x8000000, 0, 0).
    assert_eq!((folders::TEXT_ALIGN, folders::TEXT_COLOR, folders::TEXT_FLAGS), (1, 0x0800_0000, 0x0800_0000));
    assert_eq!((folders::MIN_EDGE, folders::TAB_PADDING, folders::ROW_OVERLAP), (4, 10, 4));
}

#[test]
fn ctor_defaults_and_interfaces() {
    let _e = env();
    let f = WinFolders::new();
    assert_eq!(f.get_area(), Rect::new(16, 16, 32, 32));
    assert!(f.is_dirty());
    assert!(f.rows().is_empty());
    assert_eq!((f.row_count(), f.get_count()), (0, 0));
    assert!(f.font().is_none() && f.outline_bmp().is_none());
    assert_eq!(f.outline_metrics(), (0, 0));
    assert!(f.query_interface(folders::IID_IGZWINFOLDERS));
    assert!(f.query_interface(ids::IID_IGZWIN));
    assert!(!f.query_interface(folders::IID_IGZWINFOLDERROW));
    let w: WinRef = f.clone();
    assert!(as_folders(&*w).is_some());
    assert!(Rc::ptr_eq(&f.as_igzwin().unwrap(), &w));
    // Without rows there is no selected folder.
    assert_eq!(f.get_selected_folder_name(), None);
    assert_eq!(f.get_selected_folder_id(), None);
    // The row constructor is inlined into the tab-recalculation routine.
    let r = WinFolderRow::new();
    assert_eq!(r.get_selection(), -1);
    assert_eq!(r.tab_count(), 0);
    assert_eq!(r.field_0x180(), 5);
    assert!(r.query_interface(folders::IID_IGZWINFOLDERROW));
    assert!(!r.query_interface(folders::IID_IGZWINFOLDERS));
    let rw: WinRef = r.clone();
    assert!(as_folder_row(&*rw).is_some());
    // The director's factory.
    let made = com::create_window(folders::CLSID_GZWIN_FOLDERS).unwrap();
    assert!(as_folders(&*made).is_some());
}

#[test]
fn init_takes_the_outline_image_and_makes_one_row() {
    let e = outline_env();
    let f = WinFolders::new();
    let w: WinRef = f.clone();
    let p: WinRef = e.parent.clone();
    assert!(p.child_add(&w));
    // SystemBMP(0xe8963edf) stored directly: half 40, height 20.
    assert_eq!(f.outline_metrics(), (40, 20));
    // No FO(): no default font. RecalcTabs ran: no folders still
    // make max(ceil(0 / 16), 1) = 1 row; the height is 1 * 16 + 4.
    assert!(f.font().is_none());
    assert!(!f.is_dirty());
    assert_eq!(f.row_count(), 1);
    assert_eq!(f.get_h(), 20);
    let rows = f.rows();
    assert_eq!(rows[0].get_area(), Rect::new(0, 0, 16, 20));
    assert!(rows[0].get_flag(SORTABLE));
    assert_eq!(f.get_child_count(), 1);
}

#[test]
fn recalc_lays_the_folders_out_round_robin() {
    let e = outline_env();
    let (f, _font) = folders_with(&e, &["Alpha", "Beta", "Gamma", "Delta"]);
    // At 16 wide every tab is too wide: RecalcTabs fails and stays due.
    assert!(f.is_dirty());
    assert!(f.recalc_tabs());
    // Tab widths: 40 + 20, 32 + 20, 60, 60; total 232 → ceil(2.32) = 3
    // rows. Round robin: Alpha → row 0, Beta → row 1, Gamma → row 2;
    // Delta fits none of them, so a fourth row is appended (and the search
    // restarts at row 0, which refuses again, … until row 3).
    assert_eq!(f.row_count(), 4);
    let rows = f.rows();
    assert_eq!(rows.len(), 4);
    // StretchToFit widens every row's tabs to 100.
    assert_eq!(row_tabs(&rows[0]), vec![("Alpha".to_string(), 0, 100, 10)]);
    assert_eq!(row_tabs(&rows[1]), vec![("Beta".to_string(), 0, 100, 11)]);
    assert_eq!(row_tabs(&rows[2]), vec![("Gamma".to_string(), 0, 100, 12)]);
    assert_eq!(row_tabs(&rows[3]), vec![("Delta".to_string(), 0, 100, 13)]);
    // The first three rows explicitly set flag 0x800. The row added during distribution does not, but the default flags already include 0x800, so all four rows have it.
    assert_eq!(rows.iter().map(|r| r.get_flag(SORTABLE)).collect::<Vec<_>>(), [true; 4]);
    assert_ne!(av_win::flags::DEFAULT_FLAGS & SORTABLE, 0);
    // Every row is (0, 0, 100, 20) until Paint stacks them.
    assert!(rows.iter().all(|r| r.get_area() == Rect::new(0, 0, 100, 20)));
    // SetH(4 * (20 - 4) + 4).
    assert_eq!(f.get_h(), 68);
    assert!(!f.is_dirty());
    assert_eq!(f.get_child_count(), 4);
    // A second RecalcTabs that is not due does nothing.
    assert!(f.recalc_tabs());
    assert!(Rc::ptr_eq(&f.rows()[0], &rows[0]));
    // Two short folders share one row and are stretched together.
    f.delete_all_folders();
    f.add_folder("a", 1);
    f.add_folder("b", 2);
    assert!(f.recalc_tabs());
    assert_eq!(f.row_count(), 1);
    // The old rows were shut down and deleted.
    assert_eq!(f.get_child_count(), 1);
    assert!(!rows[0].get_flag(av_win::flags::INITIALIZED));
    // 28 + 28 = 56 → 44 pixels round robin: tab 0 gets 22, tab 1 gets 22.
    assert_eq!(row_tabs(&f.rows()[0]), vec![("a".to_string(), 0, 50, 1), ("b".to_string(), 50, 100, 2)]);
}

#[test]
fn recalc_refuses_a_folder_wider_than_the_window() {
    let e = outline_env();
    let (f, _font) = folders_with(&e, &["ok", "a very long folder name"]);
    assert!(!f.recalc_tabs());
    // The rows were deleted before the check; still due.
    assert_eq!(f.row_count(), 0);
    assert!(f.rows().is_empty());
    assert!(f.is_dirty());
    // Before Init, RecalcTabs is false (get_init_flag).
    let lone = WinFolders::new();
    assert!(!lone.recalc_tabs());
}

#[test]
fn paint_stacks_the_rows_and_draws_the_tabs() {
    let e = outline_env();
    let (f, font) = folders_with(&e, &["Alpha", "Beta", "Gamma", "Delta"]);
    f.recalc_tabs();
    let rows = f.rows();
    rows[1].select_tab_by_id(11);
    e.take_log();
    font.take();
    f.on_paint();
    // The last row at y 0, then 16, 32, 48 (image height - 4 apart).
    assert_eq!(rows.iter().map(|r| r.get_t()).collect::<Vec<_>>(), [48, 32, 16, 0]);
    // Each row draws its tab: left edge Blt, middle BltTiled, right edge
    // Blt (from the left half, or the right half for the selected tab),
    // offset by the row's area to draw to; the name by DrawTextParagraph.
    let log = e.take_log();
    let mut expect = Vec::new();
    for (k, r) in rows.iter().enumerate().rev() {
        let a = r.win().area_to_draw_to();
        let (sx, sel) = if k == 1 { (40, true) } else { (0, false) };
        let _ = sel;
        expect.push(format!("Blt({},0,{},20 -> {},{},{},{})", sx, sx + 5, a.left, a.top, a.left + 5, a.top + 20));
        expect.push(format!(
            "BltTiled({},0,{},20 -> {},{},{},{})",
            sx + 5,
            sx + 10,
            a.left + 5,
            a.top,
            a.left + 95,
            a.top + 20
        ));
        expect.push(format!(
            "Blt({},0,{},20 -> {},{},{},{})",
            sx + 35,
            sx + 40,
            a.left + 95,
            a.top,
            a.left + 100,
            a.top + 20
        ));
    }
    assert_eq!(log, expect);
    // DrawTextParagraph(rect centred: (20 - 12) / 2 = 4, align 1, 0x8000000, 0x8000000).
    let draws = font.draws();
    assert_eq!(draws.len(), 4);
    let a = rows[3].win().area_to_draw_to();
    assert_eq!(
        draws[0],
        format!(
            "DrawTextParagraph({},{},{},{},\"Delta\",1,0x8000000,0x8000000,false)",
            a.left,
            a.top + 4,
            a.left + 100,
            a.top + 20
        )
    );
}

#[test]
fn a_selected_tab_is_drawn_last_and_wider() {
    let e = outline_env();
    let r = WinFolderRow::new();
    let font = RecFont::new(8, 12);
    r.set_font(Some(font.clone()));
    r.set_outline_bmp(Some(MemBuffer::new(80, 20)));
    let w: WinRef = r.clone();
    e.add(&w, 10, 30, 210, 50);
    for (n, id) in [("one", 1), ("two", 2), ("three", 3)] {
        assert!(r.add_tab(n, id));
    }
    // 44, 44, 60: (0..44), (44..88), (88..148).
    assert_eq!(row_tabs(&r), vec![("one".into(), 0, 44, 1), ("two".into(), 44, 88, 2), ("three".into(), 88, 148, 3)]);
    r.select_tab_by_name("two");
    e.take_log();
    r.on_paint();
    let a = r.win().area_to_draw_to();
    let log = e.take_log();
    // Tab 0 (first, not selected), tab 2 (last), then tab 1 selected: from
    // the right half (x 40) and 2 pixels wider on both sides.
    let (l, t) = (a.left, a.top);
    assert_eq!(
        log,
        vec![
            format!("Blt(0,0,5,20 -> {},{},{},{})", l, t, l + 5, t + 20),
            format!("BltTiled(5,0,10,20 -> {},{},{},{})", l + 5, t, l + 39, t + 20),
            format!("Blt(35,0,40,20 -> {},{},{},{})", l + 39, t, l + 44, t + 20),
            format!("Blt(0,0,5,20 -> {},{},{},{})", l + 88, t, l + 93, t + 20),
            format!("BltTiled(5,0,10,20 -> {},{},{},{})", l + 93, t, l + 143, t + 20),
            format!("Blt(35,0,40,20 -> {},{},{},{})", l + 143, t, l + 148, t + 20),
            format!("Blt(40,0,45,20 -> {},{},{},{})", l + 42, t, l + 47, t + 20),
            format!("BltTiled(45,0,50,20 -> {},{},{},{})", l + 47, t, l + 85, t + 20),
            format!("Blt(75,0,80,20 -> {},{},{},{})", l + 85, t, l + 90, t + 20),
        ]
    );
    let d = font.draws();
    assert_eq!(d.len(), 3);
    assert!(d[2].contains("\"two\""));
    // The first tab selected: no extension on the left.
    r.select_tab_by_id(1);
    e.take_log();
    r.on_paint();
    let log = e.take_log();
    assert_eq!(log[6], format!("Blt(40,0,45,20 -> {},{},{},{})", l, t, l + 5, t + 20));
    assert_eq!(log[8], format!("Blt(75,0,80,20 -> {},{},{},{})", l + 41, t, l + 46, t + 20));
}

#[test]
fn row_api_adds_selects_and_stretches() {
    let e = outline_env();
    let r = WinFolderRow::new();
    // Without a font AddTab fails.
    assert!(!r.add_tab("x", 1));
    let font = RecFont::new(8, 12);
    r.set_font(Some(font.clone()));
    r.set_outline_bmp(Some(MemBuffer::new(80, 20)));
    let w: WinRef = r.clone();
    e.add(&w, 0, 0, 100, 20);
    // CanThisTabBeAdded: 28 + 0 + … <= 100.
    assert!(r.can_this_tab_be_added("abc"));
    assert!(r.add_tab("abc", 7));
    assert!(r.add_tab("defg", 8));
    // 44 + 52 = 96; another one-letter tab (28) does not fit.
    assert!(!r.can_this_tab_be_added("z"));
    assert!(!r.add_tab("z", 9));
    // A string at least as wide as the row fits only an empty row.
    let empty = WinFolderRow::new();
    empty.set_font(Some(font.clone()));
    let ew: WinRef = empty.clone();
    e.add(&ew, 0, 30, 40, 50);
    assert!(empty.can_this_tab_be_added("a long string"));
    assert!(!empty.add_tab("a long string", 1));
    // Selection.
    assert_eq!(r.get_selected_tab_name(), None);
    assert!(r.select_tab_by_name("defg"));
    assert_eq!((r.get_selected_tab_name().as_deref(), r.get_selected_tab_id()), (Some("defg"), Some(8)));
    assert!(!r.select_tab_by_name("DEFG"));
    assert_eq!(r.get_selection(), 1);
    assert!(r.select_tab_by_id(7));
    assert!(!r.select_tab_by_id(99));
    assert_eq!(r.get_selection(), 0);
    r.clear_selection();
    assert_eq!(r.get_selection(), -1);
    assert_eq!(r.get_selected_tab_id(), None);
    // StretchToFit: 4 pixels, one per tab in turn.
    assert!(r.stretch_to_fit());
    assert_eq!(row_tabs(&r), vec![("abc".into(), 0, 46, 7), ("defg".into(), 46, 100, 8)]);
    // SetOutlineBmp(null): 0, 0.
    r.set_outline_bmp(None);
    assert_eq!(r.outline_metrics(), (0, 0));
}

#[test]
fn a_click_selects_the_tab_and_moves_its_row_to_the_bottom() {
    let e = outline_env();
    let (f, _font) = folders_with(&e, &["Alpha", "Beta", "Gamma", "Delta"]);
    f.recalc_tabs();
    f.on_paint();
    let rows = f.rows();
    e.parent.clear();
    // Row 1 ("Beta") is at y 32 .. 52 (painted third from the top); click
    // at y 40 (inside it, outside the overlaps): the row selects the tab and
    // forwards {7, x, y} in the folders' coordinates.
    e.mouse(msg::MOUSE_DOWN_L, 50, 40, 0);
    assert_eq!(rows[1].get_selection(), 0);
    // The folders window: row index 4 - 40 / 16 - 1 = 1; the others are
    // cleared, row 1 moves to the front of the list, the notification goes
    // to the target.
    let now = f.rows();
    assert!(Rc::ptr_eq(&now[0], &rows[1]));
    assert!(Rc::ptr_eq(&now[1], &rows[0]));
    assert_eq!(notes(&e), vec![(u64::from(NOTE), 66, 0)]);
    assert_eq!(f.get_selected_folder_name().as_deref(), Some("Beta"));
    assert_eq!(f.get_selected_folder_id(), Some(11));
    // The next paint puts the front row at the bottom.
    f.on_paint();
    assert_eq!(rows[1].get_t(), 48);
    // Below the strip nothing happens.
    e.parent.clear();
    let mut m = av_win::message::Message::mouse(msg::MOUSE_DOWN_L, 5, 68, 0, 0);
    assert!(!f.do_message(&mut m));
    assert!(notes(&e).is_empty());
}

#[test]
fn set_selected_folder_by_name_and_id() {
    let e = outline_env();
    let (f, _font) = folders_with(&e, &["Alpha", "Beta", "Gamma", "Delta"]);
    let rows_before = f.rows();
    assert!(f.is_dirty());
    // RecalcTabs first when due.
    assert!(f.set_selected_folder_by_name("Gamma"));
    assert!(!f.is_dirty());
    let rows = f.rows();
    assert!(!rows_before.iter().any(|r| Rc::ptr_eq(r, &rows[0])));
    assert_eq!(f.get_selected_folder_name().as_deref(), Some("Gamma"));
    // The rows before it were cleared; the found row moved to the front.
    for r in rows.iter().skip(1).take(2) {
        assert_eq!(r.get_selection(), -1);
    }
    // By ID; an unknown one clears every row and fails.
    assert!(f.set_selected_folder_by_id(13));
    assert_eq!(f.get_selected_folder_id(), Some(13));
    assert!(!f.set_selected_folder_by_id(99));
    assert!(f.rows().iter().all(|r| r.get_selection() == -1));
    assert_eq!(f.get_selected_folder_name(), None);
    // No repaint notification from these.
    assert!(notes(&e).is_empty());
}

#[test]
fn folder_list_accessors() {
    let e = outline_env();
    let (f, _font) = folders_with(&e, &["Alpha", "Beta"]);
    assert_eq!(f.get_count(), 2);
    assert_eq!(f.get_folder_by_index(1).as_deref(), Some("Beta"));
    assert_eq!(f.get_folder_by_index(2), None);
    assert_eq!(f.folders()[0], FolderTab { name: "Alpha".into(), rect: Rect::new(0, 0, 0, 0), id: 10 });
    f.recalc_tabs();
    f.delete_all_folders();
    assert_eq!(f.get_count(), 0);
    assert!(f.is_dirty());
    // The rows stay until RecalcTabs (60 + 52 = 112 → two rows).
    assert_eq!(f.row_count(), 2);
    // SetFont / SetOutlineBmp: due again; the same value does nothing.
    f.recalc_tabs();
    let font = f.font();
    f.set_font(font);
    assert!(!f.is_dirty());
    f.set_font(Some(RecFont::new(6, 10)));
    assert!(f.is_dirty());
    f.recalc_tabs();
    f.set_outline_bmp(Some(MemBuffer::new(64, 24)));
    assert_eq!(f.outline_metrics(), (32, 24));
    assert!(f.is_dirty());
    f.set_outline_bmp(None);
    assert_eq!(f.outline_metrics(), (0, 0));
}

/// One recorded `FontAcquire(id, size, a, style, flag)` call.
type AcquireCall = (i32, u32, i32, u32, bool);

/// FontSysInterface for the defaults: records FontAcquire(id, size, a, style, flag).
struct TestFontSys {
    acquired: RefCell<Vec<AcquireCall>>,
}

impl FontSysInterface for TestFontSys {
    fn font_acquire(
        &self,
        _name: &str,
        _size: i32,
        _style: u32,
        _cp: i32,
        _flag: bool,
    ) -> Option<Rc<dyn FontInterface>> {
        None
    }
    fn font_acquire_by_id(&self, id: i32, size: u32, a: i32, style: u32, share: bool) -> Option<Rc<dyn FontInterface>> {
        self.acquired.borrow_mut().push((id, size, a, style, share));
        Some(RecFont::new(7, 11))
    }
    fn font_release(&self, _font: &Rc<dyn FontInterface>) -> bool {
        true
    }
}

#[test]
fn defaults_from_the_font_system_and_the_control_manager() {
    let e = outline_env();
    let fs = Rc::new(TestFontSys { acquired: RefCell::new(Vec::new()) });
    services::set_font_sys(Some(fs.clone()));
    let sys_font = RecFont::new(8, 12);
    services::wcm().unwrap().set_system_font(folders::SYS_FONT_DEFAULT, Some(sys_font.clone()));
    // Init, run with the FO and WCM setup, sets the font to the system font 0x68963c4c.
    let f = WinFolders::new();
    let w: WinRef = f.clone();
    let p: WinRef = e.parent.clone();
    assert!(p.child_add(&w));
    let got = f.font().unwrap();
    assert!(Rc::ptr_eq(&(got as Rc<dyn std::any::Any>), &(sys_font as Rc<dyn std::any::Any>)));
    // The row got the folders' font, so it did not ask the font system.
    assert!(fs.acquired.borrow().is_empty());
    // A row without a font: FontAcquire(9, 15, 0, 0, 1); without an image:
    // SystemBMP(0xe8963edf).
    let r = WinFolderRow::new();
    let rw: WinRef = r.clone();
    assert!(p.child_add(&rw));
    assert_eq!(*fs.acquired.borrow(), vec![(9, 15, 0, 0, true)]);
    assert!(r.font().is_some());
    assert_eq!(r.outline_metrics(), (40, 20));
    services::set_font_sys(None);
}

fn s(id: u32, v: &str) -> ScriptParam {
    (id, Some(VariantValue::String(v.to_string())))
}

#[test]
fn interpret_properties_both_passes() {
    let e = outline_env();
    let (f, _font) = folders_with(&e, &["old"]);
    let w: WinRef = f.clone();
    // Post pass: DeleteAllFolders, then every 1282 string with ID 0.
    let params = vec![s(props::FOLDER, "One"), (props::FOLDER, Some(VariantValue::Uint32(3))), s(props::FOLDER, "Two")];
    folders::interpret_properties(&w, &params, false);
    assert_eq!(f.folders().iter().map(|t| (t.name.as_str(), t.id)).collect::<Vec<_>>(), [("One", 0), ("Two", 0)]);
    assert!(av_win::script_props::interpret(folders::IID_IGZWINFOLDERS, &w, &[], false));
    assert_eq!(f.get_count(), 0);
    // Pre pass: font by ID, the outline image {group, instance}.
    let f9 = RecFont::new(9, 9);
    services::wcm().unwrap().set_system_font(0x77, Some(f9.clone()));
    let img = MemBuffer::new(48, 18);
    let img2 = img.clone();
    av_win::controls::value_support::set_buffer_loader(Some(Rc::new(move |g, i| {
        if (g, i) == (0x12, 0x34) { Some(img2.clone() as Rc<dyn av_win::draw::BufferInterface>) } else { None }
    })));
    folders::interpret_properties(
        &w,
        &[(props::FONT, Some(VariantValue::Uint32(0x77))), s(props::OUTLINE_IMAGE, "{12,34}")],
        true,
    );
    assert!(Rc::ptr_eq(&(f.font().unwrap() as Rc<dyn std::any::Any>), &(f9 as Rc<dyn std::any::Any>)));
    assert_eq!(f.outline_metrics(), (24, 18));
    assert!(w.get_param(0xFAA3_BE85).is_some());
    assert!(w.get_param(0xDAA3_B860).is_some());
    // The sscanf result is not checked: an unparsable key still records
    // the image parameter (with 0, 0 here).
    let f2 = WinFolders::new();
    let w2: WinRef = f2.clone();
    folders::interpret_properties(&w2, &[s(props::FONT, "main9"), s(props::OUTLINE_IMAGE, "nope")], true);
    assert!(f2.font().is_none());
    assert!(w2.get_param(0xFAA3_BE85).is_some());
    let v = w2.get_param(0xDAA3_B860).expect("image param");
    assert_eq!(*v.borrow(), VariantValue::ArrayUint8(vec![0; 8]));
}

/// The row's left mouse-down handler sends its message to its parent window, not to its notification target.
#[test]
fn a_row_click_goes_to_the_parent_not_the_target() {
    let e = outline_env();
    let (f, _font) = folders_with(&e, &["Alpha", "Beta", "Gamma", "Delta"]);
    f.recalc_tabs();
    f.on_paint();
    let rows = f.rows();
    // Point the clicked row's notification target elsewhere (the recorder).
    let other: WinRef = e.parent.clone();
    rows[1].set_notification_target(Some(&other));
    e.parent.clear();
    e.mouse(msg::MOUSE_DOWN_L, 50, 40, 0);
    // Original: the folders window (the row's parent) still gets {7,x,y}
    // and moves row 1 to the front.
    let now = f.rows();
    assert!(Rc::ptr_eq(&now[0], &rows[1]), "the folders window did not get the row's click");
}
