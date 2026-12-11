//! Covers the grid control: identifiers and constructor defaults, cell storage, shifting and copying, selection rules, sorting, keyboard and mouse handling with their notifications, hit testing, sizes, scrolling and scrollbar ranges, the paint sequence, and property parsing from UI-script-style parameter lists.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::com;
use av_win::controls::grid::script::{self, WinGridCellData, WinGridColData, WinGridRowData};
use av_win::controls::grid::{
    self, CellCoordinates, CellData, CellFormat, ExtraData, GridScrollbar, HitInfo, Object, WinGrid, WinGridInterface,
    cell_type, grid_flag, hit, notify, owner_draw,
};
use av_win::ctrl_mgr::{CtrlFactory, WinCtrlMgr, WinCtrlMgrInterface};
use av_win::draw::{BufferInterface, Rect};
use av_win::ids;
use av_win::message::{Message, key_flags, msg, vk};
use av_win::mgr::WindowManager;
use av_win::rz::{self, MessageTarget};
use av_win::script_props::{self, ScriptParam};
use av_win::services::{self, SndEventStd, SndSysInterface};
use av_win::testing::{self, MemBuffer};
use av_win::win::{WinInterface, WinRef, Window, finish_new};
use common::*;
use framework::VariantValue;
use framework::cast::*;

// ---------------------------------------------------------------------------
// Test doubles
// ---------------------------------------------------------------------------

/// A WinScrollbarInterface stand-in: records the slots the grid calls.
#[derive(Default)]
struct BarState {
    log: RefCell<Vec<String>>,
    value: Cell<i32>,
    msgs: RefCell<Vec<(u32, i32, i32, u64)>>,
}

struct FakeBar {
    win: Window,
    st: BarState,
}

impl FakeBar {
    fn new(id: u32) -> Rc<FakeBar> {
        let b = finish_new(FakeBar { win: Window::new(), st: BarState::default() });
        b.set_id(id);
        b.set_area(0, 0, 16, 16);
        b
    }
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.st.log.borrow_mut())
    }
}

impl WinInterface for FakeBar {
    fn grid_scrollbar_face(&self) -> Option<&dyn GridScrollbar> {
        Some(self)
    }
    av_win::impl_win_plumbing!(win);
    // the WinScrollbarInterface IID a scroll bar answers (the fake has no face for it)
    av_win::win_interface_ids! { FakeBar { iid grid::IID_IGZWINSCROLLBAR } }
    fn do_message(&self, m: &mut Message) -> bool {
        self.st.msgs.borrow_mut().push((m.msg_type, m.p1.trunc::<i32>(), m.p2.trunc::<i32>(), m.p3));
        true
    }
}

impl GridScrollbar for FakeBar {
    fn set_value(&self, v: i32) -> bool {
        self.st.value.set(v);
        self.st.log.borrow_mut().push(format!("SetValue({v})"));
        true
    }
    fn get_value(&self) -> i32 {
        self.st.value.get()
    }
    fn set_min_max(&self, a: i32, b: i32) -> bool {
        self.st.log.borrow_mut().push(format!("SetMinMax({a},{b})"));
        true
    }
    fn set_line_and_page_count(&self, l: u32, p: u32) -> bool {
        self.st.log.borrow_mut().push(format!("SetLineAndPageCount({l},{p})"));
        true
    }
    fn image_setup(&self, r: &Rect, img: Option<Rc<dyn BufferInterface>>, f: i32) -> bool {
        self.st.log.borrow_mut().push(format!(
            "ImageSetup({},{},{},{},{},{f})",
            r.left,
            r.top,
            r.right,
            r.bottom,
            img.is_some()
        ));
        true
    }
}

/// A scrollbar the factory made, with the four numbers it was made with.
type MadeBar = (Rc<FakeBar>, i32, i32, i32, i32);

/// The control factory half of the control manager: only scrollbars.
#[derive(Default)]
struct BarFactory {
    made: RefCell<Vec<MadeBar>>,
}

impl CtrlFactory for BarFactory {
    fn create_button_style(
        &self,
        _: &WinCtrlMgr,
        _: u32,
        _: u32,
        _: &str,
        _: Option<Rc<dyn BufferInterface>>,
        _: Option<&Rect>,
        _: u32,
    ) -> Option<WinRef> {
        None
    }
    fn create_label(&self, _: &WinCtrlMgr, _: u32, _: &str) -> Option<WinRef> {
        None
    }
    fn create_opt_grp(&self, _: &WinCtrlMgr, _: u32, _: &str, _: Option<&Rect>) -> Option<WinRef> {
        None
    }
    fn create_win_bmp(&self, _: &WinCtrlMgr, _: u32, _: Option<Rc<dyn BufferInterface>>, _: bool) -> Option<WinRef> {
        None
    }
    fn create_slider(&self, _: &WinCtrlMgr, _: u32, _: i32, _: i32, _: i32, _: i32) -> Option<WinRef> {
        None
    }
    fn create_scrollbar(
        &self,
        _: &WinCtrlMgr,
        id: u32,
        orientation: i32,
        min: i32,
        max: i32,
        page: i32,
    ) -> Option<WinRef> {
        let b = FakeBar::new(id);
        self.made.borrow_mut().push((b.clone(), orientation, min, max, page));
        Some(b)
    }
    fn create_spinner(&self, _: &WinCtrlMgr, _: u32, _: i32, _: i32, _: i32, _: i32, _: i32) -> Option<WinRef> {
        None
    }
    fn create_line_input(&self, _: &WinCtrlMgr, _: u32, _: bool) -> Option<WinRef> {
        None
    }
    fn create_default_ctrl(&self, _: &WinCtrlMgr, _: u32, _: u32) -> Option<WinRef> {
        None
    }
}

impl BarFactory {
    /// The bar this factory made that `w` refers to.
    fn bar(&self, w: &WinRef) -> Rc<FakeBar> {
        let made = self.made.borrow();
        let found = made.iter().find(|m| std::ptr::addr_eq(Rc::as_ptr(&m.0), Rc::as_ptr(w)));
        found.expect("a bar made by this factory").0.clone()
    }
}

/// Callback the host runs on each message it records.
type MessageHook = Box<dyn Fn(&mut Message)>;

/// The grid's parent and notification target: records every message.
struct Host {
    win: Window,
    msgs: RefCell<Vec<Message>>,
    hook: RefCell<Option<MessageHook>>,
}

impl WinInterface for Host {
    av_win::impl_win_plumbing!(win);
    fn do_message(&self, m: &mut Message) -> bool {
        if let Some(h) = self.hook.borrow().as_ref() {
            h(m);
        }
        self.msgs.borrow_mut().push(m.clone());
        // [`do_message`] returns false for the grid's notification types, and for the key-filter envelopes the manager passes up to parent windows.
        av_win::win::base::do_message(self, m)
    }
}

impl Host {
    /// The grid notifications (and the forwarded Escape key messages) as
    /// `(type, p1, p2, p3)`, emptied.
    fn take(&self) -> Vec<Message> {
        let all = std::mem::take(&mut *self.msgs.borrow_mut());
        let keep = [
            notify::KEY_DOWN,
            notify::SELECTION,
            notify::CLICK,
            notify::DOUBLE_CLICK,
            notify::DROP_DOWN_OUTSIDE,
            notify::HOVER,
            msg::KEY_DOWN,
            msg::KEY_UP,
        ];
        all.into_iter().filter(|m| keep.contains(&m.msg_type)).collect()
    }
}

/// `SS()` stand-in recording `EventCreate`.
#[derive(Default)]
struct Snd {
    log: RefCell<Vec<(u32, u32, u32)>>,
}

/// The sound event the fake hands out: the sound id it was created with.
struct SndEvt(#[allow(dead_code, reason = "the fake keeps the id it was created with; nothing reads it")] u32);
impl SndEventStd for SndEvt {}

impl SndSysInterface for Snd {
    fn event_create(&self, class: u32, iid: u32, id: u32, _a: u32, _b: u32, _c: u32) -> Option<Rc<dyn SndEventStd>> {
        self.log.borrow_mut().push((class, iid, id));
        Some(Rc::new(SndEvt(id)))
    }
    fn do_event(&self, _e: &Rc<dyn SndEventStd>) -> bool {
        true
    }
}

/// One owner-draw call as recorded: the arguments it got.
type DrawnCell = (u32, i32, i32, Rect, bool);

/// An owner-draw target (MessageTarget).
struct OwnerDraw {
    seen: RefCell<Vec<DrawnCell>>,
    answer_cells: Cell<bool>,
}

impl MessageTarget for OwnerDraw {
    fn do_message(&self, m: &mut Message) -> bool {
        let info = grid::owner_draw_info_of(m).expect("info");
        let i = info.borrow();
        self.seen.borrow_mut().push((m.msg_type, i.col, i.row, i.rect, i.data.is_some()));
        if m.msg_type == owner_draw::CELL { self.answer_cells.get() } else { true }
    }
}

struct Obj(u32);

impl Object for Obj {
    // The interface lookup: only the IID the test object was made with (55 or 66).
    framework::interfaces! { Obj {
        id 55 => |o| (o.0 == 55).then(|| o.clone() as framework::DynObj),
        id 66 => |o| (o.0 == 66).then(|| o.clone() as framework::DynObj),
    } }
}

// ---------------------------------------------------------------------------
// Setup
// ---------------------------------------------------------------------------

struct Env {
    _wm: Rc<WindowManager>,
    main: WinRef,
    mgr: Rc<WinCtrlMgr>,
    font: Rc<RecFont>,
    bars: Rc<BarFactory>,
}

/// The test window manager, plus a fresh control manager whose system font
/// 1754676300 records its calls and whose factory makes [`FakeBar`]s (or
/// nothing, as the shipped factory does for scrollbars).
fn env(with_bars: bool) -> Env {
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let mgr = WinCtrlMgr::new();
    mgr.init();
    let font = RecFont::new(8, 12);
    mgr.set_system_font(grid::SYS_FONT_DEFAULT, Some(font.clone()));
    let bars = Rc::new(BarFactory::default());
    if with_bars {
        mgr.set_factory(Some(bars.clone()));
    } else {
        mgr.set_factory(None);
    }
    services::set_wcm(Some(mgr.clone()));
    script_props::set_script_resources(None);
    Env { _wm: wm, main, mgr, font, bars }
}

fn host(env: &Env) -> Rc<Host> {
    let h = finish_new(Host { win: Window::new(), msgs: RefCell::new(Vec::new()), hook: RefCell::new(None) });
    h.set_area(0, 0, 800, 600);
    let w: WinRef = h.clone();
    assert!(env.main.child_add(&w));
    h
}

/// A grid with `flags` at (0, 0, w, h) inside a recording host.
fn grid_in(env: &Env, flags: u32, w: i32, h: i32) -> (Rc<WinGrid>, Rc<Host>) {
    let ho = host(env);
    let g = WinGrid::new_with_flags(flags);
    g.set_area(0, 0, w, h);
    let gw: WinRef = g.clone();
    assert!(ho.child_add(&gw));
    (g, ho)
}

/// The default flags without the limit modes: counts come from the used
/// range.
const USED_RANGE: u32 = grid::DEFAULT_FLAGS & !(grid_flag::COLUMN_LIMIT | grid_flag::ROW_LIMIT);

fn text(g: &WinGrid, c: i32, r: i32, s: &str) {
    assert!(g.set_cell_text_value(c, r, Some(s.as_bytes()), 0, 1, false));
}

fn cell_text(g: &WinGrid, c: i32, r: i32) -> Option<String> {
    if g.get_cell_type(c, r) != Some(cell_type::TEXT) {
        return None;
    }
    g.get_cell_text_value(c, r)
}

/// The text cells of rows `rows` and columns `cols`, row by row.
fn texts(g: &WinGrid, cols: std::ops::Range<i32>, rows: std::ops::Range<i32>) -> Vec<Vec<String>> {
    rows.map(|r| cols.clone().map(|c| cell_text(g, c, r).unwrap_or_default()).collect()).collect()
}

fn sel(g: &WinGrid) -> Vec<(i32, i32)> {
    g.grid.selection_list().iter().map(|c| (c.col, c.row)).collect()
}

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

fn key(g: &WinGrid, k: u32, f: u32) -> bool {
    let mut m = Message::key(msg::KEY_DOWN, k, f, 1);
    g.do_message(&mut m)
}

fn hit_at(g: &WinGrid, x: i32, y: i32) -> (bool, i32, i32, i32) {
    let mut r = -1;
    let mut c = CellCoordinates::new(-1, -1);
    let ok = g.do_cursor_hit_test(x, y, &mut r, &mut c);
    (ok, r, c.col, c.row)
}

// ---------------------------------------------------------------------------
// Identifiers, ctor, Init
// ---------------------------------------------------------------------------

#[test]
fn identifiers_ctor_defaults_and_registration() {
    let _env = env(false);
    // WinCOMDirector: AddCls(-626607681, CreateWinGrid) → new WinGrid(105471).
    assert_eq!(grid::CLSID_GZWIN_GRID, (-626607681i32).cast_unsigned());
    // The interface ID is `0xDAA6_B9BE`, which is -626607682 as a signed 32-bit value; querying it yields the grid interface.
    assert_eq!(grid::IID_IGZWINGRID, 0xDAA6_B9BE);
    assert_eq!(grid::DEFAULT_FLAGS, 0x19BFF);
    // The notification codes (OnKeyDown, DoArrowKey, OnMouseDownL, …).
    assert_eq!(
        [
            notify::KEY_DOWN,
            notify::SELECTION,
            notify::CLICK,
            notify::DOUBLE_CLICK,
            notify::DROP_DOWN_OUTSIDE,
            notify::HOVER
        ],
        [0x9A15_52D5, 0x9A15_52D2, 0x9A15_52D3, 0x9A15_52D4, 0x9A15_52D7, 0x9A15_52D6]
    );
    assert_eq!(
        [owner_draw::VERTICAL_LINE, owner_draw::HORIZONTAL_LINE, owner_draw::CELL],
        [(-92775248i32).cast_unsigned(), (-92775247i32).cast_unsigned(), (-92775246i32).cast_unsigned()]
    );
    assert_eq!(
        (grid::ID_VERTICAL_SCROLLBAR, grid::ID_HORIZONTAL_SCROLLBAR, grid::CMD_SCROLLBAR),
        (0x1A7C_4511, 0x1A7C_4510, 0x8871_13A3)
    );
    assert_eq!(
        (grid::IID_IGZWINSCROLLBAR, grid::IID_IGZWINTEXTEDIT, grid::CLSID_GZWIN_TEXT_EDIT),
        (1630689837, 588913751, 588913752)
    );

    let w = com::create_window(grid::CLSID_GZWIN_GRID).expect("registered");
    let g = grid::as_grid(&*w).expect("cGZWinGrid");
    assert!(grid::query_grid(&*w).is_some());
    assert!(g.query_interface(grid::IID_IGZWINGRID));
    assert!(g.query_interface(ids::IID_IGZWIN));
    assert!(!g.query_interface(ids::IID_IGZWINTEXT));
    assert!(std::ptr::eq(g.as_igz_win().win(), &raw const g.win));
    // Constructor defaults: a newly constructed grid has flags 105471.
    assert_eq!(g.grid.flags(), 105471);
    assert!(g.grid.needs_recalc());
    assert_eq!(g.get_gutters(), (5, 5, 5, 5));
    assert_eq!(g.get_cell_gutters(), (1, 1, 1, 1));
    assert_eq!(g.get_header_sizes(), (20, 80));
    assert_eq!((g.get_default_column_width(), g.get_default_row_height()), (100, 20));
    assert_eq!(g.get_selection_rules(), (1, i32::MAX));
    assert_eq!(g.get_cell_limits(), (-1, -1));
    assert_eq!(g.get_default_text_alignment(), 2);
    assert_eq!(g.get_first_visible_cell(), (0, 0));
    assert_eq!(g.get_visible_column_and_row_count(), (1.0, 1.0));
    assert_eq!(g.get_grid_colors(), (0, 0));
    assert_eq!(g.grid.last_click(), HitInfo { area: 0, col: -1, row: -1 });
    assert_eq!(g.grid.last_hover(), HitInfo { area: 0, col: -1, row: -1 });
    let (mut c, mut r) = (0, 0);
    assert!(!g.get_most_recently_added_cell(&mut c, &mut r));
    assert_eq!((c, r), (-1, -1));
    assert_eq!(g.grid.default_format().colors, [CellFormat::default().colors[0]; 6]);
}

#[test]
fn init_sets_default_formatting_and_drops_scrollbar_flags_without_scrollbars() {
    let env = env(false);
    let (g, _h) = grid_in(&env, grid::DEFAULT_FLAGS, 300, 200);
    let black = g.make_fill_color(0, 0, 0);
    let white = g.make_fill_color(255, 255, 255);
    // SetDefaultFormatting: the default format …
    let d = g.grid.default_format();
    assert!(d.font.is_some());
    assert_eq!(d.colors, [black, white, g.make_fill_color(192, 192, 192), white, white, black]);
    assert_eq!((d.wrap, d.h_align, d.v_align, d.border, d.border_color), (1, 2, 5, 0, black));
    // … the heading format, the outline and grid line colours.
    let h = g.grid.heading_format();
    assert_eq!(
        h.colors,
        [
            black,
            white,
            g.make_fill_color(128, 128, 128),
            g.make_fill_color(220, 220, 220),
            black,
            g.make_fill_color(220, 220, 255)
        ]
    );
    assert_eq!((h.wrap, h.h_align, h.v_align, h.border, h.border_color), (1, 2, 6, 0, black));
    assert_eq!(g.get_outline_color(), black);
    assert_eq!(g.get_grid_colors(), (0xFF00_0000, 0xFF00_0000));
    // Init: no LM() → language 1.
    assert_eq!(g.grid.language(), 1);
    // CreateScrollbar failed → ClearFlag(4), ClearFlag(2) (AddScrollBar).
    assert_eq!(g.grid.flags(), 0x19BFF & !6);
    assert!(g.grid.vertical_scrollbar().is_none() && g.grid.horizontal_scrollbar().is_none());
    // RecalculateAll: grid area (5,5,295,195), cell area below the 20-high
    // headers and right of the 80-wide row headers.
    assert_eq!(g.get_grid_area(), Rect::new(5, 5, 295, 195));
    assert_eq!(g.get_cell_area(), Rect::new(85, 25, 295, 195));
    assert_eq!(g.grid.cell_area_size(), (210, 170));
    assert!(!g.grid.needs_recalc());
    let (vc, vr) = g.get_visible_column_and_row_count();
    // 210 wide: 2 columns of 100 and 10/100 of the third (> 0.05).
    assert!(approx(vc, 2.1), "{vc}");
    // 170 high: 8 rows of 20 and half a ninth.
    assert!(approx(vr, 8.5), "{vr}");
}

#[test]
fn init_creates_both_scrollbars_and_places_them() {
    let env = env(true);
    let (g, _h) = grid_in(&env, grid::DEFAULT_FLAGS, 300, 200);
    let made = env.bars.made.borrow();
    // AddScrollBar: CreateScrollbar(444351761, 2, 0, 100, 0) then (444351760, 1, 0, 100, 0).
    assert_eq!(made.len(), 2);
    assert_eq!(
        (made[0].0.get_id(), made[0].1, made[0].2, made[0].3, made[0].4),
        (grid::ID_VERTICAL_SCROLLBAR, 2, 0, 100, 0)
    );
    assert_eq!(
        (made[1].0.get_id(), made[1].1, made[1].2, made[1].3, made[1].4),
        (grid::ID_HORIZONTAL_SCROLLBAR, 1, 0, 100, 0)
    );
    let (v, h) = (made[0].0.clone(), made[1].0.clone());
    assert_eq!(g.grid.flags(), grid::DEFAULT_FLAGS);
    // SetScrollBarPositions: vertical at the right below the column headers
    // (+1 for the outline flag), horizontal at the bottom right of the row
    // headers (gutter + 1 + width + 1).
    assert_eq!(v.win.area(), Rect::new(284, 26, 300, 184));
    assert_eq!(h.win.area(), Rect::new(87, 184, 284, 200));
    assert_eq!(v.win.parent_handle(), Some(g.win.handle()));
    // The cell area is short of both bars.
    assert_eq!(g.get_cell_area(), Rect::new(85, 25, 279, 179));
    let (vc, vr) = g.get_visible_column_and_row_count();
    assert!(approx(vc, 1.94), "{vc}");
    assert!(approx(vr, 7.7), "{vr}");
    // SetScrollBarValues in limit mode without limits: (0, visible), INT_MAX counts.
    let vl = v.take();
    assert!(
        vl.ends_with(&[
            "SetMinMax(0,7)".to_string(),
            format!("SetLineAndPageCount({},{})", i32::MAX, i32::MAX),
            "SetValue(0)".to_string()
        ]),
        "{vl:?}"
    );
    let hl = h.take();
    assert!(
        hl.ends_with(&[
            "SetMinMax(0,1)".to_string(),
            format!("SetLineAndPageCount({},{})", i32::MAX, i32::MAX),
            "SetValue(0)".to_string()
        ]),
        "{hl:?}"
    );
    // Removing the flag deletes the bar (SetFlags → RemoveScrollBar).
    g.clear_grid_flag(grid_flag::VERTICAL_SCROLLBAR);
    assert!(g.grid.vertical_scrollbar().is_none());
    assert!(g.grid.horizontal_scrollbar().is_some());
    assert!(g.grid.needs_recalc());
}

// ---------------------------------------------------------------------------
// Cells
// ---------------------------------------------------------------------------

#[test]
fn cell_storage_lookup_and_append() {
    let env = env(false);
    let (g, _h) = grid_in(&env, USED_RANGE, 300, 200);
    let mut used = Rect::new(9, 9, 9, 9);
    assert!(!g.get_cell_used_range(&mut used));
    assert_eq!(used, Rect::new(0, 0, 0, 0));
    text(&g, 2, 1, "b");
    text(&g, 0, 3, "a");
    assert_eq!(cell_text(&g, 2, 1).as_deref(), Some("b"));
    assert_eq!(g.get_cell_type(0, 3), Some(cell_type::TEXT));
    assert_eq!(g.get_cell_type(1, 1), None);
    assert!(g.get_cell_used_range(&mut used));
    assert_eq!(used, Rect::new(0, 1, 2, 3));
    let (mut c, mut r) = (0, 0);
    assert!(g.get_most_recently_added_cell(&mut c, &mut r));
    assert_eq!((c, r), (0, 3));
    // A length of 0 or -1 is strlen; otherwise the first `len` bytes.
    assert!(g.set_cell_text_value(1, 1, Some(b"hello"), 2, 1, false));
    assert_eq!(cell_text(&g, 1, 1).as_deref(), Some("he"));
    assert!(g.set_cell_text_value(1, 1, Some(b"xy\0z"), u32::MAX, 1, false));
    assert_eq!(cell_text(&g, 1, 1).as_deref(), Some("xy"));
    // INT_MAX column: after the row's last cell; INT_MAX row: below the
    // column's last cell; both: the largest used column, below its last row.
    text(&g, i32::MAX, 1, "end-of-row");
    assert_eq!(cell_text(&g, 3, 1).as_deref(), Some("end-of-row"));
    text(&g, 0, i32::MAX, "below");
    assert_eq!(cell_text(&g, 0, 4).as_deref(), Some("below"));
    text(&g, i32::MAX, i32::MAX, "corner");
    assert_eq!(cell_text(&g, 3, 2).as_deref(), Some("corner"));
    text(&g, i32::MAX, 7, "fresh row");
    assert_eq!(cell_text(&g, 0, 7).as_deref(), Some("fresh row"));
    // A null text clears the cell (and still records it).
    assert!(g.set_cell_text_value(0, 7, None, 0, 1, false));
    assert_eq!(g.get_cell_type(0, 7), None);
    // Limits: outside them the cell is cleared and nothing recorded.
    assert!(g.set_cell_limits(3, 6));
    assert!(!g.is_cell_within_bounds(3, 0));
    assert!(!g.is_cell_within_bounds(0, -1));
    assert!(g.set_cell_text_value(5, 0, Some(b"x"), 0, 1, false));
    assert_eq!(g.get_cell_type(5, 0), None);
    assert!(g.get_most_recently_added_cell(&mut c, &mut r));
    assert_eq!((c, r), (0, 7));
    assert!(!g.set_cell_bitmap(5, 0, Some(MemBuffer::new(2, 2)), 1));
    assert!(g.set_cell_limits(-1, -1));
    // Bitmaps.
    let bmp: Rc<dyn BufferInterface> = MemBuffer::new(4, 3);
    assert!(g.set_cell_bitmap(4, 4, Some(bmp.clone()), 1));
    assert_eq!(g.get_cell_type(4, 4), Some(cell_type::BITMAP));
    assert!(Rc::ptr_eq(&g.get_cell_bitmap(4, 4).unwrap(), &bmp));
    assert!(g.get_cell_text_value(4, 4).is_none());
    // ClearCell, ClearCellRect (clipped to the used range), ClearAllCells.
    assert!(g.clear_cell(2, 1));
    assert_eq!(g.get_cell_type(2, 1), None);
    assert!(g.clear_cell_rect(0, 0, 2, 2));
    assert_eq!(g.get_cell_type(1, 1), None);
    assert_eq!(cell_text(&g, 3, 1).as_deref(), Some("end-of-row"));
    assert!(g.clear_all_cells());
    assert!(!g.get_cell_used_range(&mut used));
    assert_eq!(g.get_matrix_data().borrow().count(), 0);
}

#[test]
fn formats_merge_default_row_column_cell() {
    let env = env(false);
    let (g, _h) = grid_in(&env, USED_RANGE, 300, 200);
    let d = g.grid.default_format();
    let mut row = CellFormat::default();
    row.colors[1] = 0x11;
    row.h_align = 4;
    assert!(g.set_cell_format(-1, 2, &row));
    let mut col = CellFormat::default();
    col.colors[1] = 0x22;
    col.v_align = 7;
    assert!(g.set_cell_format(1, -1, &col));
    assert!(g.set_cell_colors(1, 2, 0, 0x33));
    let out = g.cell_format(1, 2);
    // Default, then the row's, the column's, the cell's.
    assert_eq!(out.colors, [0x33, 0x22, d.colors[2], d.colors[3], d.colors[4], d.colors[5]]);
    assert_eq!((out.h_align, out.v_align, out.wrap), (4, 7, d.wrap));
    assert!(out.font.is_some());
    // A format-only cell (type 0) exists in the matrix but is not "used text".
    assert_eq!(g.get_cell_type(1, 2), Some(cell_type::NONE));
    // Column and row formats carry no explicit sizes (-1).
    assert_eq!(g.get_col_cell_format_extra(1).map(|e| (e.size, e.cached_size)), Some((-1, -1)));
    assert_eq!(g.get_col_row_cell_format_extra(5, 2).map(|e| e.format.h_align), Some(4));
    // ClearCellFormat removes a cell left without data.
    assert!(g.clear_cell_format(1, 2));
    assert_eq!(g.get_cell_type(1, 2), None);
    // The setters respect the bounds.
    assert!(g.set_cell_limits(1, 1));
    assert!(!g.set_cell_alignment(1, 0, 3, 6));
    assert!(!g.set_cell_format(1, 0, &col));
    assert!(g.set_cell_alignment(0, 0, 3, 6));
    assert!(g.set_cell_limits(-1, -1));
    // SetCellFormat(-1, -1) replaces the default format.
    let mut nd = d.clone();
    nd.colors[0] = 0x44;
    assert!(g.set_cell_format(-1, -1, &nd));
    assert_eq!(g.grid.default_format().colors[0], 0x44);
}

#[test]
fn extra_data_and_find_text() {
    let env = env(false);
    let (g, _h) = grid_in(&env, USED_RANGE, 300, 200);
    // A null pointer on an empty cell creates nothing.
    assert!(g.set_cell_extra_data(3, 3, None));
    assert_eq!(g.get_cell_type(3, 3), None);
    assert!(g.set_cell_extra_data(3, 3, Some(ExtraData::Raw(0x1234))));
    assert_eq!(g.get_cell_type(3, 3), Some(cell_type::NONE));
    assert_eq!(g.get_cell_extra_data(3, 3).map(|e| e.as_ptr()), Some(0x1234));
    assert_eq!(g.grid.extra_data_mode(), 1);
    assert!(g.set_column_extra_data(2, Some(ExtraData::Raw(7))));
    assert_eq!(g.get_column_extra_data(2).map(|e| e.as_ptr()), Some(7));
    // operator[]: reading an unknown row inserts a null entry.
    assert!(g.get_row_extra_data(9).is_none());
    // SetCellExtraDataObject stores the grid's own extra data, as the original does; mode 2
    // afterwards.
    assert!(g.set_extra_data(Some(ExtraData::Raw(0xABC))));
    let o: Rc<dyn Object> = Rc::new(Obj(55));
    assert!(g.set_cell_extra_data_object(3, 3, Some(o)));
    assert_eq!(g.get_cell_extra_data(3, 3).map(|e| e.as_ptr()), Some(0xABC));
    assert_eq!(g.grid.extra_data_mode(), 2);
    assert!(g.get_cell_extra_data_object(3, 3, 55).is_none());
    assert!(g.set_extra_data_object(Some(Rc::new(Obj(66)))));
    assert!(g.get_extra_data_object(66).is_some());
    assert!(g.get_extra_data_object(67).is_none());
    // FindCellText: row-major, substring, optional exact length, INT_MAX = all.
    text(&g, 0, 0, "alpha");
    text(&g, 1, 0, "beta");
    text(&g, 0, 1, "alphabet");
    let (mut c, mut r) = (-1, -1);
    assert!(g.find_cell_text(Some(b"bet"), 0, 0, i32::MAX, 0, i32::MAX, &mut c, &mut r, false));
    assert_eq!((c, r), (1, 0));
    assert!(g.find_cell_text(Some(b"alphabet"), 0, 0, i32::MAX, 0, i32::MAX, &mut c, &mut r, true));
    assert_eq!((c, r), (0, 1));
    assert!(!g.find_cell_text(Some(b"alp"), 0, 0, i32::MAX, 0, i32::MAX, &mut c, &mut r, true));
    assert!(!g.find_cell_text(Some(b"beta"), 0, 0, 1, 0, i32::MAX, &mut c, &mut r, false));
    assert!(!g.find_cell_text(None, 0, 0, i32::MAX, 0, i32::MAX, &mut c, &mut r, false));
}

// ---------------------------------------------------------------------------
// Insert / remove / copy
// ---------------------------------------------------------------------------

fn row_of(g: &WinGrid, cols: std::ops::Range<i32>) -> Vec<String> {
    texts(g, cols, 0..1).remove(0)
}

#[test]
fn make_room_shifts_on_insert() {
    let env = env(false);
    let (g, _h) = grid_in(&env, USED_RANGE, 300, 200);
    // Mode 4 (right): the cells from the column on move right by one. The
    // loop of MakeRoom also runs at the insertion column itself and moves
    // the cell on its left into it (verified in the binary), where the new
    // text then replaces it.
    text(&g, 1, 0, "a");
    text(&g, 2, 0, "b");
    assert!(g.set_cell_text_value(1, 0, Some(b"x"), 0, 4, false));
    assert_eq!(row_of(&g, 0..4), ["", "x", "a", "b"]);
    text(&g, 0, 0, "z");
    assert!(g.set_cell_text_value(1, 0, Some(b"y"), 0, 4, false));
    assert_eq!(row_of(&g, 0..5), ["", "y", "x", "a", "b"]);
    // Mode 1 replaces; mode 2 (left) moves the cells before the column one
    // to the left (column 0 is overwritten); mode 5 (down) moves the
    // column's cells from the row down.
    g.clear_all_cells();
    text(&g, 0, 0, "a");
    text(&g, 1, 0, "b");
    text(&g, 3, 0, "d");
    assert!(g.set_cell_text_value(2, 0, Some(b"x"), 0, 2, false));
    assert_eq!(row_of(&g, 0..4), ["b", "", "x", "d"]);
    g.clear_all_cells();
    text(&g, 0, 1, "p");
    text(&g, 0, 2, "q");
    assert!(g.set_cell_text_value(0, 1, Some(b"n"), 0, 5, false));
    assert_eq!(texts(&g, 0..1, 0..4), [[""], ["n"], ["p"], ["q"]]);
}

#[test]
fn delete_columns_and_rows_shift_back() {
    let env = env(false);
    let (g, _h) = grid_in(&env, USED_RANGE, 300, 200);
    for (c, s) in ["a", "b", "c", "d"].iter().enumerate() {
        text(&g, c.trunc::<i32>(), 0, s);
    }
    // Mode 0 = 2 ({1, 2, 1, 4}): shift left.
    assert!(g.delete_columns(1, 1, 0));
    assert_eq!(row_of(&g, 0..4), ["a", "c", "d", ""]);
    // Mode 1: no shift.
    assert!(g.delete_columns(1, 1, 1));
    assert_eq!(row_of(&g, 0..3), ["a", "", "d"]);
    assert!(!g.delete_columns(0, -1, 1));
    // Rows: mode 0 = 3 ({1, 1, 3, 1, 5}): shift up.
    g.clear_all_cells();
    for r in 0..4 {
        text(&g, 0, r, &format!("r{r}"));
    }
    assert!(g.delete_rows(1, 2, 0));
    assert_eq!(texts(&g, 0..1, 0..4), [["r0"], ["r3"], [""], [""]]);
    // A cell window is removed from the window set and the children.
    let child: WinRef = FakeBar::new(9);
    assert!(g.set_cell_window(2, 2, Some(&child), false, false, 1));
    assert_eq!(g.grid.cell_window_list().len(), 1);
    assert!(g.delete_columns(2, 1, 1));
    assert!(g.grid.cell_window_list().is_empty());
    assert!(child.win().parent_handle().is_none());
}

#[test]
fn copy_and_move_columns_and_rows() {
    let env = env(false);
    let (g, _h) = grid_in(&env, USED_RANGE, 300, 200);
    text(&g, 0, 0, "a0");
    text(&g, 0, 1, "a1");
    text(&g, 1, 0, "b0");
    g.set_column_heading(0, "A");
    assert!(g.set_column_extra_data(0, Some(ExtraData::Raw(5))));
    // Copy: the source stays.
    assert!(g.copy_columns(0, 3, 1, false));
    assert_eq!(texts(&g, 0..4, 0..2), [["a0", "b0", "", "a0"], ["a1", "", "", "a1"]].map(|r| r.map(String::from)));
    assert_eq!(g.get_column_heading(3), "A");
    assert_eq!(g.get_column_extra_data(3).map(|e| e.as_ptr()), Some(5));
    // Move with overlap towards higher columns runs backwards.
    assert!(g.copy_columns(0, 1, 2, true));
    assert_eq!(texts(&g, 0..4, 0..2), [["", "a0", "b0", "a0"], ["", "a1", "", "a1"]].map(|r| r.map(String::from)));
    assert_eq!(g.get_column_heading(1), "A");
    assert!(!g.grid.column_headings().contains_key(&0));
    assert!(g.get_column_extra_data(0).is_none());
    // Rows.
    assert!(g.copy_rows(1, 4, 1, true));
    assert_eq!(cell_text(&g, 1, 4).as_deref(), Some("a1"));
    assert_eq!(g.get_cell_type(1, 1), None);
    // The same source and destination does nothing.
    assert!(g.copy_rows(4, 4, 1, true));
    assert_eq!(cell_text(&g, 1, 4).as_deref(), Some("a1"));
}

// ---------------------------------------------------------------------------
// Selection
// ---------------------------------------------------------------------------

#[test]
fn selection_rules_and_limits() {
    let env = env(false);
    let (g, _h) = grid_in(&env, USED_RANGE, 300, 200);
    // Rule 1 (the default): a row is selected by any of its cells.
    assert!(g.add_cell_to_selection(1, 2, true));
    assert!(g.get_cell_is_selected(5, 2));
    assert!(!g.get_cell_is_selected(1, 3));
    assert!(!g.add_cell_to_selection(4, 2, true));
    assert_eq!(sel(&g), [(1, 2)]);
    // Rule 0: by column; SetSelectionRules clears the selection.
    assert!(g.set_selection_rules(0, 2));
    assert_eq!(g.get_selection_count(), 0);
    assert!(g.add_cell_to_selection(1, 2, true));
    assert!(g.get_cell_is_selected(1, 9));
    assert!(g.add_cell_to_selection(3, 0, true));
    // The maximum (2) is reached.
    assert!(!g.add_cell_to_selection(4, 0, true));
    assert_eq!(sel(&g), [(1, 2), (3, 0)]);
    // Deselecting removes every entry matching by the rule.
    assert!(g.add_cell_to_selection(1, 7, false));
    assert_eq!(sel(&g), [(3, 0)]);
    // Rule 2: exact cells.
    assert!(g.set_selection_rules(2, i32::MAX));
    assert!(g.add_cell_to_selection(1, 1, true));
    assert!(!g.get_cell_is_selected(1, 2));
    // SetSelection: false when the cell is already the only one.
    assert!(!g.set_selection(1, 1));
    assert!(g.set_selection(2, 2));
    assert_eq!(sel(&g), [(2, 2)]);
    assert_eq!(g.get_selection(), Some(CellCoordinates::new(2, 2)));
    let mut out = Vec::new();
    let mut n = 5;
    assert!(g.get_selection_array(Some(&mut out), &mut n));
    assert_eq!((n, out), (1, vec![CellCoordinates::new(2, 2)]));
    assert!(g.set_selection_rules(2, 0));
    assert!(!g.set_selection(0, 0));
    // ActLikeAListbox(columns, max, false): flags 0x2BA6 over the high
    // bits, column limit, no row limit, by row; selects (0, 0).
    assert!(g.act_like_a_listbox(3, 1, false));
    assert_eq!(g.grid.flags(), (USED_RANGE & 0xFFFC_0000) + 0x2BA6);
    assert_eq!(g.get_cell_limits(), (3, -1));
    assert_eq!(g.get_selection_rules(), (1, 1));
    assert_eq!(sel(&g), [(0, 0)]);
    assert!(g.act_like_a_listbox(2, 4, true));
    assert_eq!(g.grid.flags(), (USED_RANGE & 0xFFFC_0000) | 0x3BA6);
}

// ---------------------------------------------------------------------------
// Sorting
// ---------------------------------------------------------------------------

fn fruit_grid(g: &WinGrid) {
    g.clear_all_cells();
    for (r, (a, b)) in [("pear", "1"), ("Apple", "2"), ("fig", "3"), ("banana", "4")].iter().enumerate() {
        text(g, 0, r.trunc::<i32>(), a);
        text(g, 1, r.trunc::<i32>(), b);
    }
}

fn by_len(a: Option<&CellData>, b: Option<&CellData>) -> i32 {
    let l = |c: Option<&CellData>| c.and_then(|c| c.data.text().map(|t| t.len().trunc::<i32>())).unwrap_or(0);
    l(a) - l(b)
}

#[test]
fn sort_column_and_row() {
    let env = env(false);
    let (g, _h) = grid_in(&env, USED_RANGE, 300, 200);
    g.set_selection_rules(2, i32::MAX);
    fruit_grid(&g);
    g.add_cell_to_selection(0, 1, true);
    // Ascending (order 0), this column only: strcasecmp.
    g.sort_column(0, 0, false, None);
    assert_eq!(
        texts(&g, 0..2, 0..4),
        [["Apple", "1"], ["banana", "2"], ["fig", "3"], ["pear", "4"]].map(|r| r.map(String::from))
    );
    // The selected cell follows its row.
    assert_eq!(sel(&g), [(0, 0)]);
    // Descending, every column.
    fruit_grid(&g);
    g.sort_column(0, 1, true, None);
    assert_eq!(
        texts(&g, 0..2, 0..4),
        [["pear", "1"], ["fig", "3"], ["banana", "4"], ["Apple", "2"]].map(|r| r.map(String::from))
    );
    // A comparator of the caller.
    fruit_grid(&g);
    g.sort_column(0, 0, true, Some(by_len));
    assert_eq!(row_of(&g, 0..2), ["fig", "3"]);
    assert_eq!(texts(&g, 0..1, 0..4).concat(), ["fig", "pear", "Apple", "banana"]);
    // SortRow: the columns of row 0. The selection remap looks up the
    // selected cell's row among the sorted columns (verified in the binary).
    g.clear_all_cells();
    g.clear_selection();
    for (c, s) in ["c", "a", "b"].iter().enumerate() {
        text(&g, c.trunc::<i32>(), 0, s);
        text(&g, c.trunc::<i32>(), 1, &format!("{c}"));
    }
    g.add_cell_to_selection(2, 0, true);
    g.sort_row(0, 0, false, None);
    assert_eq!(texts(&g, 0..3, 0..2), [["a", "b", "c"], ["0", "1", "2"]].map(|r| r.map(String::from)));
    // Sorted columns [1, 2, 0]: row 0 of the selected cell is at index 2.
    assert_eq!(sel(&g), [(2, 0)]);
    g.sort_row(0, 1, true, None);
    assert_eq!(texts(&g, 0..3, 0..2), [["c", "b", "a"], ["2", "1", "0"]].map(|r| r.map(String::from)));
}

// ---------------------------------------------------------------------------
// Keyboard
// ---------------------------------------------------------------------------

#[test]
fn keyboard_navigation_selection_and_notifications() {
    let env = env(false);
    let (g, h) = grid_in(&env, USED_RANGE, 300, 200);
    let snd = Rc::new(Snd::default());
    services::set_ss(Some(snd.clone()));
    assert!(g.set_sound_id(2, 77));
    g.set_selection_rules(2, i32::MAX);
    for c in 0..3 {
        for r in 0..3 {
            text(&g, c, r, &format!("{c}{r}"));
        }
    }
    h.take();
    // Without a selection the current cell is (0, 1).
    assert!(key(&g, vk::DOWN, 0));
    assert_eq!(sel(&g), [(0, 2)]);
    let m = h.take();
    assert_eq!(m.len(), 2);
    assert_eq!((m[0].msg_type, m[0].p1), (notify::SELECTION, g.win.handle()));
    assert_eq!(*grid::coords_of(&m[0]).unwrap().borrow(), CellCoordinates::new(0, 2));
    assert_eq!((m[1].msg_type, m[1].p1, m[1].p2, m[1].p3), (notify::KEY_DOWN, g.win.handle(), u64::from(vk::DOWN), 0));
    // At the used range's last row: the cell stays (no sound).
    key(&g, vk::DOWN, 0);
    assert_eq!(sel(&g), [(0, 2)]);
    key(&g, vk::RIGHT, 0);
    key(&g, vk::RIGHT, 0);
    key(&g, vk::RIGHT, 0);
    assert_eq!(sel(&g), [(2, 2)]);
    assert!(snd.log.borrow().is_empty());
    // Shift extends.
    key(&g, vk::UP, key_flags::SHIFT);
    key(&g, vk::UP, key_flags::SHIFT);
    assert_eq!(sel(&g), [(2, 2), (2, 1), (2, 0)]);
    // At row 0: sound 2 (EventCreate(5, 1532115876, id)), nothing else.
    h.take();
    key(&g, vk::UP, 0);
    assert_eq!(*snd.log.borrow(), [(5, 1532115876, 77)]);
    assert_eq!(sel(&g), [(2, 2), (2, 1), (2, 0)]);
    let m = h.take();
    assert_eq!(m.iter().map(|m| m.msg_type).collect::<Vec<_>>(), [notify::KEY_DOWN]);
    // The SELECTION receiver can change the cell (read back).
    *h.hook.borrow_mut() = Some(Box::new(|m: &mut Message| {
        if let Some(c) = grid::coords_of(m) {
            c.borrow_mut().col = 0;
        }
    }));
    key(&g, vk::LEFT, 0);
    assert_eq!(sel(&g), [(0, 0)]);
    *h.hook.borrow_mut() = None;
    // Limit mode with limits: the edge plays the sound.
    g.set_grid_flag(grid_flag::COLUMN_LIMIT);
    g.set_cell_limits(1, -1);
    snd.log.borrow_mut().clear();
    key(&g, vk::RIGHT, 0);
    assert_eq!(snd.log.borrow().len(), 1);
    g.clear_grid_flag(grid_flag::COLUMN_LIMIT);
    g.set_cell_limits(-1, -1);
    // Escape goes to the notification target as {5, 27, flags}, key up {6, 27, flags}.
    h.take();
    key(&g, vk::ESCAPE, 2);
    let m = h.take();
    assert_eq!((m[0].msg_type, m[0].p1, m[0].p2), (msg::KEY_DOWN, 27, 2));
    assert_eq!((m[1].msg_type, m[1].p2), (notify::KEY_DOWN, 27));
    assert!(!g.on_key_up(vk::ESCAPE, 2));
    assert!(g.on_key_up(vk::RETURN, 0));
    let m = h.take();
    assert_eq!(m.len(), 1);
    assert_eq!((m[0].msg_type, m[0].p1, m[0].p2, m[0].p3), (msg::KEY_UP, 27, 2, 0));
    // Insert toggles 0x80.
    let f = g.grid.flags();
    key(&g, vk::INSERT, 0);
    assert_eq!(g.grid.flags(), f ^ grid_flag::INSERT_MODE);
    // Disabled: nothing.
    g.set_flag(av_win::flags::ENABLED, false);
    h.take();
    assert!(g.on_key_down(vk::DOWN, 0));
    assert!(h.take().is_empty());
}

#[test]
fn keyboard_scrolling_home_end_pages() {
    let env = env(false);
    let (g, _h) = grid_in(&env, USED_RANGE, 300, 200);
    for r in 0..30 {
        text(&g, 0, r, "x");
    }
    text(&g, 5, 0, "y");
    g.refresh();
    // 8.5 rows visible: PageDown scrolls by (int)8.5.
    key(&g, vk::NEXT, 0);
    assert_eq!(g.get_first_visible_cell(), (0, 8));
    key(&g, vk::PRIOR, 0);
    assert_eq!(g.get_first_visible_cell(), (0, 0));
    // End: the used range's last column and row (clamped by ScrollToColumn / Row).
    key(&g, vk::END, 0);
    assert_eq!(g.get_first_visible_cell(), (5, 29));
    key(&g, vk::HOME, 0);
    assert_eq!(g.get_first_visible_cell(), (0, 0));
    // The wheel scrolls by -(delta / 100) rows.
    g.on_mouse_wheel(0, 0, 0, -240);
    g.refresh();
    assert_eq!(g.get_first_visible_cell(), (0, 2));
}

// ---------------------------------------------------------------------------
// Hit testing
// ---------------------------------------------------------------------------

#[test]
fn hit_test_parts() {
    let env = env(true);
    let (g, _h) = grid_in(&env, grid::DEFAULT_FLAGS, 300, 200);
    // Cell area (85, 25, 279, 179), columns of 100, rows of 20.
    assert_eq!(g.get_cell_rect(0, 0), Rect::new(85, 25, 185, 45));
    assert_eq!(g.get_cell_rect(1, 2), Rect::new(185, 65, 285, 85));
    assert_eq!(hit_at(&g, 2, 2), (true, hit::OUTSIDE, 0, 0));
    assert_eq!(hit_at(&g, 100, 30), (true, hit::CELL, 0, 0));
    assert_eq!(hit_at(&g, 200, 70), (true, hit::CELL, 1, 2));
    // The cell area edges are inclusive.
    assert_eq!(hit_at(&g, 279, 179), (true, hit::CELL, 1, 7));
    assert_eq!(hit_at(&g, 100, 10), (true, hit::COLUMN_HEADER, 0, 0));
    assert_eq!(hit_at(&g, 40, 100), (true, hit::ROW_HEADER, 0, 3));
    assert_eq!(hit_at(&g, 40, 10), (true, hit::CORNER, 0, 0));
    // The bands are tested against the header height / width alone, not
    // the gutter plus them: y 20..24 is neither header nor cell.
    assert_eq!(hit_at(&g, 100, 22), (false, hit::NONE, 0, 0));
    // Over the vertical scrollbar.
    assert_eq!(hit_at(&g, 290, 100), (false, hit::NONE, 0, 0));
    // With one header only the bands are not tested.
    g.enable_headers(true, false);
    assert_eq!(hit_at(&g, 100, 10), (false, hit::NONE, 0, 0));
    assert!(!g.is_grid_flag_set(grid_flag::ROW_HEADERS));
    // Scrolled: the first visible column / row offset the rects.
    g.enable_headers(true, true);
    g.set_first_visible_cell(1, 3);
    g.refresh();
    assert_eq!(g.get_cell_rect(1, 3), Rect::new(85, 25, 185, 45));
    assert_eq!(hit_at(&g, 100, 30), (true, hit::CELL, 1, 3));
}

#[test]
fn header_areas() {
    let env = env(false);
    let (g, _h) = grid_in(&env, grid::DEFAULT_FLAGS, 300, 200);
    assert_eq!(g.column_header_area(1), Some(Rect::new(185, 5, 285, 25)));
    assert_eq!(g.column_header_area(-1), Some(Rect::new(5, 5, 295, 25)));
    assert_eq!(g.row_header_area(2), Some(Rect::new(5, 65, 85, 85)));
    // The whole band is as wide as the column header height (original).
    assert_eq!(g.row_header_area(-1), Some(Rect::new(5, 5, 25, 195)));
    assert!(!g.enable_headers(false, false));
    assert_eq!(g.column_header_area(0), None);
    assert_eq!(g.row_header_area(0), None);
    assert_eq!(g.get_cell_area(), Rect::new(5, 5, 295, 195));
}

// ---------------------------------------------------------------------------
// Sizes
// ---------------------------------------------------------------------------

#[test]
fn column_widths_row_heights_and_caches() {
    let env = env(false);
    let (g, _h) = grid_in(&env, USED_RANGE, 300, 200);
    assert!(g.set_column_width(1, 2, 30));
    assert_eq!(g.get_column_width(0, 4), 100 + 30 + 30 + 100);
    // A width <= 0 is stored as 0.
    assert!(g.set_column_width(1, 1, -5));
    assert_eq!(g.get_column_width(1, 1), 0);
    assert!(g.set_row_height(0, 1, 50));
    assert_eq!(g.get_row_height(0, 2), 70);
    assert_eq!(g.get_cell_rect(2, 1), Rect::new(85 + 100, 25 + 50, 85 + 130, 25 + 70));
    // A row with cells is as high as its tallest cell (a window's height or
    // CharHeight 12, plus the cell gutters), at least the default; cached.
    let tall: WinRef = FakeBar::new(1);
    tall.set_area(0, 0, 10, 33);
    assert!(g.set_cell_window(0, 3, Some(&tall), false, false, 1));
    assert_eq!(g.get_row_height(3, 1), 35);
    assert_eq!(g.get_row_cell_format_extra(3).map(|e| e.cached_size), Some(35));
    text(&g, 0, 4, "x");
    assert_eq!(g.get_row_height(4, 1), 20);
    // Without wrapping (flag 0x800) the lines in the column width count:
    // 100 / 8 = 12 characters a line, 3 lines of 12, plus 2.
    g.clear_grid_flag(grid_flag::TEXT_WRAPPING);
    text(&g, 0, 5, "0123456789012345678901234");
    assert_eq!(g.get_row_height(5, 1), 38);
    // PlaceCellWindow sizes a cell window to its cell inside the cell
    // gutters (SetArea, whatever the fit flags) when the cell is in the
    // visible range of the last RecalculateAll; outside it hides the window.
    let hidden: WinRef = FakeBar::new(4);
    assert!(g.set_cell_window(3, 2, Some(&hidden), false, false, 1));
    assert!(!hidden.get_flag(av_win::flags::VISIBLE));
    assert_eq!(hidden.win().area(), Rect::new(0, 0, 16, 16));
    text(&g, 3, 1, "w");
    g.refresh();
    // RecalculateAll (depth 1) ends with PlaceAllCellWindows: shown and
    // moved, sized only by the fit bits.
    assert!(hidden.get_flag(av_win::flags::VISIBLE));
    let r = g.get_cell_rect(3, 2);
    assert_eq!(hidden.win().area(), Rect::new(r.left + 1, r.top + 1, r.left + 17, r.top + 17));
    let wide: WinRef = FakeBar::new(2);
    assert!(g.set_cell_window(3, 0, Some(&wide), false, false, 1));
    let r = g.get_cell_rect(3, 0);
    assert_eq!(wide.win().area(), Rect::new(r.left + 1, r.top + 1, r.right - 1, r.bottom - 1));
    assert_eq!(wide.get_w(), 98);
    // ResizeColumnToFitCellWindows: a wider window becomes the cached width.
    wide.set_w(140);
    g.resize_column_to_fit_cell_windows(3, 1);
    assert_eq!(g.get_col_cell_format_extra(3).map(|e| e.cached_size), Some(140));
    assert_eq!(g.get_column_width(3, 1), 140);
    // An explicit width wins over the cache.
    g.set_column_width(3, 1, 60);
    assert_eq!(g.get_column_width(3, 1), 60);
    let fit: WinRef = FakeBar::new(3);
    assert!(g.set_cell_window(2, 0, Some(&fit), true, true, 1));
    let w = g.get_cell_window(2, 0).unwrap();
    let r = g.get_cell_rect(2, 0);
    assert_eq!(w.win().area(), Rect::new(r.left + 1, r.top + 1, r.right - 1, r.bottom - 1));
    let (mut c, mut rr) = (0, 0);
    assert!(g.is_window_a_cell_window(Some(&w), 0, Some(&mut c), Some(&mut rr)));
    assert_eq!((c, rr), (2, 0));
    assert!(g.is_window_a_cell_window(None, 3, None, None));
    // A window can be a cell window once.
    assert!(!g.set_cell_window(4, 4, Some(&w), false, false, 1));
}

// ---------------------------------------------------------------------------
// Scrolling and scrollbar ranges
// ---------------------------------------------------------------------------

#[test]
fn scroll_clamping_in_used_range_mode() {
    let env = env(false);
    let (g, _h) = grid_in(&env, USED_RANGE, 300, 200);
    for r in 0..12 {
        text(&g, 0, r, "x");
    }
    for c in 0..5 {
        text(&g, c, 0, "y");
    }
    g.refresh();
    // 12 rows: the first row moves back from the last one while the rows
    // from it do not fill the cell area (170 high): rows 3..11 are 180.
    assert!(g.scroll_cells_vertically(100));
    let (_, fr) = g.get_first_visible_cell();
    assert_eq!(fr, 3);
    assert!(g.scroll_cells_vertically(-100));
    assert_eq!(g.get_first_visible_cell().1, 0);
    // Columns 2..4 are 300 wide, more than the 210 of the cell area.
    assert!(g.scroll_pages_horizontally(1));
    assert_eq!(g.get_first_visible_cell().0, 2);
    // ScrollToRow / Column clamp to the last used one, no fit.
    assert!(g.scroll_to_row(50));
    assert_eq!(g.get_first_visible_cell().1, 11);
    assert!(g.scroll_to_column(-3));
    assert_eq!(g.get_first_visible_cell().0, -3);
    // MakeCellVisible scrolls vertically first, then horizontally.
    g.set_first_visible_cell(0, 0);
    g.refresh();
    assert!(!g.is_cell_visible(4, 10));
    assert!(g.make_cell_visible(4, 10));
    g.refresh();
    assert!(g.is_cell_visible(4, 10), "{:?}", g.get_first_visible_cell());
}

#[test]
fn scrollbar_values_and_commands() {
    let env = env(true);
    let (g, _h) = grid_in(&env, USED_RANGE, 300, 200);
    for r in 0..20 {
        text(&g, 0, r, "x");
    }
    for c in 0..4 {
        text(&g, c, 0, "y");
    }
    g.refresh();
    let v = g.grid.vertical_scrollbar().expect("vertical");
    let hz = g.grid.horizontal_scrollbar().expect("horizontal");
    let vb = env.bars.bar(&v);
    let hb = env.bars.bar(&hz);
    vb.take();
    hb.take();
    g.grid.set_scroll_bar_values(&*g);
    // Rows 20, 7.7 visible: max 20 - 7 = 13, page (int)(20 / 7.7 + 1) = 3.
    assert_eq!(vb.take(), ["SetMinMax(0,13)", "SetLineAndPageCount(13,3)", "SetValue(0)"]);
    // Columns 4, 1.94 visible: max 3, page (int)(4 / 1.94 + 1) = 3.
    assert_eq!(hb.take(), ["SetMinMax(0,3)", "SetLineAndPageCount(3,3)", "SetValue(0)"]);
    // A scrollbar command takes the scrollbar's value as the first row.
    vb.st.value.set(6);
    let mut m = Message::new(msg::COMMAND, u64::from(grid::CMD_SCROLLBAR), u64::from(grid::ID_VERTICAL_SCROLLBAR), 0);
    g.do_message(&mut m);
    assert_eq!(g.get_first_visible_cell(), (0, 6));
    assert!(g.grid.needs_recalc());
    hb.st.value.set(2);
    let mut m = Message::new(msg::COMMAND, u64::from(grid::CMD_SCROLLBAR), u64::from(grid::ID_HORIZONTAL_SCROLLBAR), 0);
    g.do_message(&mut m);
    assert_eq!(g.get_first_visible_cell(), (2, 6));
    // Arrow keys update the bars.
    g.set_selection(0, 7);
    vb.take();
    key(&g, vk::DOWN, 0);
    assert_eq!(vb.take().last().map(String::as_str), Some("SetValue(6)"));
    // ImageSetup with the image's buffer area (the rect argument is ignored).
    let img: Rc<dyn BufferInterface> = MemBuffer::new(12, 40);
    assert!(g.set_scroll_bar_image_vertical(Some(img), &Rect::new(1, 2, 3, 4)));
    assert_eq!(vb.take(), ["ImageSetup(0,0,12,40,true,0)"]);
    // Few cells: with the first visible cell (2, 6) past them nothing is
    // visible and the bars stay; from (0, 0) they go (RemoveScrollBar →
    // ChildDelete).
    g.clear_all_cells();
    text(&g, 0, 0, "only");
    g.refresh();
    assert_eq!(g.get_visible_column_and_row_count(), (0.0, 0.0));
    assert!(g.grid.vertical_scrollbar().is_some());
    g.set_first_visible_cell(0, 0);
    g.refresh();
    assert!(g.grid.vertical_scrollbar().is_none());
    assert!(g.grid.horizontal_scrollbar().is_none());
}

// ---------------------------------------------------------------------------
// Mouse and notifications
// ---------------------------------------------------------------------------

fn down(g: &WinGrid, x: i32, y: i32, f: u32) -> bool {
    let mut m = Message::mouse(msg::MOUSE_DOWN_L, x, y, f, 0);
    g.do_message(&mut m)
}

#[test]
fn mouse_clicks_selection_and_notifications() {
    let env = env(true);
    let (g, h) = grid_in(&env, grid::DEFAULT_FLAGS, 300, 200);
    for c in 0..3 {
        for r in 0..6 {
            text(&g, c, r, "x");
        }
    }
    g.set_selection_rules(2, i32::MAX);
    let now = Rc::new(Cell::new(1000u32));
    let n2 = now.clone();
    rz::set_clock(Some(Rc::new(move || n2.get())));
    h.take();
    // A click on cell (1, 2): selected alone, CLICK then SELECTION.
    assert!(down(&g, 200, 70, 0));
    assert_eq!(sel(&g), [(1, 2)]);
    let m = h.take();
    assert_eq!(m.len(), 2);
    assert_eq!((m[0].msg_type, m[0].p1), (notify::CLICK, g.win.handle()));
    assert_eq!(*grid::hit_info_of(&m[0]).unwrap().borrow(), HitInfo { area: hit::CELL, col: 1, row: 2 });
    assert_eq!(m[1].msg_type, notify::SELECTION);
    assert_eq!(*grid::coords_of(&m[1]).unwrap().borrow(), CellCoordinates::new(1, 2));
    // Again within 499 ms: DOUBLE_CLICK only.
    now.set(1300);
    down(&g, 201, 71, 0);
    let m = h.take();
    assert_eq!(m.iter().map(|m| m.msg_type).collect::<Vec<_>>(), [notify::DOUBLE_CLICK]);
    // The timer was reset: a third click is a plain click on the same
    // part, CLICK only.
    now.set(1400);
    down(&g, 201, 71, 0);
    assert_eq!(h.take().iter().map(|m| m.msg_type).collect::<Vec<_>>(), [notify::CLICK]);
    // Control toggles, Shift extends from the last selected cell.
    now.set(5000);
    down(&g, 100, 30, key_flags::CONTROL);
    assert_eq!(sel(&g), [(1, 2), (0, 0)]);
    now.set(9000);
    down(&g, 200, 50, key_flags::SHIFT);
    assert_eq!(sel(&g), [(1, 2), (0, 0), (0, 1), (1, 0), (1, 1)]);
    // The row header selects the row's used columns; the column header the
    // column's used rows.
    now.set(13000);
    down(&g, 40, 100, 0);
    assert_eq!(sel(&g), [(0, 3), (1, 3), (2, 3)]);
    assert_eq!(g.grid.last_click(), HitInfo { area: hit::ROW_HEADER, col: 0, row: 3 });
    now.set(17000);
    down(&g, 200, 10, 0);
    assert_eq!(sel(&g), [(1, 0), (1, 1), (1, 2), (1, 3), (1, 4), (1, 5)]);
    // A click in the gutter is the OUTSIDE part at (0, 0): CLICK and SELECTION.
    h.take();
    now.set(21000);
    down(&g, 2, 2, 0);
    let m = h.take();
    assert_eq!(*grid::hit_info_of(&m[0]).unwrap().borrow(), HitInfo { area: hit::OUTSIDE, col: 0, row: 0 });
    assert_eq!(*grid::coords_of(&m[1]).unwrap().borrow(), CellCoordinates::new(0, 0));
    // Hover: a change of part / cell, not outside.
    g.on_mouse_move(100, 30, 0);
    g.on_mouse_move(101, 31, 0);
    g.on_mouse_move(2, 2, 0);
    let m = h.take();
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].msg_type, notify::HOVER);
    assert_eq!(*grid::hit_info_of(&m[0]).unwrap().borrow(), HitInfo { area: hit::CELL, col: 0, row: 0 });
    assert_eq!(g.grid.last_hover(), HitInfo { area: hit::OUTSIDE, col: 0, row: 0 });
    // Disabled: nothing.
    g.set_flag(av_win::flags::ENABLED, false);
    assert!(down(&g, 200, 70, 0));
    assert!(h.take().is_empty());
    rz::set_clock(None);
}

#[test]
fn mouse_and_keys_through_the_window_manager() {
    let env = env(false);
    let ho = host(&env);
    let g = WinGrid::new_with_flags(USED_RANGE);
    g.set_area(50, 60, 350, 260);
    let gw: WinRef = g.clone();
    assert!(ho.child_add(&gw));
    for c in 0..3 {
        for r in 0..3 {
            text(&g, c, r, "x");
        }
    }
    g.refresh();
    ho.take();
    let wm = g.win.wm().unwrap();
    // Screen (250, 130) is (200, 70) in the grid: cell (1, 2).
    let mut down = Message::mouse(msg::MOUSE_DOWN_L, 250, 130, 0, 0);
    wm.process_mouse_message(&mut down);
    let mut up = Message::mouse(msg::MOUSE_UP_L, 250, 130, 0, 0);
    wm.process_mouse_message(&mut up);
    assert_eq!(sel(&g), [(1, 2)]);
    let m = ho.take();
    assert_eq!(m.iter().map(|m| m.msg_type).collect::<Vec<_>>(), [notify::CLICK, notify::SELECTION]);
    assert_eq!(*grid::coords_of(&m[1]).unwrap().borrow(), CellCoordinates::new(1, 2));
    // Keys go to the focus window.
    wm.set_focus(Some(&gw));
    let mut k = Message::key(msg::KEY_DOWN, vk::UP, 0, 1);
    wm.process_keyboard_message(&mut k);
    assert_eq!(sel(&g), [(1, 1)]);
    let m = ho.take();
    assert_eq!(m.iter().map(|m| m.msg_type).collect::<Vec<_>>(), [notify::SELECTION, notify::KEY_DOWN]);
}

#[test]
fn drop_down_mode_capture_and_forwarding() {
    let env = env(true);
    let (g, h) = grid_in(&env, grid::DEFAULT_FLAGS, 300, 200);
    for r in 0..12 {
        text(&g, 0, r, "x");
    }
    assert!(g.make_drop_down());
    assert!(g.is_grid_flag_set(grid_flag::DROP_DOWN));
    let gw: WinRef = g.clone();
    let wm = g.win.wm().unwrap();
    assert!(wm.get_capture().is_some_and(|c| Rc::ptr_eq(&c, &gw)));
    h.take();
    // Outside the window: DROP_DOWN_OUTSIDE {grid, 0, 0}.
    assert!(down(&g, 400, 10, 0));
    let m = h.take();
    assert_eq!((m[0].msg_type, m[0].p1, m[0].p2, m[0].p3), (notify::DROP_DOWN_OUTSIDE, g.win.handle(), 0, 0));
    // On the vertical scrollbar: forwarded in its coordinates.
    let v = g.grid.vertical_scrollbar().unwrap();
    let vb = env.bars.bar(&v);
    down(&g, 290, 100, 1);
    // The window manager's capture goes to the bar for the call and back
    // (its CAPTURE_CHANGED messages, old and new window handles).
    let (gh, bh) = (g.win.handle().trunc::<i32>(), v.win().handle().trunc::<i32>());
    assert_eq!(
        *vb.st.msgs.borrow(),
        [(msg::CAPTURE_CHANGED, gh, bh, 0), (msg::MOUSE_DOWN_L, 6, 74, 1), (msg::CAPTURE_CHANGED, bh, gh, 0)]
    );
    // Moving over the cells selects the cell under the mouse.
    g.on_mouse_move(100, 50, 0);
    assert_eq!(sel(&g), [(0, 1)]);
    assert_eq!(g.grid.last_click(), HitInfo { area: hit::CELL, col: 0, row: 1 });
    // Mouse up inside: CLICK with the part under the mouse.
    h.take();
    g.on_mouse_up_l(100, 70, 0);
    let m = h.take();
    assert_eq!(m[0].msg_type, notify::CLICK);
    assert_eq!(*grid::hit_info_of(&m[0]).unwrap().borrow(), HitInfo { area: hit::CELL, col: 0, row: 2 });
    // Leaving drop-down mode releases the capture.
    g.clear_grid_flag(grid_flag::DROP_DOWN);
    assert!(wm.get_capture().is_none());
}

// ---------------------------------------------------------------------------
// Paint
// ---------------------------------------------------------------------------

const PAINT_FLAGS: u32 = grid_flag::VERTICAL_LINES
    | grid_flag::HORIZONTAL_LINES
    | grid_flag::COLUMN_HEADERS
    | grid_flag::FILL_BACKGROUND
    | grid_flag::OUTLINE_WINDOW;

fn paint_grid(env: &Env) -> (Rc<WinGrid>, Rc<Host>) {
    let (g, h) = grid_in(env, PAINT_FLAGS, 200, 100);
    g.set_default_column_width(50);
    text(&g, 0, 0, "ab");
    text(&g, 1, 0, "cd");
    text(&g, 0, 1, "ef");
    let _ = take_dc_log(g.as_win());
    env.font.take();
    (g, h)
}

#[test]
fn paint_sequence() {
    let env = env(false);
    let (g, _h) = paint_grid(&env);
    let atd = g.win.area_to_draw_to();
    assert_eq!((atd.right - atd.left, atd.bottom - atd.top), (200, 100));
    assert!(g.on_paint());
    assert!(!g.grid.invalidate_pending());
    let (x0, y0) = (atd.left, atd.top);
    let line = 0xFF00_0000u32;
    let mut want = vec![
        format!("SetColor({:#x})", g.get_fill_color_rgb()),
        format!("Fill({},{},{},{})", atd.left, atd.top, atd.right, atd.bottom),
        // Cell area (5, 25, 195, 95); one vertical line after column 0 down
        // to the last row (25 + 40 - 1), one horizontal line after row 0 to
        // the last column (5 + 100 - 1): the lines after the last
        // column / row are not drawn.
        format!("SetColor({line:#x})"),
        "SetLineThickness(1)".into(),
        format!("Line({},{},{},{})", x0 + 55, y0 + 25, x0 + 55, y0 + 64),
        "SetLineThickness(1)".into(),
        format!("SetColor({line:#x})"),
        "SetLineThickness(1)".into(),
        format!("Line({},{},{},{})", x0 + 5, y0 + 45, x0 + 104, y0 + 45),
        "SetLineThickness(1)".into(),
        // The window outline.
        "PushState".into(),
        "SetLineThickness(1)".into(),
        format!("SetColor({:#x})", g.get_outline_color()),
    ];
    let log = take_dc_log(g.as_win());
    assert!(log.len() > want.len(), "{log:#?}");
    assert_eq!(log[..want.len()], want[..], "{log:#?}");
    assert_eq!(log.last().map(String::as_str), Some("PopState"));
    want.clear();
    // Column headings 0 ..= first + (int)visible (2.0): three, empty,
    // centred vertically (v_align 6) in (c * 50 + 5, 5, …, 25); then the
    // cells past the grid lines and inside the cell gutters, at the bottom
    // (v_align 5, h_align 2 != 5).
    let h = g.grid.heading_format();
    let d = g.grid.default_format();
    let heading = |l: i32, r: i32| {
        format!(
            "DrawTextParagraph({},{},{},{},\"\",0,{:#x},{:#x},true)",
            x0 + l,
            y0 + 9,
            x0 + r,
            y0 + 21,
            h.colors[0],
            h.colors[1]
        )
    };
    let cell = |l: i32, t: i32, r: i32, b: i32, s: &str| {
        format!(
            "DrawTextParagraph({},{},{},{},{s:?},0,{:#x},{:#x},true)",
            x0 + l,
            y0 + t,
            x0 + r,
            y0 + b,
            d.colors[0],
            d.colors[1]
        )
    };
    assert_eq!(
        env.font.draws(),
        [
            heading(5, 55),
            heading(55, 105),
            heading(105, 155),
            cell(7, 32, 54, 44, "ab"),
            cell(7, 52, 54, 64, "ef"),
            cell(57, 32, 104, 44, "cd")
        ]
    );
}

#[test]
fn paint_owner_draw_and_selection() {
    let env = env(false);
    let (g, _h) = paint_grid(&env);
    let atd = g.win.area_to_draw_to();
    let od = Rc::new(OwnerDraw { seen: RefCell::new(Vec::new()), answer_cells: Cell::new(false) });
    assert!(g.set_owner_draw_notification(Some(od.clone())));
    g.on_paint();
    let (x0, y0) = (atd.left, atd.top);
    let seen = od.seen.borrow().clone();
    // The vertical line of column 0, the horizontal line (with the vertical
    // line's rect, as the original fills it), then the four cells.
    assert_eq!(seen[0], (owner_draw::VERTICAL_LINE, 0, 0, Rect::new(x0 + 55, y0 + 25, x0 + 55, y0 + 95), false));
    assert_eq!(seen[1], (owner_draw::HORIZONTAL_LINE, 0, 0, Rect::new(x0 + 55, y0 + 25, x0 + 55, y0 + 95), false));
    assert_eq!(
        seen[2..],
        [
            (owner_draw::CELL, 0, 0, Rect::new(x0 + 5, y0 + 25, x0 + 55, y0 + 45), true),
            (owner_draw::CELL, 0, 1, Rect::new(x0 + 5, y0 + 45, x0 + 55, y0 + 65), true),
            (owner_draw::CELL, 1, 0, Rect::new(x0 + 55, y0 + 25, x0 + 105, y0 + 45), true),
            (owner_draw::CELL, 1, 1, Rect::new(x0 + 55, y0 + 45, x0 + 105, y0 + 65), false),
        ]
    );
    // The target answered false for the cells: no cell text.
    assert!(env.font.draws().iter().all(|s| s.contains("\"\"")));
    // A selected cell fills with the selected background.
    g.set_owner_draw_notification(None);
    g.set_selection_rules(2, i32::MAX);
    g.add_cell_to_selection(1, 1, true);
    g.on_paint();
    let buf = g.get_buffer_to_draw_to().unwrap();
    let mb = &buf;
    let d = g.grid.default_format();
    assert_eq!(mb.get_pixel((x0 + 80).cast_unsigned(), (y0 + 55).cast_unsigned()), d.colors[5] & 0xFF_FFFF);
    assert_eq!(mb.get_pixel((x0 + 30).cast_unsigned(), (y0 + 55).cast_unsigned()), d.colors[1] & 0xFF_FFFF);
}

// ---------------------------------------------------------------------------
// UI script properties
// ---------------------------------------------------------------------------

fn u(id: u32, v: u32) -> ScriptParam {
    (id, Some(VariantValue::Uint32(v)))
}

fn s(id: u32, v: &str) -> ScriptParam {
    (id, Some(VariantValue::String(v.to_string())))
}

#[test]
fn interpret_properties_like_a_ui_script() {
    let env = env(false);
    let (g, _h) = grid_in(&env, grid::DEFAULT_FLAGS, 300, 200);
    let font77 = RecFont::new(6, 10);
    env.mgr.set_system_font(77, Some(font77.clone()));
    env.mgr.set_font_mapping(77, Some("Mono"));
    script_props::set_string_loader(Some(Rc::new(|g, i| {
        (g == 0x6A23_1EAA && i == 0x0A6C_F0D3).then(|| "World".to_string())
    })));
    let bmp: Rc<dyn BufferInterface> = MemBuffer::new(4, 3);
    let b2 = bmp.clone();
    script_props::set_buffer_loader(Some(Rc::new(move |_t, g, i| (g == 1 && i == 2).then(|| b2.clone()))));
    let gw: WinRef = g.clone();
    let params: Vec<ScriptParam> = vec![
        u(61440, 77),
        u(5634, 3),
        u(5635, 1),
        s(61444, "(1,2,3,4)"),
        u(5637, 0),
        u(5638, 5),
        u(5654, 1),
        s(5636, "(255,0,0)"),
        u(5639, 60),
        u(5640, 18),
        u(5641, 1),
        u(5642, 22),
        u(5643, 40),
        u(5650, 0),
        u(5662, 1),
        s(5669, "0,0,40000,Hello"),
        s(5669, "1,0,10000,6a231eaa,0a6cf0d3"),
        s(5669, "2,0,41000,Txt,Mono,0xFF0000,3,6,1,0x00FF00"),
        s(5669, "0,1,2000,00000001,00000002"),
        s(5669, "1,2"),
        s(5670, "1,0,55"),
        s(5671, "2,4,30"),
    ];
    script::interpret_properties(&gw, &params, true);
    assert!(std::ptr::addr_eq(Rc::as_ptr(&g.get_default_font().unwrap()), Rc::as_ptr(&font77)));
    assert_eq!(g.get_param(script_props::PARAM_GZWIN_FONT).map(|v| v.borrow().clone()), Some(VariantValue::Uint32(77)));
    assert_eq!(g.get_default_text_alignment(), 3);
    assert!(g.get_default_text_wrapping());
    assert_eq!(g.get_gutters(), (1, 2, 3, 4));
    assert_eq!(g.get_selection_rules(), (0, 5));
    assert_eq!(g.get_outline_color(), g.make_fill_color(255, 0, 0));
    assert_eq!((g.get_default_column_width(), g.get_default_row_height()), (60, 18));
    // 5641 = 1: column headers only; 5642/5643 the sizes.
    assert!(g.is_grid_flag_set(grid_flag::COLUMN_HEADERS) && !g.is_grid_flag_set(grid_flag::ROW_HEADERS));
    assert_eq!(g.get_header_sizes(), (22, 40));
    // Flag properties: 5650 = 0 clears 0x20, 5662 = 1 sets 0x20000, 5654 = 1 sets 0x200.
    assert!(!g.is_grid_flag_set(grid_flag::VERTICAL_LINES));
    assert!(g.is_grid_flag_set(grid_flag::SEPARATE_BACKGROUNDS));
    assert!(g.is_grid_flag_set(grid_flag::OUTLINE_WINDOW));
    // The cells.
    assert_eq!(cell_text(&g, 0, 0).as_deref(), Some("Hello"));
    assert_eq!(cell_text(&g, 1, 0).as_deref(), Some("World"));
    assert_eq!(cell_text(&g, 2, 0).as_deref(), Some("Txt"));
    assert!(Rc::ptr_eq(&g.get_cell_bitmap(0, 1).unwrap(), &bmp));
    assert_eq!(g.get_cell_type(1, 2), None);
    let f = g.cell_format(2, 0);
    assert_eq!((f.colors[0], f.h_align, f.v_align, f.border, f.border_color), (0xFF_0000, 3, 6, 1, 0xFF00));
    assert!(std::ptr::addr_eq(Rc::as_ptr(f.font.as_ref().unwrap()), Rc::as_ptr(&font77)));
    // The cell data matrix on the window (parameter 679113014).
    let cells = script::script_cell_data(&*gw).expect("cell data");
    let cells = cells.borrow();
    assert_eq!(cells.count(), 4);
    assert_eq!(cells.get_cell_ptr(0, 0).map(|d| (d.flags, d.text.clone())), Some((0x40000, "Hello".to_string())));
    assert_eq!(cells.get_cell_ptr(1, 0).map(|d| (d.group, d.instance)), Some((0x6A23_1EAA, 0x0A6C_F0D3)));
    assert_eq!(
        cells.get_cell_ptr(2, 0).cloned(),
        Some(WinGridCellData {
            group: 0,
            instance: 0,
            flags: 0x41000,
            text: "Txt".into(),
            font_id: 77,
            color: 0xFF_0000,
            h_align: 3,
            v_align: 6,
            border: 1,
            border_color: 0xFF00
        })
    );
    // Columns and rows.
    assert_eq!(g.get_column_width(1, 1), 55);
    assert_eq!(g.get_row_height(2, 3), 90);
    let cols = script::script_column_data(&*gw).expect("column data");
    assert_eq!(cols.borrow().get_cell_ptr(1, 0).copied(), Some(WinGridColData { col: 1, second: 0, width: 55 }));
    let rows = script::script_row_data(&*gw).expect("row data");
    assert_eq!(rows.borrow().get_cell_ptr(0, 2).copied(), Some(WinGridRowData { first: 2, last: 4, height: 30 }));
    // The pass after the children: the grid line colours.
    script::interpret_properties(&gw, &[s(5667, "(1,2,3)")], false);
    assert_eq!(
        g.get_grid_colors(),
        (
            g.convert_native_to_packed_rgb(g.make_fill_color(1, 2, 3)),
            g.convert_native_to_packed_rgb(g.make_fill_color(0, 0, 0))
        )
    );
    script_props::set_string_loader(None);
    script_props::set_buffer_loader(None);
}

#[test]
fn interpret_properties_defaults_and_font_name() {
    let env = env(false);
    let (g, _h) = grid_in(&env, grid::DEFAULT_FLAGS, 300, 200);
    let gw: WinRef = g.clone();
    // A font name only sets the window's font parameter.
    let before = g.get_default_font().unwrap();
    script::interpret_properties(&gw, &[s(61440, "Some Font")], true);
    assert!(Rc::ptr_eq(&g.get_default_font().unwrap(), &before));
    assert_eq!(
        g.get_param(script_props::PARAM_GZWIN_FONT).map(|v| v.borrow().clone()),
        Some(VariantValue::String("Some Font".into()))
    );
    // The defaults of an empty list: no wrapping, gutters 0, rules (2, 1),
    // outline off and black, sizes 100 / 20, no headers, header sizes 0.
    script::interpret_properties(&gw, &[], true);
    assert!(!g.get_default_text_wrapping());
    assert_eq!(g.get_gutters(), (0, 0, 0, 0));
    assert_eq!(g.get_selection_rules(), (2, 1));
    assert!(!g.is_grid_flag_set(grid_flag::OUTLINE_WINDOW));
    assert_eq!(g.get_outline_color(), g.make_fill_color(0, 0, 0));
    assert_eq!((g.get_default_column_width(), g.get_default_row_height()), (100, 20));
    assert!(!g.is_grid_flag_set(grid_flag::COLUMN_HEADERS) && !g.is_grid_flag_set(grid_flag::ROW_HEADERS));
    assert_eq!(g.get_header_sizes(), (0, 0));
    assert!(script::script_cell_data(&*gw).is_none());
    // Not a grid: nothing.
    let other: WinRef = FakeBar::new(1);
    script::interpret_properties(&other, &[u(5634, 3)], true);
    // 5641 = 0: both headers.
    script::interpret_properties(&gw, &[u(5641, 0)], true);
    assert!(g.is_grid_flag_set(grid_flag::COLUMN_HEADERS) && g.is_grid_flag_set(grid_flag::ROW_HEADERS));
    // A literal cell with the flag word of the last flag property holding
    // 0x40000: the key is not scanned (group = the token count).
    script::interpret_properties(&gw, &[u(5663, 0x40000), s(5669, "3,3,0,00000009,00000006")], true);
    let cells = script::script_cell_data(&*gw).expect("cell data");
    assert_eq!(cells.borrow().get_cell_ptr(3, 3).map(|d| (d.group, d.instance)), Some((5, 0)));
}
