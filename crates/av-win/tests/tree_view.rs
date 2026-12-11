//! Tests the tree view control and its drag variant, including how property values are interpreted.

mod common;

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::com;
use av_win::controls::scrollbar::{self, WinScrollbarInterface};
use av_win::controls::tree_view::{
    self, ScriptMap, TVNodeInfo, TVNodeInsertInfo, WinTreeView, WinTreeViewDrag, WinTreeViewInterface, as_tree_view,
    drag_query_answer, insert_after, notify, params, props, tv_flag,
};
use av_win::draw::{BufferInterface, FontInterface, GraphicSystemInterface};
use av_win::ids;
use av_win::message::{Message, key_flags, msg, vk};
use av_win::mgr::WindowManager;
use av_win::platform::{CanvasEvent, WinEventQueue};
use av_win::script_props::{self, ScriptParam};
use av_win::services;
use av_win::testing::{self, MemBuffer, TestGraphicSystem};
use av_win::win::{self, WinInterface, WinRef, Window};
use common::RecFont;
use framework::cast::*;
use framework::math::Rect;
use framework::variant::VariantValue;

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// A buffer that records the calls the tree view makes (over a `MemBuffer`).
struct LogBuffer {
    inner: Rc<MemBuffer>,
    log: RefCell<Vec<String>>,
}

impl LogBuffer {
    fn new() -> Rc<LogBuffer> {
        Rc::new(LogBuffer { inner: MemBuffer::new(0, 0), log: RefCell::new(Vec::new()) })
    }
    fn rec(&self, s: String) {
        self.log.borrow_mut().push(s);
    }
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.borrow_mut())
    }
}

fn r(r: &Rect) -> String {
    format!("{},{},{},{}", r.left, r.top, r.right, r.bottom)
}

fn unwrap_buf(b: &dyn BufferInterface) -> &dyn BufferInterface {
    match (b as &dyn std::any::Any).downcast_ref::<LogBuffer>() {
        Some(l) => &*l.inner,
        None => b,
    }
}

impl BufferInterface for LogBuffer {
    fn init(&self, w: u32, h: u32, t: u32) -> bool {
        self.rec(format!("Init({w},{h},{t})"));
        self.inner.init(w, h, t)
    }
    fn shutdown(&self) -> bool {
        self.rec("Shutdown".into());
        self.inner.shutdown()
    }
    fn uninitialize(&self) -> bool {
        self.rec("Uninitialize".into());
        self.inner.uninitialize()
    }
    fn lock(&self, f: u32) -> bool {
        self.rec(format!("Lock({f:#x})"));
        self.inner.lock(f)
    }
    fn unlock(&self, f: u32) -> bool {
        self.rec(format!("Unlock({f:#x})"));
        self.inner.unlock(f)
    }
    framework::delegate! { to self.inner;
        fn is_locked(&self) -> bool;
        fn width(&self) -> u32;
        fn height(&self) -> u32;
        fn get_buffer_area(&self) -> Rect;
        fn get_color_type(&self) -> u32;
    }
    fn get_bits_per_pixel(&self) -> u32 {
        32
    }
    fn get_bytes_per_pixel(&self) -> u32 {
        4
    }
    fn fill(&self, c: u32, rect: &Rect, clip: Option<&Rect>) -> bool {
        self.rec(format!("Fill({c:#x},{},{})", r(rect), clip.map_or_else(|| "-".into(), r)));
        self.inner.fill(c, rect, clip)
    }
    fn fill_all(&self, c: u32, clip: Option<&Rect>) -> bool {
        self.rec(format!("FillAll({c:#x},{})", clip.map_or_else(|| "-".into(), r)));
        self.inner.fill_all(c, clip)
    }
    framework::delegate! { to self.inner;
        fn get_pixel(&self, x: u32, y: u32) -> u32;
        fn set_pixel(&self, x: u32, y: u32, v: u32);
    }
    fn set_transparency(&self, c: u32) {
        self.rec(format!("SetTransparency({c:#x})"));
        self.inner.set_transparency(c);
    }
    framework::delegate! { to self.inner;
        fn get_transparency(&self) -> bool;
        fn is_pixel_transparent(&self, x: u32, y: u32) -> bool;
        fn get_transparent_color(&self) -> Option<u32>;
        fn remove_transparency(&self);
    }
    fn draw_line(&self, x1: i32, y1: i32, x2: i32, y2: i32, c: u32, t: u32) -> bool {
        self.rec(format!("DrawLine({x1},{y1},{x2},{y2},{c:#x},{t})"));
        self.inner.draw_line(x1, y1, x2, y2, c, t)
    }
    fn blt(&self, src: &dyn BufferInterface, s: &Rect, d: &Rect, clip: Option<&Rect>) -> bool {
        self.rec(format!("Blt({} -> {})", r(s), r(d)));
        self.inner.blt(unwrap_buf(src), s, d, clip)
    }
    framework::delegate! { to self.inner;
        fn convert_rgb_value_to_native(&self, rr: u8, g: u8, b: u8) -> u32;
        fn convert_native_value_to_rgb(&self, v: u32) -> (u8, u8, u8);
        fn convert_rgba_value_to_native(&self, rr: u8, g: u8, b: u8, a: u8) -> u32;
        fn convert_native_value_to_rgba(&self, v: u32) -> (u8, u8, u8, u8);
    }
    fn is_ready(&self) -> bool {
        true
    }
}

/// `GS()` whose `CreateBuffer` hands out `LogBuffers`.
struct LogGS {
    base: Rc<TestGraphicSystem>,
    made: RefCell<Vec<Rc<LogBuffer>>>,
}

impl GraphicSystemInterface for LogGS {
    fn create_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        let b = LogBuffer::new();
        self.made.borrow_mut().push(b.clone());
        Some(b)
    }
    framework::delegate! { to self.base;
        fn active_draw_buffer(&self) -> Option<Rc<dyn BufferInterface>>;
        fn show_cursor(&self, show: bool) -> bool;
        fn convert_rgb_value_to_native(&self, rr: u8, g: u8, b: u8) -> u32;
        fn convert_native_value_to_rgb(&self, v: u32) -> (u8, u8, u8);
    }
}

/// The notification target: records every message and answers the drag
/// query.
struct Recorder {
    win: Window,
    log: RefCell<Vec<(u32, u64, u64, u64)>>,
    allow_drag: Cell<bool>,
    handle_drag: Cell<bool>,
}

impl WinInterface for Recorder {
    av_win::impl_win_plumbing!(win);

    fn do_message(&self, m: &mut Message) -> bool {
        self.log.borrow_mut().push((m.msg_type, m.p1, m.p2, m.p3));
        if let Some(a) = drag_query_answer(m) {
            a.set(self.allow_drag.get());
            return self.handle_drag.get();
        }
        win::base::do_message(self, m)
    }
}

impl Recorder {
    fn new() -> Rc<Recorder> {
        win::finish_new(Recorder {
            win: Window::new(),
            log: RefCell::new(Vec::new()),
            allow_drag: Cell::new(false),
            handle_drag: Cell::new(false),
        })
    }
    /// The tree view notifications received, in order.
    fn notes(&self) -> Vec<(u32, u64, u64, u64)> {
        self.log
            .borrow()
            .iter()
            .filter(|m| (notify::SELECTION_CHANGED..=notify::DROP).contains(&m.0))
            .copied()
            .collect()
    }
    fn clear(&self) {
        self.log.borrow_mut().clear();
    }
}

struct Env {
    wm: Rc<WindowManager>,
    gs: Rc<TestGraphicSystem>,
    parent: Rc<Recorder>,
    now: Rc<Cell<u32>>,
    font: Rc<RecFont>,
}

impl Drop for Env {
    fn drop(&mut self) {
        services::clear_all();
        av_win::rz::set_clock(None);
        script_props::set_buffer_loader(None);
    }
}

/// A 640 x 480 screen, the recording parent covering it, a manual clock and
/// a 6 x 12 recording font as `WCM()->SystemFont(1754676300)`.
fn env() -> Env {
    let (wm, gs) = testing::setup(640, 480);
    let now = Rc::new(Cell::new(1000u32));
    let n = now.clone();
    av_win::rz::set_clock(Some(Rc::new(move || n.get())));
    let font = RecFont::new(6, 12);
    let f: Rc<dyn FontInterface> = font.clone();
    services::wcm().unwrap().set_system_font(tree_view::DEFAULT_FONT_ID, Some(f));
    let parent = Recorder::new();
    let main = wm.get_main_window().expect("main window");
    let p: WinRef = parent.clone();
    main.child_add(&p);
    parent.set_area(0, 0, 640, 480);
    Env { wm, gs, parent, now, font }
}

/// [`env`] with `GS()` handing out recording buffers.
fn env_logged() -> (Env, Rc<LogGS>) {
    let e = env();
    let lg = Rc::new(LogGS { base: e.gs.clone(), made: RefCell::new(Vec::new()) });
    services::set_gs(Some(lg.clone()));
    (e, lg)
}

impl Env {
    /// A tree view of `w x h` at the parent's origin (the area is set before
    /// `ChildAdd`, so Init measures the real window), ID 77.
    fn tree(&self, w: i32, h: i32) -> Rc<WinTreeView> {
        let tv = WinTreeView::new();
        tv.set_id(77);
        tv.set_area(0, 0, w, h);
        let t: WinRef = tv.clone();
        let p: WinRef = self.parent.clone();
        assert!(p.child_add(&t));
        tv
    }

    fn mouse(&self, kind: u32, x: i32, y: i32, flags: u32) -> bool {
        let mut m = Message::mouse(kind, x, y, flags, 0);
        self.wm.process_mouse_message(&mut m)
    }

    fn key(&self, key: u32) -> bool {
        let mut m = Message::key(msg::KEY_DOWN, key, 0, 1);
        self.wm.process_keyboard_message(&mut m)
    }

    fn take_dc_log(&self) -> Vec<String> {
        self.gs.screen.soft_context().take_log()
    }
}

const ID: u64 = 77;

/// The recording buffer behind the tree view's offscreen buffer.
fn offscreen(lg: &LogGS, tv: &WinTreeView) -> Rc<LogBuffer> {
    let b = tv.offscreen_buffer().expect("offscreen buffer");
    lg.made
        .borrow()
        .iter()
        .find(|m| {
            std::ptr::eq(
                std::ptr::from_ref::<dyn Any>(&***m as &dyn std::any::Any).cast::<u8>(),
                std::ptr::from_ref::<dyn Any>(&*b as &dyn std::any::Any).cast::<u8>(),
            )
        })
        .cloned()
        .expect("made by the log GS")
}

/// root (hidden) → A [A1], B
fn two_rows(tv: &WinTreeView) -> (i32, i32, i32) {
    let a = tv.insert_node(0, insert_after::LAST, "A", 0);
    let a1 = tv.insert_node(a, insert_after::LAST, "A1", 0);
    let b = tv.insert_node(0, insert_after::LAST, "B", 0);
    (a, a1, b)
}

fn children(tv: &WinTreeView, id: i32) -> Vec<i32> {
    let mut v = Vec::new();
    assert!(tv.get_node_children(id, Some(&mut v)));
    v
}

// ---------------------------------------------------------------------------
// Constants and defaults
// ---------------------------------------------------------------------------

#[test]
fn constants_match_the_decompile() {
    // WinCOMDirector ctor / CreateWinTreeView; the interface lookup
    // `cmpl $0x3ae8e4d2` (988330706).
    assert_eq!(tree_view::CLSID_GZWIN_TREE_VIEW, 988330721);
    assert_eq!(tree_view::IID_IGZWINTREEVIEW, 988330706);
    // The SendMsg codes (`movl $0x1af5a13a..41, %edx`).
    assert_eq!(notify::SELECTION_CHANGED, 452305210);
    assert_eq!(notify::ACTIVATED, 452305211);
    assert_eq!(notify::EXPANDED, 452305212);
    assert_eq!(notify::COLLAPSED, 452305213);
    assert_eq!(notify::RIGHT_CLICK, 452305214);
    assert_eq!(notify::CLICKED, 452305215);
    assert_eq!(notify::BEGIN_DRAG, 452305216);
    assert_eq!(notify::DROP, 452305217);
    // Create*Scrollbar / DoMessage: `movl $0x1756bac7` / `$0x1756bac6`,
    // `movl $0x887113a3, %r15d`.
    assert_eq!(tree_view::HSCROLLBAR_ID, 0x1756_BAC7);
    assert_eq!(tree_view::VSCROLLBAR_ID, 0x1756_BAC6);
    assert_eq!(tree_view::SCROLLBAR_NOTIFY, 0x8871_13A3);
    // InternalInit: SystemFont(0x68963c4c); InitializeImageList:
    // DefaultColor(0x8963f6c), MakeFillColor(0,0,0x96) / (0xdc,0,0).
    assert_eq!(tree_view::DEFAULT_FONT_ID, 0x6896_3C4C);
    assert_eq!(tree_view::IMAGE_TRANSPARENT_COLOR_ID, 0x0896_3F6C);
    assert_eq!(tree_view::IMAGE_COLOR_NORMAL, (0, 0, 150));
    assert_eq!(tree_view::IMAGE_COLOR_SELECTED, (220, 0, 0));
    // ctor: 0x1d0 = 0xb, 0x200 = 0x2c, {0xdeadbeef, 16, 0, 9}, {3, 3, 3, 0}, 0x238 = 1.
    assert_eq!(tree_view::DEFAULT_IMAGE_SIZE, 11);
    assert_eq!(tree_view::DEFAULT_TV_FLAGS, 0x2C);
    assert_eq!(tree_view::DEFAULT_TV_FLAGS, tv_flag::ICONS | tv_flag::LINES | tv_flag::BACKGROUND);
    assert_eq!(tree_view::UNSET_COLOR, 0xDEAD_BEEF);
    assert_eq!((tree_view::DEFAULT_ROW_HEIGHT, tree_view::DEFAULT_BOX_SIZE, tree_view::DEFAULT_GUTTER), (16, 9, 3));
    assert_eq!(tree_view::DEFAULT_LINE_THICKNESS, 1);
    assert_eq!(tree_view::DEFAULT_SCROLLBAR_SIZE, 16);
    // Lock flags of Paint / DrawNode / DrawItem.
    assert_eq!(
        (tree_view::lock::FILL, tree_view::lock::LINE, tree_view::lock::RECT, tree_view::lock::BLT),
        (0x8001, 0x8004, 0x8008, 0x8010)
    );
    // InsertNode's switch: cmpl $-0x4 / $-0x3 / $-0x2.
    assert_eq!((insert_after::FIRST, insert_after::LAST, insert_after::SORT), (-2, -3, -4));
    // InterpretPropertiesWinTreeView: 0x1401..0x1406, 0x1336, 0x133f,
    // 0x408, 0xf016, 0x1407..0x1412, 0x1102.
    assert_eq!(
        (props::SHOW_ROOT, props::ICONS, props::LINES, props::MULTI_SELECT, props::ICON_GUTTER, props::BOX_SIZE),
        (0x1401, 0x1402, 0x1403, 0x1404, 0x1405, 0x1406)
    );
    assert_eq!((props::ROW_HEIGHT, props::BACKGROUND_COLOR, props::HIGHLIGHT_COLOR), (0x1336, 0x133F, 0x408));
    assert_eq!(
        (props::IMAGE, props::ROOT_TEXT, props::ROOT_IMAGE, props::ROOT_COLOR),
        (0xF016, 0x1407, 0x1408, 0x140C)
    );
    assert_eq!(
        (props::ROOT_FONT, props::ROOT_EXPANDED, props::ROOT_SELECTED, props::NODE),
        (0x1410, 0x1411, 0x1412, 0x1102)
    );
    assert_eq!(params::IMAGE_NAME_TO_INDEX, 1187121061);
    assert_eq!(params::IMAGE_INDEX_TO_NAME.cast_signed(), -960362552);
    assert_eq!(params::IMAGE_NAME_TO_KEY, 1723992066);
    assert_eq!(params::NODE_NAME_TO_FONT.cast_signed(), -2034098784);
    assert_eq!(params::NODE_NAME_TO_ID.cast_signed(), -423486077);
    assert_eq!(params::NODE_ID_TO_NAME, 650255925);
}

#[test]
fn ctor_defaults_and_interfaces() {
    let _e = env();
    let tv = WinTreeView::new();
    assert_eq!(tv.get_row_height(), 16);
    assert_eq!(tv.get_min_max_box_size(), 9);
    assert_eq!(tv.get_icon_gutter(), 3);
    assert_eq!(tv.get_gutters(), (3, 3));
    assert_eq!(tv.get_line_properties(), (0, 1));
    assert!(tv.get_tv_flag(tv_flag::ICONS) && tv.get_tv_flag(tv_flag::LINES) && tv.get_tv_flag(tv_flag::BACKGROUND));
    assert!(!tv.get_tv_flag(tv_flag::SHOW_ROOT) && !tv.get_tv_flag(tv_flag::MULTI_SELECT));
    for i in 0..4 {
        assert_eq!(tv.get_default_node_text_color(i), 0xDEAD_BEEF);
    }
    assert_eq!(tv.get_default_node_text_color(4), 0);
    assert_eq!(tv.background_color_raw(), 0xDEAD_BEEF);
    assert_eq!(tv.next_node_id(), 0);
    assert_eq!(tv.root_id(), None);
    assert_eq!(tv.image_count(), 0);
    assert_eq!(tv.get_selection(), -1);
    // The interface lookup: 988330706, then Window's.
    assert!(tv.query_interface(tree_view::IID_IGZWINTREEVIEW));
    assert!(tv.query_interface(ids::IID_IGZWIN));
    assert!(!tv.query_interface(ids::IID_IGZWINSCROLLBAR));
    let w: WinRef = tv.clone();
    assert!(as_tree_view(&*w).is_some());
    // The registered factory and interpreter.
    let made = com::create_window(tree_view::CLSID_GZWIN_TREE_VIEW).expect("factory");
    assert!(as_tree_view(&*made).is_some());
    assert!(script_props::interpreters().contains(&tree_view::IID_IGZWINTREEVIEW));
    // The default node info sets all images to -1 and the colours to {0, -1, -1, 0}, using indices
    // 0, 2, 1, 3.
    // The other value is set to 0x1_0001.
    let info = TVNodeInfo::default();
    assert_eq!(info.icons, [-1; 4]);
    assert_eq!(info.text_colors, [0, u32::MAX, u32::MAX, 0]);
    assert!(info.expanded && info.visible && !info.is_root && !info.selected);
}

#[test]
fn init_builds_root_images_and_buffer() {
    let e = env();
    let tv = e.tree(200, 100);
    // InternalInit: background 0xFFFFFFFF, text colours MakeFillColor
    // (0,0,0) (255,255,255) (255,255,255) (0,0,0) (the test buffer packs RGB).
    assert_eq!(tv.background_color_raw(), 0xFFFF_FFFF);
    assert_eq!(tv.get_background_color(), 0x00FF_FFFF);
    assert_eq!(
        (0..4).map(|i| tv.get_default_node_text_color(i)).collect::<Vec<_>>(),
        vec![0, 0x00FF_FFFF, 0x00FF_FFFF, 0]
    );
    assert_eq!(tv.get_highlight_color(), 0);
    // CreateRootNode: ID 0, expanded, root, images 0..3, insert-after -3.
    assert_eq!(tv.root_id(), Some(0));
    assert_eq!(tv.next_node_id(), 1);
    assert!(tv.get_node_expanded(0));
    assert_eq!((0..4).map(|i| tv.get_node_icon(0, i)).collect::<Vec<_>>(), vec![0, 1, 2, 3]);
    assert_eq!(tv.get_node_insert_after(0), -3);
    assert_eq!(tv.get_node_parent(0), -1);
    let info = tv.node_info(0).expect("root node");
    assert!(info.is_root && info.expanded);
    let f: Rc<dyn FontInterface> = e.font.clone();
    assert!(Rc::ptr_eq(&tv.get_node_font(0).unwrap(), &f));
    // InitializeImageList: four 11 x 11 images; the widest image is 11.
    assert_eq!(tv.image_count(), 4);
    assert_eq!(tv.layout_metrics().0, 11);
    assert_eq!(tv.get_row_height(), 16);
    let px = |i: i32, x: u32, y: u32| {
        let (b, rect) = tv.get_image(i).unwrap();
        assert_eq!(rect, Rect::new(0, 0, 11, 11));
        (&*b.unwrap() as &dyn std::any::Any).downcast_ref::<MemBuffer>().unwrap().pixel(x, y)
    };
    assert_eq!(px(0, 5, 5), 0xFF00_0096);
    assert_eq!(px(1, 5, 5), 0xFFDC_0000);
    // Images 2 and 3: DrawTriangle((0,0), (5.5,11), (11,0)) on the
    // transparent colour: row 0 is x 0..11, row 10 only x 5.
    let transparent = services::wcm().unwrap().default_color(tree_view::IMAGE_TRANSPARENT_COLOR_ID) | 0xFF00_0000;
    assert_eq!(px(2, 0, 0), 0xFF00_0096);
    assert_eq!(px(2, 10, 0), 0xFF00_0096);
    assert_eq!(px(2, 5, 10), 0xFF00_0096);
    assert_eq!(px(2, 4, 10), transparent);
    assert_eq!(px(2, 6, 10), transparent);
    assert_eq!(px(3, 5, 10), 0xFFDC_0000);
    // The offscreen buffer exists; no rows, so it is 1 x 1.
    let b = tv.offscreen_buffer().unwrap();
    assert_eq!((b.width(), b.height()), (1, 1));
}

#[test]
fn image_list_operations() {
    let e = env();
    let tv = e.tree(200, 100);
    // AddImage: none without a buffer; an empty rect is the whole buffer;
    // the widest image and the row height (height + 2) grow.
    assert_eq!(tv.add_image(None, &Rect::new(0, 0, 0, 0)), -1);
    let b1: Rc<dyn BufferInterface> = MemBuffer::new(30, 20);
    assert_eq!(tv.add_image(Some(b1.clone()), &Rect::new(5, 5, 1, 9)), 4);
    assert_eq!(tv.get_image(4).unwrap().1, Rect::new(0, 0, 30, 20));
    assert_eq!(tv.layout_metrics().0, 30);
    assert_eq!(tv.get_row_height(), 22);
    assert_eq!(tv.add_image(Some(b1.clone()), &Rect::new(2, 2, 10, 8)), 5);
    assert_eq!(tv.get_image(5).unwrap().1, Rect::new(2, 2, 10, 8));
    assert_eq!(tv.get_row_height(), 22);
    // GetImage: unsigned bound.
    assert!(tv.get_image(6).is_none());
    assert!(tv.get_image(-1).is_none());
    // AddDefaultImage: 0..3 only; a null buffer keeps the rect as given.
    assert!(!tv.add_default_image(4, Some(b1.clone()), &Rect::new(0, 0, 1, 1)));
    assert!(tv.add_default_image(1, None, &Rect::new(0, 0, 3, 40)));
    assert!(tv.get_image(1).unwrap().0.is_none());
    assert_eq!(tv.get_row_height(), 42);
    // ClearImageList keeps the four built-in slots.
    tv.clear_image_list();
    assert_eq!(tv.image_count(), 4);
    tv.clear_image_list();
    assert_eq!(tv.image_count(), 4);
}

#[test]
fn setters_mark_recalculation() {
    let e = env();
    let tv = e.tree(200, 100);
    tv.recalculate_all();
    assert!(!tv.state_flags().0);
    tv.set_tv_flag(tv_flag::ICONS, true); // unchanged: nothing
    assert!(!tv.state_flags().0);
    tv.set_tv_flag(tv_flag::ICONS, false);
    assert!(tv.state_flags().0 && !tv.get_tv_flag(tv_flag::ICONS));
    tv.recalculate_all();
    tv.set_gutters(3, 3);
    assert!(!tv.state_flags().0);
    tv.set_gutters(4, 5);
    assert_eq!(tv.get_gutters(), (4, 5));
    assert!(tv.state_flags().0);
    tv.recalculate_all();
    // SetMinMaxBoxSize: the unsigned minimum with 11.
    tv.set_min_max_box_size(40);
    assert_eq!(tv.get_min_max_box_size(), 11);
    tv.set_min_max_box_size(7);
    assert_eq!(tv.get_min_max_box_size(), 7);
    tv.recalculate_all();
    // SetLineProperties only stores.
    tv.set_line_properties(0x123, 2);
    assert_eq!(tv.get_line_properties(), (0x123, 2));
    assert!(!tv.state_flags().0);
    // SetHighlightColor repaints only with a selection.
    tv.set_highlight_color(0x55);
    assert_eq!(tv.get_highlight_color(), 0x55);
    assert!(!tv.state_flags().0);
    let a = tv.insert_node(0, insert_after::LAST, "A", 0);
    tv.recalculate_all();
    tv.add_selection(a, true);
    tv.recalculate_all();
    tv.set_highlight_color(0x66);
    assert!(tv.state_flags().0);
    // SetBackgroundColor stores ConvertNativeToPackedRGB (0xFF alpha).
    tv.set_background_color(0x0010_2030);
    assert_eq!(tv.background_color_raw(), 0xFF10_2030);
    assert_eq!(tv.get_background_color(), 0x0010_2030);
    // Default text colours: indices 0..3 only.
    tv.set_default_node_text_color(2, 0x77);
    tv.set_default_node_text_color(9, 0x88);
    assert_eq!(tv.get_default_node_text_color(2), 0x77);
}

// ---------------------------------------------------------------------------
// Nodes
// ---------------------------------------------------------------------------

#[test]
fn insert_positions() {
    let e = env();
    let tv = e.tree(200, 100);
    // -3 appends, -2 prepends (push_front).
    let b = tv.insert_node(0, insert_after::LAST, "b", 0);
    let a = tv.insert_node(0, insert_after::LAST, "a", 0);
    let c = tv.insert_node(0, insert_after::FIRST, "c", 0);
    assert_eq!(children(&tv, 0), vec![c, b, a]);
    assert_eq!(tv.get_node_children_count(0), 3);
    // A node ID as insert-after: in front of that child (list::insert at
    // the found position); a node that is not a child: at the end.
    let x = tv.insert_node(0, b, "x", 0);
    assert_eq!(children(&tv, 0), vec![c, x, b, a]);
    let y = tv.insert_node(0, c, "y", 0);
    assert_eq!(children(&tv, 0), vec![y, c, x, b, a]);
    let a1 = tv.insert_node(a, insert_after::LAST, "a1", 0);
    let z = tv.insert_node(0, a1, "z", 0);
    assert_eq!(children(&tv, 0), vec![y, c, x, b, a, z]);
    // An unknown insert-after node: -1, but the ID was taken.
    let next = tv.next_node_id();
    assert_eq!(tv.insert_node(0, 999, "lost", 0), -1);
    assert_eq!(tv.next_node_id(), next + 1);
    // An unknown parent: -1 before anything is built.
    assert_eq!(tv.insert_node(999, insert_after::LAST, "lost", 0), -1);
    assert_eq!(tv.next_node_id(), next + 1);
    // Parent, insert-after value, text, user data.
    assert_eq!(tv.get_node_parent(a1), a);
    assert_eq!(tv.get_node_insert_after(x), b);
    assert_eq!(tv.get_node_insert_after(c), -2);
    assert_eq!(tv.get_node_text(x), "x");
    assert_eq!(tv.get_node_text(12345), "");
    // InsertNode(parent, after, text, user): images 0..3, collapsed.
    assert_eq!((0..4).map(|i| tv.get_node_icon(x, i)).collect::<Vec<_>>(), vec![0, 1, 2, 3]);
    assert!(!tv.get_node_expanded(x));
    // The 7-argument overload stores the images given and no user data.
    let w = tv.insert_node_with_icons(0, insert_after::LAST, "w", 9, 8, 7, 6);
    assert_eq!((0..4).map(|i| tv.get_node_icon(w, i)).collect::<Vec<_>>(), vec![9, 8, 7, 6]);
    assert_eq!(tv.get_node_user_data(w), 0);
}

#[test]
fn sorted_insert_uses_string_order() {
    let e = env();
    let tv = e.tree(200, 100);
    let p = tv.insert_node(0, insert_after::LAST, "P", 0);
    let s = |t: &str| tv.insert_node(p, insert_after::SORT, t, 0);
    let m = s("m");
    let c = s("c");
    let x = s("x");
    // Equal text: in front of the existing one (memcmp 0, length >=).
    let c2 = s("c");
    // "ca" sorts after "c" (shorter prefix first) and before "m".
    let ca = s("ca");
    let empty = s("");
    assert_eq!(children(&tv, p), vec![empty, c2, c, ca, m, x]);
    // Byte order: "B" (0x42) before "a" (0x61).
    let big_b = s("B");
    assert_eq!(children(&tv, p)[1], big_b);
}

#[test]
fn transfer_node_positions() {
    let e = env();
    let tv = e.tree(200, 100);
    let a = tv.insert_node(0, insert_after::LAST, "a", 0);
    let b = tv.insert_node(0, insert_after::LAST, "b", 0);
    let c = tv.insert_node(0, insert_after::LAST, "c", 0);
    let a1 = tv.insert_node(a, insert_after::LAST, "a1", 0);
    let a2 = tv.insert_node(a, insert_after::LAST, "a2", 0);
    tv.recalculate_all();
    // -3: at the end of the new parent; counts and parent follow.
    tv.transfer_node(c, a, insert_after::LAST);
    assert_eq!(children(&tv, a), vec![a1, a2, c]);
    assert_eq!(children(&tv, 0), vec![a, b]);
    assert_eq!((tv.get_node_children_count(a), tv.get_node_children_count(0)), (3, 2));
    assert_eq!(tv.get_node_parent(c), a);
    assert!(tv.state_flags().0);
    // -2 within the same parent: to the front.
    tv.transfer_node(c, a, insert_after::FIRST);
    assert_eq!(children(&tv, a), vec![c, a1, a2]);
    assert_eq!(tv.get_node_children_count(a), 3);
    // After a named child.
    tv.transfer_node(c, a, a1);
    assert_eq!(children(&tv, a), vec![a1, c, a2]);
    // Splicing onto itself (after its predecessor): nothing moves.
    tv.transfer_node(c, a, a1);
    assert_eq!(children(&tv, a), vec![a1, c, a2]);
    // A named node that is not a child: end()->next, the front.
    tv.transfer_node(c, 0, a1);
    assert_eq!(children(&tv, 0), vec![c, a, b]);
    // insert-after 0 (not -2 / -3, not > 0): the front.
    tv.transfer_node(b, 0, 0);
    assert_eq!(children(&tv, 0), vec![b, c, a]);
    // The root has no parent; unknown nodes: nothing.
    tv.transfer_node(0, a, insert_after::LAST);
    tv.transfer_node(999, a, insert_after::LAST);
    tv.transfer_node(c, 999, insert_after::LAST);
    assert_eq!(children(&tv, 0), vec![b, c, a]);
    assert_eq!(children(&tv, a), vec![a1, a2]);
}

#[test]
fn remove_node_subtree_and_selection() {
    let e = env();
    let tv = e.tree(200, 100);
    let a = tv.insert_node(0, insert_after::LAST, "a", 0);
    let b = tv.insert_node(0, insert_after::LAST, "b", 0);
    let a1 = tv.insert_node(a, insert_after::LAST, "a1", 0);
    let a11 = tv.insert_node(a1, insert_after::LAST, "a11", 0);
    tv.recalculate_all();
    tv.add_selection(a11, true);
    e.parent.clear();
    assert!(tv.remove_node(a));
    // The subtree is gone; the selected node was deselected through
    // RemoveSelection (with its notification).
    for id in [a, a1, a11] {
        assert_eq!(tv.get_node_text(id), "");
        assert_eq!(tv.get_node_parent(id), -1);
    }
    assert_eq!(children(&tv, 0), vec![b]);
    assert_eq!(tv.get_node_children_count(0), 1);
    assert_eq!(tv.get_selection_size(), 0);
    assert_eq!(e.parent.notes(), vec![(notify::SELECTION_CHANGED, ID, 0, 0)]);
    // The rows are rebuilt only by the next recalculation (AddSelection's
    // SetNodeVisible expanded a and a1); until then the removed node's row
    // hits nothing (a dangling pointer in the original).
    assert_eq!(tv.rows(), vec![a, a1, a11, b]);
    assert_eq!(tv.get_node_at_cursor_position(6, 8), None);
    tv.recalculate_all();
    assert_eq!(tv.rows(), vec![b]);
    assert_eq!(tv.get_node_at_cursor_position(6, 8), Some(b));
    assert!(!tv.remove_node(a));
    // RemoveAllNodes = RemoveNode(0): the root stays, without children.
    let c = tv.insert_node(0, insert_after::LAST, "c", 0);
    assert!(tv.remove_all_nodes());
    assert_eq!(tv.get_node_children_count(0), 0);
    assert_eq!(tv.get_node_text(c), "");
    assert_eq!(tv.root_id(), Some(0));
    assert!(tv.get_node_expanded(0));
}

#[test]
fn node_data() {
    let e = env();
    let tv = e.tree(200, 100);
    let a = tv.insert_node(0, insert_after::LAST, "a", 42);
    assert_eq!(tv.get_node_user_data(a), 42);
    assert!(tv.set_node_user_data(a, 7));
    assert_eq!(tv.get_node_user_data(a), 7);
    assert!(!tv.set_node_user_data(999, 1));
    assert!(tv.set_node_text(a, "alpha"));
    assert_eq!(tv.get_node_text(a), "alpha");
    assert!(!tv.set_node_text(999, "x"));
    // Images: indices 0..3.
    assert!(tv.set_node_icon(a, 3, 12));
    assert_eq!(tv.get_node_icon(a, 3), 12);
    assert!(!tv.set_node_icon(a, 4, 1));
    assert_eq!(tv.get_node_icon(a, 4), -1);
    assert_eq!(tv.get_node_icon(999, 0), -1);
    // Text colours: the node starts with the defaults.
    assert_eq!(tv.get_node_text_color(a, 1), 0x00FF_FFFF);
    assert!(tv.set_node_text_color(a, 2, 0xABCDEF));
    assert_eq!(tv.get_node_text_color(a, 2), 0xABCDEF);
    assert!(!tv.set_node_text_color(a, 4, 1));
    assert_eq!(tv.get_node_text_color(a, 4), 0);
    // A taller font grows the row height (CharHeight(0, 0) asked twice).
    let tall = RecFont::new(6, 30);
    let tf: Rc<dyn FontInterface> = tall.clone();
    assert!(tv.set_node_font(a, Some(tf.clone())));
    assert_eq!(tv.get_row_height(), 30);
    assert!(Rc::ptr_eq(&tv.get_node_font(a).unwrap(), &tf));
    // Null means the default font.
    assert!(tv.set_node_font(a, None));
    let df: Rc<dyn FontInterface> = e.font.clone();
    assert!(Rc::ptr_eq(&tv.get_node_font(a).unwrap(), &df));
    assert!(!tv.set_node_font(999, None));
    // InsertNode with the taller font as default grows it too.
    let big: Rc<dyn FontInterface> = RecFont::new(6, 40);
    tv.set_default_font(Some(big));
    tv.insert_node(0, insert_after::LAST, "b", 0);
    assert_eq!(tv.get_row_height(), 40);
}

#[test]
fn node_info_round_trip() {
    let e = env();
    let tv = e.tree(200, 100);
    let a = tv.insert_node(0, insert_after::LAST, "a", 5);
    let a1 = tv.insert_node(a, insert_after::LAST, "a1", 0);
    let a2 = tv.insert_node(a, insert_after::LAST, "a2", 0);
    tv.recalculate_all();
    let info = tv.node_info(a).expect("node a");
    assert_eq!(info.text, "a");
    assert_eq!(info.user_data, 5);
    assert_eq!(info.icons, [0, 1, 2, 3]);
    assert!(!info.expanded && !info.is_root && !info.selected);
    // Whether the node is on screen.
    assert!(info.visible);
    assert_eq!(info.children, vec![a1, a2]);
    assert!(tv.node_info(999).is_none());
    // SetNodeInfo: the expanded change notifies, selected goes through
    // AddSelection(id, false), the rest is copied.
    e.parent.clear();
    let set = TVNodeInfo {
        text: "changed".into(),
        user_data: 9,
        icons: [4, 5, 6, 7],
        text_colors: [1, 2, 3, 4],
        expanded: true,
        visible: false,
        selected: true,
        ..Default::default()
    };
    assert!(tv.set_node_info(a, &set));
    assert_eq!(tv.get_node_text(a), "changed");
    assert_eq!(tv.get_node_user_data(a), 9);
    assert_eq!((0..4).map(|i| tv.get_node_icon(a, i)).collect::<Vec<_>>(), vec![4, 5, 6, 7]);
    assert_eq!((0..4).map(|i| tv.get_node_text_color(a, i)).collect::<Vec<_>>(), vec![1, 2, 3, 4]);
    assert!(tv.get_node_expanded(a) && tv.get_node_selected(a));
    assert_eq!(
        e.parent.notes(),
        vec![(notify::EXPANDED, ID, a.wrap::<u64>(), 0), (notify::SELECTION_CHANGED, ID, 0, 0)]
    );
    // The insert info form: the parent, insert-after and colours of the info.
    let mut ins = TVNodeInsertInfo { parent: a, insert_after: insert_after::FIRST, info: TVNodeInfo::default() };
    ins.info.text = "first".into();
    ins.info.expanded = true;
    let f = tv.insert_node_info(&ins);
    assert_eq!(children(&tv, a)[0], f);
    assert!(tv.get_node_expanded(f));
    assert_eq!((0..4).map(|i| tv.get_node_text_color(f, i)).collect::<Vec<_>>(), vec![0, u32::MAX, u32::MAX, 0]);
}

// ---------------------------------------------------------------------------
// Rows, expand / collapse, visibility
// ---------------------------------------------------------------------------

#[test]
fn rows_follow_expansion_and_show_root() {
    let e = env();
    let tv = e.tree(200, 100);
    let a = tv.insert_node(0, insert_after::LAST, "A", 0);
    let a1 = tv.insert_node(a, insert_after::LAST, "A1", 0);
    let a2 = tv.insert_node(a, insert_after::LAST, "A2", 0);
    let b = tv.insert_node(0, insert_after::LAST, "B", 0);
    tv.recalculate_all();
    // The hidden root's children are the top rows; collapsed nodes hide
    // their subtree.
    assert_eq!(tv.rows(), vec![a, b]);
    assert_eq!(tv.node_row(a), Some((0, true)));
    assert_eq!(tv.node_row(b), Some((1, true)));
    assert!(!tv.node_row(a1).unwrap().1);
    assert!(!tv.node_row(0).unwrap().1);
    // 2 rows of 16 fit: buffer 36 x 32 ((3+9+1)+3 + 11 + 3 + 6 wide).
    let buf = tv.offscreen_buffer().unwrap();
    assert_eq!((buf.width(), buf.height()), (36, 32));
    assert_eq!(tv.row_metrics(), (0, 1, 2, 2, 2));
    assert_eq!(tv.blit_rects(), (Rect::new(0, 0, 36, 32), Rect::new(3, 3, 39, 35)));
    e.parent.clear();
    assert!(tv.set_node_expanded(a, true));
    assert!(tv.set_node_expanded(a, true)); // unchanged
    assert_eq!(e.parent.notes(), vec![(notify::EXPANDED, ID, a.wrap::<u64>(), 0)]);
    tv.recalculate_all();
    assert_eq!(tv.rows(), vec![a, a1, a2, b]);
    assert_eq!(tv.node_row(b), Some((3, true)));
    // The deeper rows are wider: (13 * 1 + 13 + 3) + 11 + 3 + 12.
    assert_eq!(tv.offscreen_buffer().unwrap().width(), 55);
    // SHOW_ROOT: the root is row 0; its children keep depth 0.
    tv.set_tv_flag(tv_flag::SHOW_ROOT, true);
    tv.recalculate_all();
    assert_eq!(tv.rows(), vec![0, a, a1, a2, b]);
    assert_eq!(tv.node_row(0), Some((0, true)));
    assert_eq!(tv.offscreen_buffer().unwrap().width(), 55);
    // Collapsing notifies and hides again.
    e.parent.clear();
    assert!(tv.set_node_expanded(a, false));
    assert_eq!(e.parent.notes(), vec![(notify::COLLAPSED, ID, a.wrap::<u64>(), 0)]);
    tv.recalculate_all();
    assert_eq!(tv.rows(), vec![0, a, b]);
    assert!(!tv.set_node_expanded(999, true));
}

#[test]
fn visibility_and_set_node_visible() {
    let e = env();
    let tv = e.tree(200, 100);
    let a = tv.insert_node(0, insert_after::LAST, "A", 0);
    let a1 = tv.insert_node(a, insert_after::LAST, "A1", 0);
    let a11 = tv.insert_node(a1, insert_after::LAST, "A11", 0);
    assert!(tv.get_node_visible(a));
    assert!(!tv.get_node_visible(a11));
    e.parent.clear();
    // SetNodeVisible expands the collapsed ancestors (nearest first), each
    // with a notification, then recalculates.
    assert!(tv.set_node_visible(a11));
    assert_eq!(
        e.parent.notes(),
        vec![(notify::EXPANDED, ID, a1.wrap::<u64>(), 0), (notify::EXPANDED, ID, a.wrap::<u64>(), 0)]
    );
    assert_eq!(tv.rows(), vec![a, a1, a11]);
    assert!(tv.get_node_visible(a11));
    assert!(!tv.set_node_visible(999));
    assert!(!tv.get_node_visible(999));
    // The hidden root never becomes a row: false after the recalculation.
    assert!(!tv.set_node_visible(0));
    tv.set_tv_flag(tv_flag::SHOW_ROOT, true);
    assert!(tv.set_node_visible(0));
}

#[test]
fn init_with_an_empty_area_creates_a_transient_horizontal_scrollbar() {
    let e = env();
    // Added before its area is set: Init's RecalculateAll measures a 0 x 0
    // window, so the 1 x 1 buffer plus the gutters overflow it and a
    // horizontal scrollbar is created ...
    let tv = WinTreeView::new();
    let t: WinRef = tv.clone();
    let p: WinRef = e.parent.clone();
    assert!(p.child_add(&t));
    let (h, v) = tv.scrollbars();
    let h = h.expect("horizontal scrollbar");
    assert!(v.is_none());
    assert_eq!(h.get_area(), Rect::new(0, -16, 0, 0));
    assert_eq!(WinScrollbarInterface::get_min_max(scrollbar::as_scrollbar(&*h).unwrap()), (0, 7));
    // ... and removed again by the first recalculation with a real area.
    tv.set_area(0, 0, 200, 100);
    assert!(tv.state_flags().0);
    tv.recalculate_all();
    assert!(tv.scrollbars().0.is_none());
    assert!(!tv.win.children().iter().any(|c| c.get_id() == tree_view::HSCROLLBAR_ID));
}

// ---------------------------------------------------------------------------
// Scrollbars
// ---------------------------------------------------------------------------

#[test]
fn vertical_scrollbar_range_and_scrolling() {
    let e = env();
    let tv = e.tree(200, 100);
    let ids: Vec<i32> = (0..20).map(|i| tv.insert_node(0, insert_after::LAST, &format!("n{i}"), 0)).collect();
    tv.recalculate_all();
    let (h, v) = tv.scrollbars();
    assert!(h.is_none());
    let v = v.expect("vertical scrollbar");
    // CreateScrollbar(391559878, 2, 0, 0, 0) through the control manager,
    // a child of the tree view; no image: thickness 16 (SetW).
    assert_eq!(v.get_id(), tree_view::VSCROLLBAR_ID);
    assert!(v.get_parent_win().is_some_and(|p| p.win().handle() == tv.win.handle()));
    assert_eq!(tv.layout_metrics().1, 16);
    // LayoutScrollbars: SetH(window height), WinMoveTo(w - 16, 0).
    assert_eq!(v.get_area(), Rect::new(184, 0, 200, 100));
    let sb = scrollbar::as_scrollbar(&*v).unwrap();
    // UpdateScrollbarValues: 20 rows - 94 / 16 = 5 fit → 0..15; line count
    // 15, pages (5 + 20 - 1) / 5 = 4.
    assert_eq!(WinScrollbarInterface::get_min_max(sb), (0, 15));
    assert_eq!(sb.get_line_and_page_count(), (15, 4));
    // The buffer is one row taller than the window (116), the blit 94 high,
    // 178 wide at most; 5 whole rows, 6 partly.
    let buf = tv.offscreen_buffer().unwrap();
    assert_eq!(buf.height(), 116);
    assert_eq!(tv.row_metrics(), (0, 5, 20, 6, 5));
    // The wheel: a negative delta scrolls down through the scrollbar, whose
    // notification sets the first row in DoMessage.
    assert!(tv.on_mouse_wheel(0, 0, 0, -120));
    assert_eq!(WinScrollbarInterface::get_value(sb), 1);
    assert_eq!(tv.row_metrics().0, 1);
    assert_eq!(tv.row_metrics().1, 6);
    assert!(tv.on_mouse_wheel(0, 0, 0, 120));
    assert_eq!(tv.row_metrics().0, 0);
    assert!(tv.on_mouse_wheel(0, 0, 0, 120)); // at the top: nothing
    assert_eq!(WinScrollbarInterface::get_value(sb), 0);
    // SetNodeVisible scrolls a row below the page to the bottom of it.
    assert!(tv.set_node_visible(ids[12]));
    assert_eq!(WinScrollbarInterface::get_value(sb), 12 + 1 - 5);
    assert_eq!(tv.row_metrics().0, 8);
    // ... and one above to the top.
    assert!(tv.set_node_visible(ids[2]));
    assert_eq!(tv.row_metrics().0, 2);
    // A scrollbar notification for the vertical ID: first row, last row
    // clamped to the rows.
    sb.set_value(15);
    assert_eq!(tv.row_metrics().0, 15);
    assert_eq!(tv.row_metrics().1, 19);
    // At the bottom the wheel does nothing (15 + 5 >= 20).
    assert!(tv.on_mouse_wheel(0, 0, 0, -120));
    assert_eq!(WinScrollbarInterface::get_value(sb), 15);
    // RecalculateAll does not clamp the last row: 6 partly visible rows
    // from 15 end one past the rows. The partial row at the bottom is no
    // node (the original reads past the row vector there).
    tv.recalculate_all();
    assert_eq!(tv.row_metrics().1, 20);
    assert_eq!(tv.get_node_at_cursor_position(10, 3 + 4 * 16 + 2), Some(ids[19]));
    assert_eq!(tv.get_node_at_cursor_position(10, 3 + 5 * 16 + 2), None);
    // Fewer rows: the scrollbar goes (ChildDelete).
    for id in &ids[3..] {
        tv.remove_node(*id);
    }
    tv.recalculate_all();
    assert!(tv.scrollbars().1.is_none());
    assert!(!tv.win.children().iter().any(|c| c.get_id() == tree_view::VSCROLLBAR_ID));
    assert_eq!(tv.row_metrics().0, 0);
}

#[test]
fn horizontal_scrollbar_range() {
    let e = env();
    let tv = e.tree(100, 100);
    let a = tv.insert_node(0, insert_after::LAST, &"x".repeat(30), 0);
    tv.recalculate_all();
    let (h, v) = tv.scrollbars();
    assert!(v.is_none());
    let h = h.expect("horizontal scrollbar");
    assert_eq!(h.get_id(), tree_view::HSCROLLBAR_ID);
    // Buffer 16 + 11 + 3 + 180 = 210 wide; range 210 + 6 - 100.
    assert_eq!(tv.offscreen_buffer().unwrap().width(), 210);
    let sb = scrollbar::as_scrollbar(&*h).unwrap();
    assert_eq!(WinScrollbarInterface::get_min_max(sb), (0, 116));
    assert_eq!(sb.get_line_and_page_count(), (116, 116));
    // SetH(16), then SetW(window width), WinMoveTo(0, h - 16).
    assert_eq!(h.get_area(), Rect::new(0, 84, 100, 100));
    // The blit: 94 wide (window less gutters), one row high.
    assert_eq!(tv.blit_rects(), (Rect::new(0, 0, 94, 16), Rect::new(3, 3, 97, 19)));
    // The scroll position comes from the scrollbar notification, and the
    // blit source moves with it.
    sb.set_value(40);
    assert_eq!(tv.layout_metrics().2, 40);
    e.take_dc_log();
    tv.on_paint();
    assert!(e.take_dc_log().contains(&"Blt(40,0,134,16 -> 3,3,97,19)".to_string()));
    // Without the scrollbar the scroll resets.
    tv.set_node_text(a, "x");
    tv.recalculate_all();
    assert!(tv.scrollbars().0.is_none());
    assert_eq!(tv.layout_metrics().2, 0);
}

// ---------------------------------------------------------------------------
// Paint
// ---------------------------------------------------------------------------

#[test]
fn paint_sequence_matches_draw_node_and_draw_item() {
    let (e, lg) = env_logged();
    let tv = e.tree(200, 100);
    let (a, _a1, b) = two_rows(&tv);
    tv.recalculate_all();
    let buf = offscreen(&lg, &tv);
    buf.take();
    e.take_dc_log();
    e.font.take();
    assert!(tv.on_paint());
    // Paint on the window: background, then the blit of the rows.
    assert_eq!(e.take_dc_log(), vec!["SetColor(0xffffffff)", "Fill(0,0,200,100)", "Blt(0,0,36,32 -> 3,3,39,35)"]);
    let l = buf.take();
    let want: Vec<String> = [
        // Background of the buffer (BACKGROUND, Lock(0x8001)).
        "Lock(0x8001)",
        "Fill(0xffffffff,0,0,36,32,-)",
        "Unlock(0x8001)",
        // A (has a child, collapsed): the box at (1, 3) (centre offset
        // (11 - 9) / 2 = 1), DrawRectangleOutline (top, bottom, right,
        // left), the minus (4 long, inset 2) and the plus.
        "Lock(0x8008)",
        "DrawLine(1,3,9,3,0x0,1)",
        "DrawLine(1,11,9,11,0x0,1)",
        "DrawLine(9,3,9,11,0x0,1)",
        "DrawLine(1,3,1,11,0x0,1)",
        "Unlock(0x8008)",
        "Lock(0x8004)",
        "DrawLine(3,7,7,7,0x0,1)",
        "Unlock(0x8004)",
        "Lock(0x8004)",
        "DrawLine(5,5,5,9,0x0,1)",
        "Unlock(0x8004)",
        // DrawItem(A, 13, 0): image 0 centred in the column and the row.
        "Lock(0x8010)",
        "Blt(0,0,11,11 -> 13,2,24,13)",
        "Unlock(0x8010)",
        // B (a leaf, the last row): the connectors through the box area.
        "Lock(0x8004)",
        "DrawLine(5,23,10,23,0x0,1)",
        "DrawLine(5,19,5,23,0x0,1)",
        "DrawLine(10,23,13,23,0x0,1)",
        "DrawLine(5,16,5,19,0x0,1)",
        "Unlock(0x8004)",
        "Lock(0x8010)",
        "Blt(0,0,11,11 -> 13,18,24,29)",
        "Unlock(0x8010)",
    ]
    .iter()
    .map(std::string::ToString::to_string)
    .collect();
    assert_eq!(l, want);
    // The text after the image column and the icon gutter, colours 0 / 1.
    assert_eq!(
        e.font.draws(),
        vec!["DrawTextLine(30,1,\"A\",0x0,0xffffff,false)", "DrawTextLine(30,17,\"B\",0x0,0xffffff,false)"]
    );
    // The recorded rects (buffer coordinates).
    let ra = tv.node_rects(a).unwrap();
    assert_eq!(ra.expand_box, Some(Rect::new(1, 3, 10, 12)));
    assert_eq!(ra.icon, Some(Rect::new(13, 2, 24, 13)));
    assert_eq!(ra.text, Some(Rect::new(27, 0, 36, 16)));
    let rb = tv.node_rects(b).unwrap();
    assert_eq!(rb.expand_box, None);
    assert_eq!(rb.text, Some(Rect::new(27, 16, 36, 32)));
}

#[test]
fn paint_expanded_selected_and_drop_marker() {
    let (e, lg) = env_logged();
    let tv = e.tree(200, 100);
    let (a, a1, b) = two_rows(&tv);
    tv.set_node_expanded(a, true);
    tv.recalculate_all();
    tv.add_selection(b, true);
    tv.recalculate_all();
    let buf = offscreen(&lg, &tv);
    buf.take();
    e.font.take();
    assert!(tv.on_paint());
    let l = buf.take();
    // A expanded: the box without the plus, the line down to the children
    // before DrawItem, image 2 (expanded).
    let i = l.iter().position(|s| s == "DrawLine(3,7,7,7,0x0,1)").unwrap();
    assert_eq!(
        &l[i + 1..i + 6],
        &["Unlock(0x8004)", "Lock(0x8004)", "DrawLine(18,8,18,16,0x0,1)", "Unlock(0x8004)", "Lock(0x8010)"]
    );
    // A1 (depth 1, the last child): the ancestor line of A's level, then its
    // own connectors at x = 14.
    let j = l.iter().position(|s| s == "DrawLine(5,16,5,32,0x0,1)").unwrap();
    assert_eq!(&l[j - 1], "Lock(0x8004)");
    assert_eq!(
        &l[j + 2..j + 7],
        &[
            "Lock(0x8004)",
            "DrawLine(18,23,23,23,0x0,1)",
            "DrawLine(18,19,18,23,0x0,1)",
            "DrawLine(23,23,26,23,0x0,1)",
            "DrawLine(18,16,18,19,0x0,1)"
        ]
    );
    // B selected: the highlight (default colour 3) over the text rect, then
    // the text in colours 2 / 3; image 1 (selected).
    assert!(l.contains(&"FillAll(0x0,27,32,36,48)".to_string()), "{l:?}");
    assert!(l.contains(&"Blt(0,0,11,11 -> 13,34,24,45)".to_string()));
    assert_eq!(e.font.draws()[2], "DrawTextLine(30,33,\"B\",0xffffff,0x0,false)");
    let _ = a1;
    // NotifyDrag over the upper half of B's row: B stays the selection, the
    // marker is set; the selected row is drawn with the mean of default
    // colour 1 and the highlight, plus a full-width highlight bar on its top
    // quarter.
    tv.set_highlight_color(0x0000_2040);
    tv.notify_drag(&[], 10, 3 + 32 - 4 + 2, false);
    assert!(tv.state_flags().4);
    assert_eq!(tv.get_selection(), b);
    tv.recalculate_all();
    buf.take();
    tv.on_paint();
    let l = buf.take();
    // (0xFF + 0x00) / 2, (0xFF + 0x20) / 2, (0xFF + 0x40) / 2.
    let k = l.iter().position(|s| s == "FillAll(0x7f8f9f,27,32,36,48)").expect("blend fill");
    // (48 + 3 * 32 + 2) >> 2 = 36; left/right from GetBufferArea.
    assert_eq!(&l[k + 1], "FillAll(0x2040,0,32,55,36)");
}

// ---------------------------------------------------------------------------
// Mouse
// ---------------------------------------------------------------------------

#[test]
fn hit_testing_box_text_icon_and_row() {
    let e = env();
    let tv = e.tree(200, 100);
    let (a, a1, b) = two_rows(&tv);
    tv.on_paint();
    // Window x = buffer x + gutter 3 (+ scroll), y = buffer y + 3.
    assert_eq!(tv.get_node_at_cursor_position(6, 8), Some(a));
    assert_eq!(tv.get_node_at_cursor_position(6, 3 + 16), Some(b));
    // Outside the blit rect (0..36 x 0..32, inclusive), or past the rows.
    assert_eq!(tv.get_node_at_cursor_position(2, 8), None);
    assert_eq!(tv.get_node_at_cursor_position(40, 8), None);
    assert_eq!(tv.get_node_at_cursor_position(10, 36), None);
    e.parent.clear();
    // The box: toggle (expand) and the clicked notification.
    assert!(e.mouse(msg::MOUSE_DOWN_L, 1 + 3 + 2, 3 + 3 + 2, key_flags::LBUTTON));
    assert!(tv.get_node_expanded(a));
    assert_eq!(tree_view::last_area_clicked(), Rect::new(1, 3, 10, 12));
    assert_eq!(
        e.parent.notes(),
        vec![(notify::EXPANDED, ID, a.wrap::<u64>(), 0), (notify::CLICKED, a.wrap::<u64>(), 0, 0)]
    );
    tv.on_paint();
    // The text of A1 (row 1): select (exclusive), then clicked.
    e.parent.clear();
    e.now.set(e.now.get() + 2000);
    let ta1 = tv.node_rects(a1).unwrap().text.unwrap();
    assert!(e.mouse(msg::MOUSE_DOWN_L, ta1.left + 3 + 1, ta1.top + 3 + 4, key_flags::LBUTTON));
    assert_eq!(tv.get_selection(), a1);
    assert_eq!(
        e.parent.notes(),
        vec![(notify::SELECTION_CHANGED, ID, 0, 0), (notify::CLICKED, a1.wrap::<u64>(), 0, 0)]
    );
    // Between the box and the image of B: only clicked.
    e.parent.clear();
    e.now.set(e.now.get() + 2000);
    assert!(e.mouse(msg::MOUSE_DOWN_L, 11 + 3, 32 + 3 + 8, key_flags::LBUTTON));
    assert_eq!(e.parent.notes(), vec![(notify::CLICKED, b.wrap::<u64>(), 0, 0)]);
    assert_eq!(tv.get_selection(), a1);
    // The image of B: select it.
    e.parent.clear();
    e.now.set(e.now.get() + 2000);
    let ib = tv.node_rects(b).unwrap().icon.unwrap();
    assert!(e.mouse(msg::MOUSE_DOWN_L, ib.left + 3, ib.top + 3, key_flags::LBUTTON));
    assert_eq!(tv.get_selection(), b);
    // Below the rows: not handled, nothing sent.
    e.parent.clear();
    assert!(!tv.on_mouse_down_l(10, 90, key_flags::LBUTTON));
    assert!(e.parent.notes().is_empty());
}

#[test]
fn double_click_activates_and_toggles() {
    let e = env();
    let tv = e.tree(200, 100);
    let (a, _a1, b) = two_rows(&tv);
    tv.on_paint();
    let ta = tv.node_rects(a).unwrap().text.unwrap();
    let (x, y) = (ta.left + 4, ta.top + 6);
    e.parent.clear();
    assert!(e.mouse(msg::MOUSE_DOWN_L, x, y, key_flags::LBUTTON));
    e.now.set(e.now.get() + 100);
    // Second press on the same node and part within 750 ms: activated, and
    // A (it has a box) toggles instead of being selected again.
    assert!(e.mouse(msg::MOUSE_DOWN_L, x, y, key_flags::LBUTTON));
    assert_eq!(
        e.parent.notes(),
        vec![
            (notify::SELECTION_CHANGED, ID, 0, 0),
            (notify::CLICKED, a.wrap::<u64>(), 0, 0),
            (notify::ACTIVATED, ID, a.wrap::<u64>(), 0),
            (notify::EXPANDED, ID, a.wrap::<u64>(), 0),
            (notify::CLICKED, a.wrap::<u64>(), 0, 0),
        ]
    );
    tv.on_paint();
    // A leaf (B, now row 2): activated, then selected.
    let tb = tv.node_rects(b).unwrap().text.unwrap();
    let (x, y) = (tb.left + 4, tb.top + 6);
    e.now.set(e.now.get() + 2000);
    e.parent.clear();
    e.mouse(msg::MOUSE_DOWN_L, x, y, key_flags::LBUTTON);
    e.now.set(e.now.get() + 749);
    e.mouse(msg::MOUSE_DOWN_L, x, y, key_flags::LBUTTON);
    assert_eq!(
        e.parent.notes(),
        vec![
            (notify::SELECTION_CHANGED, ID, 0, 0),
            (notify::CLICKED, b.wrap::<u64>(), 0, 0),
            (notify::ACTIVATED, ID, b.wrap::<u64>(), 0),
            (notify::CLICKED, b.wrap::<u64>(), 0, 0),
        ]
    );
    // Too slow (750 ms is not below the limit): a single click.
    e.parent.clear();
    e.now.set(e.now.get() + 750);
    e.mouse(msg::MOUSE_DOWN_L, x, y, key_flags::LBUTTON);
    assert_eq!(e.parent.notes(), vec![(notify::CLICKED, b.wrap::<u64>(), 0, 0)]);
}

#[test]
fn ctrl_click_multi_select_and_right_click() {
    let e = env();
    let tv = e.tree(200, 100);
    let (a, _a1, b) = two_rows(&tv);
    tv.set_tv_flag(tv_flag::MULTI_SELECT, true);
    tv.on_paint();
    let ta = tv.node_rects(a).unwrap().text.unwrap();
    let tb = tv.node_rects(b).unwrap().text.unwrap();
    e.mouse(msg::MOUSE_DOWN_L, ta.left + 4, ta.top + 6, key_flags::LBUTTON);
    // Ctrl held (the keyboard table answers IsKeyDownNow without a
    // platform key state).
    e.wm.keyboard().process_key_down(vk::CONTROL);
    e.now.set(e.now.get() + 2000);
    e.mouse(msg::MOUSE_DOWN_L, tb.left + 4, tb.top + 6, key_flags::LBUTTON);
    assert_eq!(tv.selection_ids(), vec![a, b]);
    let mut sel = vec![99];
    assert!(tv.get_selection_into(&mut sel));
    assert_eq!(sel, vec![a, b]);
    assert_eq!(tv.get_selection(), a);
    // Ctrl+click on a selected node removes it.
    e.now.set(e.now.get() + 2000);
    e.mouse(msg::MOUSE_DOWN_L, ta.left + 4, ta.top + 6, key_flags::LBUTTON);
    assert_eq!(tv.selection_ids(), vec![b]);
    // Without MULTI_SELECT ctrl does not matter.
    tv.set_tv_flag(tv_flag::MULTI_SELECT, false);
    e.now.set(e.now.get() + 2000);
    e.mouse(msg::MOUSE_DOWN_L, ta.left + 4, ta.top + 6, key_flags::LBUTTON);
    assert_eq!(tv.selection_ids(), vec![a]);
    e.wm.keyboard().process_key_up(vk::CONTROL);
    // Right click on B's text: exclusive selection, right-click and
    // clicked notifications with the node in p1.
    e.parent.clear();
    assert!(e.mouse(msg::MOUSE_DOWN_R, tb.left + 4, tb.top + 6, key_flags::RBUTTON));
    assert_eq!(tv.selection_ids(), vec![b]);
    assert_eq!(
        e.parent.notes(),
        vec![
            (notify::SELECTION_CHANGED, ID, 0, 0),
            (notify::RIGHT_CLICK, b.wrap::<u64>(), 0, 0),
            (notify::CLICKED, b.wrap::<u64>(), 0, 0)
        ]
    );
    // Right click on the row outside image and text: handled, nothing sent.
    e.parent.clear();
    assert!(tv.on_mouse_down_r(14, 3 + 16 + 8, 0));
    assert!(e.parent.notes().is_empty());
    assert!(!tv.on_mouse_down_r(14, 90, 0));
}

// ---------------------------------------------------------------------------
// Keyboard
// ---------------------------------------------------------------------------

#[test]
fn keyboard_navigation() {
    let e = env();
    let tv = e.tree(200, 100);
    let a = tv.insert_node(0, insert_after::LAST, "A", 0);
    let a1 = tv.insert_node(a, insert_after::LAST, "A1", 0);
    let a2 = tv.insert_node(a, insert_after::LAST, "A2", 0);
    let b = tv.insert_node(0, insert_after::LAST, "B", 0);
    tv.set_node_expanded(a, true);
    tv.on_paint();
    let w: WinRef = tv.clone();
    e.wm.set_focus(Some(&w));
    // No selection: rows count from 0.
    assert!(e.key(vk::DOWN));
    assert_eq!(tv.get_selection(), a1);
    e.key(vk::DOWN);
    assert_eq!(tv.get_selection(), a2);
    e.key(vk::END);
    assert_eq!(tv.get_selection(), b);
    e.key(vk::HOME);
    assert_eq!(tv.get_selection(), a);
    e.key(vk::UP); // clamped at 0
    assert_eq!(tv.get_selection(), a);
    e.key(vk::NEXT); // + rows per page, clamped to the last row
    assert_eq!(tv.get_selection(), b);
    e.key(vk::PRIOR);
    assert_eq!(tv.get_selection(), a);
    // Right on an expanded node goes down; Left on a collapsed one goes to
    // its parent; Left on an expanded one collapses it.
    e.key(vk::RIGHT);
    assert_eq!(tv.get_selection(), a1);
    e.key(vk::LEFT);
    assert_eq!(tv.get_selection(), a);
    e.parent.clear();
    e.key(vk::LEFT);
    assert!(!tv.get_node_expanded(a));
    assert_eq!(tv.get_selection(), a);
    assert_eq!(e.parent.notes(), vec![(notify::COLLAPSED, ID, a.wrap::<u64>(), 0)]);
    tv.on_paint();
    e.parent.clear();
    e.key(vk::RIGHT); // collapsed: expand, stay
    assert!(tv.get_node_expanded(a));
    assert_eq!(tv.get_selection(), a);
    assert_eq!(e.parent.notes(), vec![(notify::EXPANDED, ID, a.wrap::<u64>(), 0)]);
    tv.on_paint();
    // Enter: activated for the selected node, and A (a box) toggles.
    e.parent.clear();
    e.key(vk::RETURN);
    assert_eq!(
        e.parent.notes(),
        vec![(notify::ACTIVATED, ID, a.wrap::<u64>(), 0), (notify::COLLAPSED, ID, a.wrap::<u64>(), 0)]
    );
    // Escape clears.
    e.parent.clear();
    e.key(vk::ESCAPE);
    assert_eq!(tv.get_selection_size(), 0);
    assert_eq!(e.parent.notes(), vec![(notify::SELECTION_CHANGED, ID, 0, 0)]);
    // Other keys: handled, nothing happens.
    assert!(tv.on_key_down(65, 0));
    assert!(!tv.on_key_up(65, 0));
}

#[test]
fn collapse_prunes_the_selection_on_paint() {
    let e = env();
    let tv = e.tree(200, 100);
    let (a, a1, _b) = two_rows(&tv);
    tv.set_node_expanded(a, true);
    tv.on_paint();
    tv.add_selection(a1, true);
    tv.on_paint();
    // Collapsing A by its box deselects the subtree's flag only; Paint
    // prunes the vector (UpdateSelectionList) and notifies.
    e.parent.clear();
    e.now.set(e.now.get() + 5000);
    e.mouse(msg::MOUSE_DOWN_L, 6, 8, key_flags::LBUTTON);
    assert!(!tv.get_node_selected(a1));
    assert_eq!(tv.selection_ids(), vec![a1]);
    assert!(tv.state_flags().1);
    e.parent.clear();
    tv.on_paint();
    assert_eq!(tv.selection_ids(), Vec::<i32>::new());
    assert_eq!(e.parent.notes(), vec![(notify::SELECTION_CHANGED, ID, 0, 0)]);
}

// ---------------------------------------------------------------------------
// Drag and drop
// ---------------------------------------------------------------------------

fn three_leaves(e: &Env) -> (Rc<WinTreeView>, i32, i32, i32) {
    let tv = e.tree(200, 100);
    let a = tv.insert_node(0, insert_after::LAST, "A", 0);
    let b = tv.insert_node(0, insert_after::LAST, "B", 0);
    let c = tv.insert_node(0, insert_after::LAST, "C", 0);
    tv.on_paint();
    tv.add_selection(a, true);
    tv.on_paint();
    (tv, a, b, c)
}

#[test]
fn drag_needs_button_selection_and_consent() {
    let e = env();
    let (tv, a, _b, _c) = three_leaves(&e);
    e.parent.clear();
    // No left button, or over the selected row: nothing.
    assert!(tv.on_mouse_move(20, 27, 0));
    assert!(tv.on_mouse_move(20, 8, key_flags::LBUTTON));
    assert!(e.parent.log.borrow().is_empty());
    // The target is asked: {0x1AF5A140, GetID(), &allow}; refused.
    assert!(tv.on_mouse_move(20, 27, key_flags::LBUTTON));
    assert_eq!(e.parent.log.borrow().clone(), vec![(notify::BEGIN_DRAG, ID, 0, 0)]);
    assert_eq!(tv.get_selection(), a);
    // allow set but DoMessage false: still nothing.
    e.parent.clear();
    e.parent.allow_drag.set(true);
    tv.on_mouse_move(20, 27, key_flags::LBUTTON);
    assert_eq!(e.parent.log.borrow().len(), 1);
    assert_eq!(tv.get_selection(), a);
    // No selection: not even asked.
    tv.clear_selection();
    e.parent.clear();
    tv.on_mouse_move(20, 27, key_flags::LBUTTON);
    assert!(e.parent.log.borrow().is_empty());
}

/// Runs a drag of A from B's row to (20, `drop_y`) through a real modal
/// loop on a test canvas.
fn run_drag(drop_y: i32) -> (Env, Rc<LogGS>, Rc<WinTreeView>, i32, i32, i32) {
    let (e, lg) = env_logged();
    let (tv, a, b, c) = three_leaves(&e);
    let (canvas, _sender) = WinEventQueue::new();
    e.wm.set_canvas(Some(canvas.clone()));
    e.parent.allow_drag.set(true);
    e.parent.handle_drag.set(true);
    canvas.push(CanvasEvent::Mouse {
        kind: msg::MOUSE_MOVE,
        x: 20,
        y: drop_y,
        key_flags: key_flags::LBUTTON,
        wheel: 0,
    });
    canvas.push(CanvasEvent::Mouse { kind: msg::MOUSE_UP_L, x: 20, y: drop_y, key_flags: 0, wheel: 0 });
    e.parent.clear();
    e.mouse(msg::MOUSE_MOVE, 20, 27, key_flags::LBUTTON);
    (e, lg, tv, a, b, c)
}

#[test]
fn drag_drop_below_middle_makes_a_child() {
    // C is row 2 (buffer y 32..48): y 41 + 16 / 4 - 3 = 42, 10 into the row,
    // the lower half.
    let (e, lg, tv, a, _b, c) = run_drag(41);
    assert_eq!(
        e.parent.notes(),
        vec![
            (notify::BEGIN_DRAG, ID, 0, 0),
            // The selection is cleared before the drag window runs...
            (notify::SELECTION_CHANGED, ID, 0, 0),
            // ... NotifyDrag selects the target ...
            (notify::SELECTION_CHANGED, ID, 0, 0),
            // ... then the dragged nodes are selected again and the drop
            // gives (target, -2).
            (notify::SELECTION_CHANGED, ID, 0, 0),
            (notify::SELECTION_CHANGED, ID, 0, 0),
            (notify::DROP, ID, c.wrap::<u64>(), u64::from((-2i32).cast_unsigned())),
        ]
    );
    assert_eq!(tv.selection_ids(), vec![a]);
    assert!(!tv.state_flags().4);
    // The drag image: a buffer one row high per dragged node, as wide as
    // the rows' rects reach (left from 0), filled with -1, each row drawn
    // with DrawItem at (0, row * height) (no longer selected); shut down at
    // the end.
    let drag_buf = lg.made.borrow().last().cloned().unwrap();
    let l = drag_buf.take();
    assert_eq!(
        l,
        vec![
            "Init(36,16,1)",
            "Lock(0x8001)",
            "FillAll(0xffffffff,-)",
            "Unlock(0x8001)",
            "Lock(0x8010)",
            "Blt(0,0,11,11 -> 0,2,11,13)",
            "Unlock(0x8010)",
            "Shutdown"
        ]
    );
    // DrawItem into another buffer records the image rect (in that buffer)
    // but not the text rect.
    let ra = tv.node_rects(a).unwrap();
    assert_eq!(ra.icon, Some(Rect::new(0, 2, 11, 13)));
    assert_eq!(ra.text, Some(Rect::new(27, 0, 36, 16)));
    // The drag window was removed from the main window and the capture
    // released.
    assert!(e.wm.get_capture().is_none());
    assert_eq!(e.wm.get_main_window().unwrap().win().children().len(), 1);
}

#[test]
fn drag_drop_above_middle_goes_after_the_previous_sibling() {
    // y 33 + 4 - 3 = 34: 2 into C's row, the upper half.
    let (e, _lg, _tv, _a, b, _c) = run_drag(33);
    let notes = e.parent.notes();
    assert_eq!(notes.last().unwrap(), &(notify::DROP, ID, 0, b.wrap::<u64>()));
}

#[test]
fn drag_onto_itself_clears_the_target() {
    // Over A itself (row 0): the dragged node is the target's ancestor-or-
    // self, so the selection stays empty and no drop is sent.
    let (e, _lg, tv, a, _b, _c) = run_drag(5);
    assert!(!e.parent.notes().iter().any(|n| n.0 == notify::DROP));
    // ClearSelection with an empty selection sends nothing; the last
    // notifications are the drag start's clear.
    assert_eq!(tv.selection_ids(), Vec::<i32>::new());
    let _ = a;
}

#[test]
fn drag_window_paint_and_end() {
    let e = env();
    let tv = e.tree(200, 100);
    let (canvas, _sender) = WinEventQueue::new();
    e.wm.set_canvas(Some(canvas.clone()));
    let img: Rc<dyn BufferInterface> = MemBuffer::new(20, 10);
    e.wm.process_mouse_message(&mut Message::mouse(msg::MOUSE_MOVE, 50, 60, 0, 0));
    let drag = WinTreeViewDrag::new(Rc::downgrade(&tv), Rc::new(vec![]), Some(img));
    let dw: WinRef = drag.clone();
    let main = e.wm.get_main_window().unwrap();
    // Init: at the cursor, the buffer's size, capturing.
    assert!(main.child_add(&dw));
    assert_eq!(drag.get_area(), Rect::new(50, 60, 70, 70));
    assert!(e.wm.get_capture().is_some_and(|c| c.win().handle() == drag.win.handle()));
    e.take_dc_log();
    assert!(drag.on_paint());
    let a = drag.win.area_to_draw_to();
    assert_eq!(
        e.take_dc_log(),
        vec![
            format!("Clip({},{},{},{})", a.left, a.top, a.right, a.bottom),
            format!("Blt(0,0,20,10 -> {},{},{},{})", a.left, a.top, a.left + 20, a.top + 10)
        ]
    );
    // Mouse up: WinMsgPost(15, this, 0), the EndModal private event.
    assert!(drag.on_mouse_up_l(0, 0, 0));
    assert_eq!(canvas.pop(), Some(CanvasEvent::Private { code: 1792, data1: drag.win.handle(), data2: 0 }));
    // Shutdown releases the capture.
    drag.shutdown();
    assert!(e.wm.get_capture().is_none());
}

// ---------------------------------------------------------------------------
// InterpretProperties
// ---------------------------------------------------------------------------

fn sp(id: u32, v: VariantValue) -> ScriptParam {
    (id, Some(v))
}

fn s(id: u32, t: &str) -> ScriptParam {
    sp(id, VariantValue::String(t.to_string()))
}

fn u(id: u32, v: u32) -> ScriptParam {
    sp(id, VariantValue::Uint32(v))
}

#[test]
fn interpret_properties_pre_pass() {
    let e = env();
    let tv = e.tree(200, 100);
    let w: WinRef = tv.clone();
    let p = vec![
        u(props::SHOW_ROOT, 1),
        u(props::ICONS, 0),
        u(props::MULTI_SELECT, 5),
        u(props::ICON_GUTTER, 6),
        u(props::ROW_HEIGHT, 20),
        u(props::BOX_SIZE, 7),
        s(props::BACKGROUND_COLOR, "(10,20,30)"),
        s(props::HIGHLIGHT_COLOR, "(1,2,3)"),
        // Not read in the pre pass.
        s(props::ROOT_TEXT, "ignored"),
    ];
    assert!(script_props::interpret(tree_view::IID_IGZWINTREEVIEW, &w, &p, true));
    assert!(tv.get_tv_flag(tv_flag::SHOW_ROOT));
    assert!(!tv.get_tv_flag(tv_flag::ICONS));
    assert!(tv.get_tv_flag(tv_flag::LINES));
    assert!(tv.get_tv_flag(tv_flag::MULTI_SELECT));
    assert_eq!(tv.get_icon_gutter(), 6);
    assert_eq!(tv.get_row_height(), 20);
    assert_eq!(tv.get_min_max_box_size(), 7);
    assert_eq!(tv.get_background_color(), 0x000A_141E);
    assert_eq!(tv.get_highlight_color(), 0x0001_0203);
    assert_eq!(tv.get_node_text(0), "");
    // A window without the interface: nothing.
    let plain: WinRef = win::new_gzwin();
    tree_view::interpret_properties(&plain, &p, true);
}

fn map_of(w: &WinRef, param_id: u32) -> ScriptMap {
    (*tree_view::script_map_of(&**w, param_id).expect("map param")).clone()
}

#[test]
fn interpret_properties_post_pass_images_root_and_nodes() {
    let e = env();
    let wcm = services::wcm().unwrap();
    let node_font: Rc<dyn FontInterface> = RecFont::new(6, 12);
    wcm.set_font_mapping(77, Some("tvfont"));
    wcm.set_system_font(77, Some(node_font.clone()));
    let loaded = Rc::new(RefCell::new(Vec::new()));
    let ld = loaded.clone();
    script_props::set_buffer_loader(Some(Rc::new(move |t, g, i| {
        ld.borrow_mut().push((t, g, i));
        let b: Rc<dyn BufferInterface> = MemBuffer::new(8, 6);
        Some(b)
    })));
    let tv = e.tree(200, 100);
    let w: WinRef = tv.clone();
    let p = vec![
        s(props::IMAGE, "folder:{a,1}:(0,0,0,0)"),
        s(props::IMAGE, "doc:{0xa,2}:(1,1,5,4)"),
        // One conversion only: no buffer, but the key map gets it.
        s(props::IMAGE, "bad:{zz}:(0,0,0,0)"),
        s(props::ROOT_TEXT, "Top"),
        s(props::ROOT_IMAGE, "folder"),
        s(props::ROOT_IMAGE + 1, "unknown"),
        s(props::ROOT_COLOR, "(255,0,0)"),
        u(props::ROOT_FONT, 77),
        u(props::ROOT_EXPANDED, 1),
        u(props::ROOT_SELECTED, 1),
        s(props::NODE, "n1:One:Root:last:folder:doc:x:y:(1,2,3):(4,5,6):(7,8,9):(10,11,12):tvfont:yes:no"),
        s(props::NODE, "n2:Two:n1:first:::::(0,0,0):(0,0,0):(0,0,0):(0,0,0)::no:yes"),
        s(props::NODE, "n3:Three:Root:sorted:::::::::::no:no"),
        // An unknown insert-after token keeps the previous node's value
        // (here "sorted").
        s(props::NODE, "n4:Four:n1:bogus:::::::::::no:no"),
        // A parent that never appears: not inserted.
        s(props::NODE, "n5:Five:nobody:last:::::::::::no:no"),
    ];
    tree_view::interpret_properties(&w, &p, false);
    assert_eq!(loaded.borrow().clone(), vec![(script_props::TYPE_PNG, 0xA, 1), (script_props::TYPE_PNG, 0xA, 2)]);
    // Images after the four built-in ones; the zero rect is the buffer's.
    assert_eq!(tv.get_image(4).unwrap().1, Rect::new(0, 0, 8, 6));
    assert_eq!(tv.get_image(5).unwrap().1, Rect::new(1, 1, 5, 4));
    assert_eq!(tv.image_count(), 6);
    let mut want = std::collections::BTreeMap::new();
    want.insert("doc".to_string(), 5);
    want.insert("folder".to_string(), 4);
    assert_eq!(map_of(&w, params::IMAGE_NAME_TO_INDEX), ScriptMap::ImageNameToIndex(want));
    let ScriptMap::ImageNameToKey(keys) = map_of(&w, params::IMAGE_NAME_TO_KEY) else { panic!() };
    assert_eq!(keys.get("bad"), Some(&(0, 0)));
    assert_eq!(keys.get("doc"), Some(&(0xA, 2)));
    let ScriptMap::ImageIndexToName(names) = map_of(&w, params::IMAGE_INDEX_TO_NAME) else { panic!() };
    assert_eq!(names.get(&4).map(String::as_str), Some("folder"));
    // The root.
    assert_eq!(tv.get_node_text(0), "Top");
    assert_eq!(tv.get_node_icon(0, 0), 4);
    assert_eq!(tv.get_node_icon(0, 1), 1);
    assert_eq!(tv.get_node_text_color(0, 0), 0x00FF_0000);
    assert!(Rc::ptr_eq(&tv.get_node_font(0).unwrap(), &node_font));
    let font_param = w.get_param(script_props::PARAM_GZWIN_FONT).unwrap();
    assert!(matches!(&*font_param.borrow(), VariantValue::Uint32(77)));
    assert!(tv.get_node_expanded(0));
    // SetLineProperties(GS native black, 1).
    assert_eq!(tv.get_line_properties(), (0, 1));
    // The nodes, depth first from "Root": n1 (1), n2 (2), n4 (3, sorted
    // before "Two"), n3 (4, sorted after "One").
    let ScriptMap::NodeNameToId(name_to_id) = map_of(&w, params::NODE_NAME_TO_ID) else { panic!() };
    assert_eq!(name_to_id.get("n1"), Some(&1));
    assert_eq!(name_to_id.get("n2"), Some(&2));
    assert_eq!(name_to_id.get("n4"), Some(&3));
    assert_eq!(name_to_id.get("n3"), Some(&4));
    assert_eq!(name_to_id.get("n5"), None);
    assert_eq!(children(&tv, 0), vec![1, 4]);
    assert_eq!(children(&tv, 1), vec![3, 2]);
    assert_eq!(tv.get_node_text(1), "One");
    assert_eq!(tv.get_node_insert_after(1), insert_after::LAST);
    assert_eq!(tv.get_node_insert_after(2), insert_after::FIRST);
    assert_eq!(tv.get_node_insert_after(3), insert_after::SORT);
    // n1: images by name (unknown names keep the index), colours, font.
    assert_eq!((0..4).map(|i| tv.get_node_icon(1, i)).collect::<Vec<_>>(), vec![4, 5, 2, 3]);
    assert_eq!(
        (0..4).map(|i| tv.get_node_text_color(1, i)).collect::<Vec<_>>(),
        vec![0x010203, 0x040506, 0x070809, 0x0A0B0C]
    );
    assert!(Rc::ptr_eq(&tv.get_node_font(1).unwrap(), &node_font));
    assert!(tv.get_node_expanded(1));
    // n2 selected with AddSelection(id, false) (no multi-select: the root's
    // selection goes).
    assert_eq!(tv.selection_ids(), vec![2]);
    // An empty font name maps to ID 0: the default font.
    let df: Rc<dyn FontInterface> = e.font.clone();
    assert!(Rc::ptr_eq(&tv.get_node_font(2).unwrap(), &df));
    let ScriptMap::NodeNameToFont(fonts) = map_of(&w, params::NODE_NAME_TO_FONT) else { panic!() };
    assert_eq!(fonts.get("n1"), Some(&77));
    assert_eq!(fonts.get("n2"), Some(&0));
    let ScriptMap::NodeIdToName(by_id) = map_of(&w, params::NODE_ID_TO_NAME) else { panic!() };
    assert_eq!(by_id.get(&3).map(String::as_str), Some("n4"));
}
