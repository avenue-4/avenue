//! Tests the bitmap window: defaults, source area clipping, paint call sequences, the hit test (including transparency from the private buffer), message forwarding and notifications, script properties, and use as a base class.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::controls::bmp::{self, WinBMP, WinBMPInterface, as_bmp, bmp_flag};
use av_win::draw::BufferInterface;
use av_win::flags::*;
use av_win::ids;
use av_win::message::{Message, msg};
use av_win::mgr::WindowManager;
use av_win::script_props::{self, ResKey, ScriptParam, ScriptResources};
use av_win::testing::{self, MemBuffer, SoftDrawContext, TestGraphicSystem};
use av_win::win::{WinInterface, WinRef, Window, finish_new};
use framework::VariantValue;
use framework::math::Rect;

struct Rec {
    win: Window,
    log: RefCell<Vec<Message>>,
}

impl Rec {
    fn new() -> Rc<Rec> {
        finish_new(Rec { win: Window::new(), log: RefCell::new(Vec::new()) })
    }
    fn take(&self) -> Vec<(u32, u64, u64, u64)> {
        std::mem::take(&mut *self.log.borrow_mut()).into_iter().map(|m| (m.msg_type, m.p1, m.p2, m.p3)).collect()
    }
}

impl WinInterface for Rec {
    av_win::impl_win_plumbing!(win);
    fn do_message(&self, m: &mut Message) -> bool {
        self.log.borrow_mut().push(m.clone());
        av_win::win::base::do_message(self, m)
    }
}

struct Env {
    wm: Rc<WindowManager>,
    gs: Rc<TestGraphicSystem>,
    parent: Rc<Rec>,
}

fn env() -> Env {
    script_props::set_script_resources(None);
    let (wm, gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let parent = Rec::new();
    let p: WinRef = parent.clone();
    assert!(main.child_add(&p));
    parent.set_area(100, 100, 400, 300);
    Env { wm, gs, parent }
}

fn add(e: &Env, b: &Rc<WinBMP>) {
    let w: WinRef = b.clone();
    let p: WinRef = e.parent.clone();
    assert!(p.child_add(&w));
}

fn img(w: u32, h: u32) -> Rc<dyn BufferInterface> {
    MemBuffer::new(w, h)
}

fn dc(gs: &TestGraphicSystem) -> Rc<SoftDrawContext> {
    gs.screen.soft_context()
}

fn log(dc: &SoftDrawContext) -> Vec<String> {
    dc.take_log()
}

#[test]
fn constants_and_defaults() {
    let _e = env();
    // The bitmap interface ID is `0xC12C_EA13`.
    assert_eq!(bmp::IID_IGZWINBMP, 0xC12C_EA13);
    assert_eq!(bmp::CLSID_GZWINBMP, (-2097256252i32).cast_unsigned());
    // Mouse move, left-button down and left-button up notifications.
    assert_eq!(bmp::notify::MOUSE_MOVE, 0xC891_55E3);
    assert_eq!(bmp::notify::MOUSE_DOWN_L, 0x6891_5615);
    assert_eq!(bmp::notify::MOUSE_UP_L, 0x2891_6985);
    // Defaults: window flags `0x12`, alpha `0x3F000000`, and an area of 0.
    let b = WinBMP::new();
    assert_eq!(b.flags_raw(), 0x12);
    assert_eq!(b.get_alpha_blending(), (false, 0.5));
    assert_eq!(b.get_image_area(), Rect::new(0, 0, 0, 0));
    assert!(b.get_bmp(0).is_none());
    assert!(b.query_interface(bmp::IID_IGZWINBMP));
    assert!(b.query_interface(ids::IID_IGZWIN));
    assert!(!b.query_interface(ids::IID_IGZWINFLATRECT));
    let w = av_win::com::create_window(bmp::CLSID_GZWINBMP).expect("factory");
    assert!(as_bmp(w.as_win()).is_some());
}

#[test]
fn source_area_follows_the_window_and_is_clipped() {
    let e = env();
    let b = WinBMP::new();
    b.set_bmp(Some(img(50, 40)));
    b.set_area(0, 0, 30, 60);
    add(&e, &b);
    // Init: SetSourceBufferAreaFromWindowArea({0, 0, GetW(), GetH()}), clipped.
    assert_eq!(b.get_image_area(), Rect::new(0, 0, 30, 40));
    // SetBMP: from GetArea().
    b.set_area(5, 5, 45, 25);
    b.set_bmp(Some(img(20, 20)));
    assert_eq!(b.get_image_area(), Rect::new(0, 0, 20, 20));
    // SetImageArea: negative left/top → 0, right/bottom clipped.
    b.set_image_area(&Rect::new(-5, -6, 100, 100));
    assert_eq!(b.get_image_area(), Rect::new(0, 0, 20, 20));
    b.set_image_area(&Rect::new(2, 3, 10, 12));
    assert_eq!(b.get_image_area(), Rect::new(2, 3, 10, 12));
    // Without an image the rect is stored as is.
    let lone = WinBMP::new();
    lone.set_image_area(&Rect::new(-1, -2, 300, 400));
    assert_eq!(lone.get_image_area(), Rect::new(-1, -2, 300, 400));
    // Alpha is only stored.
    b.set_alpha_blending(true, 0.25);
    assert_eq!(b.get_alpha_blending(), (true, 0.25));
}

#[test]
fn paint_sequences() {
    let e = env();
    let d = dc(&e.gs);
    let b = WinBMP::new();
    add(&e, &b);
    b.set_area(10, 10, 30, 20);
    // No image, NO_FILL: nothing.
    log(&d);
    b.on_paint();
    assert!(log(&d).is_empty());
    // Fill (GetFillColorRGB, area to draw to) without NO_FILL.
    b.set_win_bmp_flag(bmp_flag::NO_FILL, false);
    b.set_fill_color_rgb(0x00AB_CDEF);
    b.on_paint();
    assert_eq!(log(&d), vec!["SetColor(0xabcdef)", "Fill(0,0,20,10)"]);
    b.set_win_bmp_flag(bmp_flag::NO_FILL, true);
    // Image with USE_IMAGE_AREA (ctor default): src = image area.
    b.set_bmp(Some(img(20, 10)));
    b.on_paint();
    assert_eq!(log(&d), vec!["Blt(0,0,20,10 -> 0,0,20,10)"]);
    b.set_image_area(&Rect::new(5, 2, 15, 8));
    b.on_paint();
    assert_eq!(log(&d), vec!["Blt(5,2,15,8 -> 0,0,10,6)"]);
    // OFFSET_BY_IMAGE_AREA: the destination is offset by the area too.
    b.set_win_bmp_flag(bmp_flag::OFFSET_BY_IMAGE_AREA, true);
    b.on_paint();
    assert_eq!(log(&d), vec!["Blt(5,2,15,8 -> 5,2,15,8)"]);
    // Neither flag: the whole image (GetBufferArea).
    b.set_win_bmp_flag(bmp_flag::OFFSET_BY_IMAGE_AREA, false);
    b.set_win_bmp_flag(bmp_flag::USE_IMAGE_AREA, false);
    b.on_paint();
    assert_eq!(log(&d), vec!["Blt(0,0,20,10 -> 0,0,20,10)"]);
    // EDGE_BLT: right and bottom divided by 3, DrawBltEdge over the area.
    b.set_bmp(Some(img(30, 30)));
    b.set_win_bmp_flag(bmp_flag::EDGE_BLT, true);
    b.set_area(10, 10, 40, 40);
    b.on_paint();
    assert_eq!(
        log(&d),
        vec![
            "PushState",
            "SetColor(0xffffffff)",
            "Blt(0,0,10,10 -> 0,0,10,10)",
            "BltTiled(10,0,20,10 -> 10,0,20,10)",
            "Blt(20,0,30,10 -> 20,0,30,10)",
            "BltTiled(0,10,10,20 -> 0,10,10,20)",
            "BltTiled(10,10,20,20 -> 10,10,20,20)",
            "BltTiled(20,10,30,20 -> 20,10,30,20)",
            "Blt(0,20,10,30 -> 0,20,10,30)",
            "BltTiled(10,20,20,30 -> 10,20,20,30)",
            "Blt(20,20,30,30 -> 20,20,30,30)",
            "PopState",
        ]
    );
}

#[test]
fn hit_test_with_transparency() {
    let e = env();
    // 4x4 image: left half red, right half the image's own colour key.
    let image = MemBuffer::new(4, 4);
    for y in 0..4 {
        for x in 0..4 {
            image.set_pixel(x, y, if x < 2 { 0xFF0000 } else { 0xFF00FF });
        }
    }
    image.set_transparency(0xFF00FF);
    let b = WinBMP::new();
    b.set_flag(PRIVATE_BUFFER_TRANSPARENT, true);
    b.set_flag(PRIVATE_BUFFER_ERASE, true);
    b.set_flag(MOUSE_TRANSPARENT, true);
    b.set_area(10, 10, 14, 14);
    add(&e, &b);
    b.set_bmp(Some(image.clone()));
    b.set_flag(PRIVATE_BUFFER, true);
    assert!(b.get_private_buffer().is_some());
    // Paint into the private buffer (erased to the transparent colour first).
    e.wm.plot();
    // Opaque pixel (screen 111, 111) hits; a keyed one (113, 111) does not.
    assert!(b.is_point_in_window_screen_coordinates(111, 111));
    assert!(!b.is_point_in_window_screen_coordinates(113, 111));
    // With `NOT_HIT` set, the window is never reported as hit by point tests.
    b.set_win_bmp_flag(bmp_flag::NOT_HIT, true);
    assert!(!b.is_point_in_window_screen_coordinates(111, 111));
    // And the window manager's hit test skips it.
    let main = e.wm.get_main_window().unwrap();
    let hit = main.get_child_window_from_point(111, 111).unwrap();
    assert_eq!(hit.win().handle(), e.parent.win.handle());
}

#[test]
fn mouse_notifications_and_forwarding() {
    let e = env();
    let b = WinBMP::new();
    add(&e, &b);
    b.set_area(10, 20, 60, 70);
    b.set_id(66);
    let mut down = Message::mouse(msg::MOUSE_DOWN_L, 130, 140, 0, 0);
    e.wm.process_mouse_message(&mut down);
    // SendMsg(target, 0x68915615, x, y, GetID()) in window coordinates.
    let got: Vec<_> = e.parent.take().into_iter().filter(|m| m.0 == bmp::notify::MOUSE_DOWN_L).collect();
    assert_eq!(got, vec![(bmp::notify::MOUSE_DOWN_L, 20, 20, 66)]);
    // FORWARD_TO_PARENT: then the message itself, made parent relative.
    b.set_win_bmp_flag(bmp_flag::FORWARD_TO_PARENT, true);
    let mut up = Message::mouse(msg::MOUSE_UP_L, 130, 140, 0, 0);
    e.wm.process_mouse_message(&mut up);
    let got: Vec<_> =
        e.parent.take().into_iter().filter(|m| m.0 == bmp::notify::MOUSE_UP_L || m.0 == msg::MOUSE_UP_L).collect();
    assert_eq!(got, vec![(bmp::notify::MOUSE_UP_L, 20, 20, 66), (msg::MOUSE_UP_L, 30, 40, 0)]);
    // A move: notification, then forwarding.
    let mut mv = Message::mouse(msg::MOUSE_MOVE, 115, 125, 0, 0);
    e.wm.process_mouse_message(&mut mv);
    let got: Vec<_> =
        e.parent.take().into_iter().filter(|m| m.0 == bmp::notify::MOUSE_MOVE || m.0 == msg::MOUSE_MOVE).collect();
    assert_eq!(got, vec![(bmp::notify::MOUSE_MOVE, 5, 5, 66), (msg::MOUSE_MOVE, 15, 25, 0)]);
    // Message types outside the `0x2480` / `0x60` masks skip the base window's message handling: a command goes straight to the parent. Without the flag it is dropped (returns false).
    let mut cmd = Message::new(msg::COMMAND, 1, 2, 3);
    assert!(!b.do_message(&mut cmd));
    assert_eq!(e.parent.take(), vec![(msg::COMMAND, 1, 2, 3)]);
    b.set_win_bmp_flag(bmp_flag::FORWARD_TO_PARENT, false);
    let mut cmd = Message::new(msg::COMMAND, 1, 2, 3);
    assert!(!b.do_message(&mut cmd));
    assert!(e.parent.take().is_empty());
}

#[test]
fn keys_go_to_the_notification_target() {
    let e = env();
    let b = WinBMP::new();
    add(&e, &b);
    b.set_win_bmp_flag(bmp_flag::FORWARD_TO_PARENT, true);
    // Message types 5 and 6 return the base window's result without forwarding. Key-down sends `{5, key, flags, 0}` to the notification target.
    let mut k = Message::key(msg::KEY_DOWN, 65, 2, 1);
    b.do_message(&mut k);
    assert_eq!(e.parent.take(), vec![(msg::KEY_DOWN, 65, 2, 0)]);
    let mut k = Message::key(msg::KEY_UP, 65, 2, 1);
    b.do_message(&mut k);
    assert_eq!(e.parent.take(), vec![(msg::KEY_UP, 65, 2, 0)]);
}

struct Res;

impl ScriptResources for Res {
    fn load_buffer(&self, key: &ResKey) -> Option<Rc<dyn BufferInterface>> {
        (key.group == 0xAB && key.instance == 0xCD).then(|| img(33, 22))
    }
    fn load_string(&self, _key: &ResKey) -> Option<String> {
        None
    }
}

fn u(id: u32, v: u32) -> ScriptParam {
    (id, Some(VariantValue::Uint32(v)))
}

fn s(id: u32, v: &str) -> ScriptParam {
    (id, Some(VariantValue::String(v.into())))
}

#[test]
fn interpret_properties_pre_and_post() {
    let e = env();
    script_props::set_script_resources(Some(Rc::new(Res)));
    let b = WinBMP::new();
    add(&e, &b);
    let w: WinRef = b.clone();
    let params = vec![
        u(bmp::prop::ALPHA, 300),
        u(bmp::prop::FORWARD_TO_PARENT, 1),
        u(bmp::prop::NO_FILL, 0),
        u(bmp::prop::EDGE_BLT, 5),
        s(bmp::prop::IMAGE, "{ab,cd}"),
    ];
    bmp::interpret_properties(&w, &params, true);
    // Alpha clamped to 255 → 1.0.
    assert_eq!(b.get_alpha_blending(), (true, 1.0));
    assert!(b.get_win_bmp_flag(bmp_flag::FORWARD_TO_PARENT));
    assert!(!b.get_win_bmp_flag(bmp_flag::NO_FILL));
    assert!(b.get_win_bmp_flag(bmp_flag::EDGE_BLT));
    // SetBMP + SetSize(image size) + the two params.
    assert!(b.get_bmp(0).is_some());
    assert_eq!((b.get_w(), b.get_h()), (33, 22));
    let bytes = |id: u32| match w.get_param(id).unwrap().borrow().clone() {
        VariantValue::ArrayUint8(v) => v,
        _ => panic!("not bytes"),
    };
    let le = |ws: &[u32]| ws.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
    assert_eq!(bytes(bmp::prop::PARAM_IMAGE_KEY), le(&[0x856D_DBAC, 0xAB, 0xCD]));
    assert_eq!(bytes(script_props::PARAM_GZWIN_IMAGE), le(&[0xAB, 0xCD]));
    // Post pass: the image area and USE_IMAGE_AREA; absent → flag cleared.
    bmp::interpret_properties(&w, &[s(bmp::prop::IMAGE_AREA, "(1,2,30,20)")], false);
    assert_eq!(b.get_image_area(), Rect::new(1, 2, 30, 20));
    assert!(b.get_win_bmp_flag(bmp_flag::USE_IMAGE_AREA));
    bmp::interpret_properties(&w, &[], false);
    assert!(!b.get_win_bmp_flag(bmp_flag::USE_IMAGE_AREA));
    script_props::set_script_resources(None);
}

/// A class derived from WinBMP (like UI's cWinBMPView): its own
/// `GetWinBMPFlag` override must be what `Paint` and `DoMessage` consult.
struct View {
    bmp: WinBMP,
    asked: Cell<u32>,
}

impl WinInterface for View {
    av_win::win_interface_ids! { View { dyn av_win::controls::bmp::WinBMPInterface } }
    fn as_bmp_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn av_win::controls::bmp::WinBMPInterface>> {
        Some(self)
    }
    av_win::impl_win_plumbing!(bmp.win);
    fn do_message(&self, m: &mut Message) -> bool {
        bmp::base::do_message(self, m)
    }
    fn on_paint(&self) -> bool {
        bmp::base::on_paint(self)
    }
}

impl WinBMPInterface for View {
    fn win_bmp(&self) -> &WinBMP {
        &self.bmp
    }
    fn as_bmp_dyn(&self) -> &dyn WinBMPInterface {
        self
    }
    fn get_win_bmp_flag(&self, mask: u32) -> bool {
        self.asked.set(self.asked.get() | mask);
        bmp::base::get_win_bmp_flag(self, mask)
    }
}

#[test]
fn usable_as_a_base_class() {
    let e = env();
    let v = finish_new(View { bmp: WinBMP::new_data(), asked: Cell::new(0) });
    let w: WinRef = v.clone();
    let p: WinRef = e.parent.clone();
    assert!(p.child_add(&w));
    let iface = as_bmp(w.as_win()).expect("derived cast");
    iface.set_bmp(Some(img(8, 8)));
    v.on_paint();
    // Paint asked the override for 0x10 (and 0x20 is skipped by ||), 8, 0x20.
    assert_eq!(v.asked.get(), bmp_flag::USE_IMAGE_AREA | bmp_flag::EDGE_BLT | bmp_flag::OFFSET_BY_IMAGE_AREA);
    let mut m = Message::new(msg::COMMAND, 0, 0, 0);
    v.asked.set(0);
    v.do_message(&mut m);
    assert_eq!(v.asked.get(), bmp_flag::FORWARD_TO_PARENT);
}
