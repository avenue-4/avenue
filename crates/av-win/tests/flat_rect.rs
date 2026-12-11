//! Tests for the flat rectangle window: defaults, outline flags and colours, the paint call sequence, `AutoSize`, message forwarding, script properties, and use as a base class, as the generic title bar window derives from it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::controls::flat_rect::{self, WinFlatRect, WinFlatRectInterface, as_flat_rect, outline};
use av_win::ids;
use av_win::message::{Message, msg};
use av_win::script_props::ScriptParam;
use av_win::services;
use av_win::testing::{self, SoftDrawContext, TestGraphicSystem};
use av_win::win::{WinInterface, WinRef, Window, finish_new};
use framework::VariantValue;
use framework::cast::*;
use framework::math::Rect;

struct Rec {
    win: Window,
    log: RefCell<Vec<(u32, u64, u64, u64)>>,
}

impl Rec {
    fn new() -> Rc<Rec> {
        finish_new(Rec { win: Window::new(), log: RefCell::new(Vec::new()) })
    }
    fn take(&self) -> Vec<(u32, u64, u64, u64)> {
        std::mem::take(&mut *self.log.borrow_mut())
    }
}

impl WinInterface for Rec {
    av_win::impl_win_plumbing!(win);
    fn do_message(&self, m: &mut Message) -> bool {
        self.log.borrow_mut().push((m.msg_type, m.p1, m.p2, m.p3));
        m.msg_type == msg::KEY_DOWN
    }
}

fn env() -> (Rc<TestGraphicSystem>, Rc<Rec>) {
    let (wm, gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    let parent = Rec::new();
    let p: WinRef = parent.clone();
    assert!(main.child_add(&p));
    parent.set_area(100, 100, 400, 300);
    (gs, parent)
}

// Callers pass clones of concrete `Rc`s that coerce to `WinRef` at the call.
#[allow(
    clippy::needless_pass_by_value,
    reason = "test helper called at thousands of sites and stored as a value; signature kept"
)]
fn add(parent: &Rc<Rec>, w: WinRef) {
    let p: WinRef = parent.clone();
    assert!(p.child_add(&w));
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
    // The interface ID for the flat rectangle window interface is 0xC2AF_A76F.
    assert_eq!(flat_rect::IID_IGZWINFLATRECT, 0xC2AF_A76F);
    assert_eq!(flat_rect::CLSID_GZWINFLATRECT, (-1028675730i32).cast_unsigned());
    // A newly constructed flat rectangle starts with both outline flags cleared and its colours set to zero.
    let f = WinFlatRect::new();
    assert_eq!(f.get_outline_flags(), 0);
    assert_eq!(f.get_size_mode(), 0);
    assert_eq!(f.outline_colors_raw(), [0; 4]);
    assert!(f.query_interface(flat_rect::IID_IGZWINFLATRECT));
    assert!(f.query_interface(ids::IID_IGZWIN));
    assert!(!f.query_interface(ids::IID_IGZWINBTN));
    let w = av_win::com::create_window(flat_rect::CLSID_GZWINFLATRECT).expect("factory");
    assert!(as_flat_rect(w.as_win()).is_some());
    // The SetOutlineFlags bevel colour IDs (0xA8963FAD, 0x08963FAF).
    assert_eq!(flat_rect::COLOR_BEVEL_DARK.cast_unsigned(), 0xA896_3FAD);
    assert_eq!(flat_rect::COLOR_BEVEL_LIGHT as u32, 0x0896_3FAF);
}

#[test]
fn paint_sequence() {
    let (gs, parent) = env();
    let d = dc(&gs);
    let f = WinFlatRect::new();
    add(&parent, f.clone());
    f.set_area(10, 10, 50, 30);
    f.set_fill_color_rgb(0x0012_3456);
    // With all flags clear, only the fill is painted.
    log(&d);
    f.on_paint();
    assert_eq!(log(&d), vec!["SetColor(0x123456)", "Fill(0,0,40,20)"]);
    // Every edge with its own colour (packed RGB used as the draw colour).
    for (i, c) in [(1u8, 0u8, 0u8), (0, 2, 0), (0, 0, 3), (4, 4, 4)].into_iter().enumerate() {
        f.set_outline_color_index(i.trunc::<i32>(), c.0, c.1, c.2);
    }
    f.set_outline_flags(0x0F);
    f.on_paint();
    assert_eq!(
        log(&d),
        vec![
            "SetColor(0x123456)",
            "Fill(0,0,40,20)",
            "SetColor(0x10000)",
            "Line(0,0,0,19)",
            "SetColor(0x200)",
            "Line(0,0,39,0)",
            "SetColor(0x3)",
            "Line(39,0,39,19)",
            "SetColor(0x40404)",
            "Line(0,19,39,19)",
        ]
    );
    // NO_FILL with two edges.
    f.set_outline_flags(i32::from(outline::NO_FILL | outline::TOP | outline::BOTTOM));
    f.on_paint();
    assert_eq!(log(&d), vec!["SetColor(0x200)", "Line(0,0,39,0)", "SetColor(0x40404)", "Line(0,19,39,19)"]);
    // NO_FILL alone: nothing.
    f.set_outline_flags(i32::from(outline::NO_FILL));
    f.on_paint();
    assert!(log(&d).is_empty());
}

#[test]
fn outline_flags_and_colours() {
    let _e = env();
    let f = WinFlatRect::new();
    // RAISED: light, light, dark, dark from the WCM, then |= 0xF.
    f.set_outline_flags(i32::from(outline::RAISED));
    assert_eq!(f.get_outline_flags(), 0x1F);
    assert_eq!(f.outline_colors_raw(), [0xC0C0C0, 0xC0C0C0, 0x404040, 0x404040]);
    assert!(f.get_outline_flag(0x10));
    assert!(!f.get_outline_flag(0x20));
    // SUNKEN: dark, dark, light, light.
    f.set_outline_flags(i32::from(outline::SUNKEN));
    assert_eq!(f.get_outline_flags(), 0x2F);
    assert_eq!(f.outline_colors_raw(), [0x404040, 0x404040, 0xC0C0C0, 0xC0C0C0]);
    // Both: RAISED wins.
    f.set_outline_flags(0x30);
    assert_eq!(f.outline_colors_raw()[0], 0xC0C0C0);
    // Without a WCM the defaults are black / white.
    services::set_wcm(None);
    f.set_outline_flags(i32::from(outline::RAISED));
    assert_eq!(f.outline_colors_raw(), [0xFFFFFF, 0xFFFFFF, 0, 0]);
    // Only the low byte is stored.
    f.set_outline_flags(0x1_0002);
    assert_eq!(f.get_outline_flags(), 2);
    // SetOutlineColor(r, g, b) writes all four edges (16-byte broadcast).
    f.set_outline_color_rgb(1, 2, 3);
    assert_eq!(f.outline_colors_raw(), [0x010203; 4]);
    // Per edge: 0..=3 only.
    f.set_outline_color_index(2, 9, 8, 7);
    f.set_outline_color_index(4, 5, 5, 5);
    f.set_outline_color_index(-1, 5, 5, 5);
    assert_eq!(f.outline_colors_raw(), [0x010203, 0x010203, 0x090807, 0x010203]);
    assert_eq!(f.get_outline_color_index(2), Some((9, 8, 7)));
    assert_eq!(f.get_outline_color_index(4), None);
    // Native colours through GS() (the test GS: native = packed RGB).
    f.set_outline_colors(0x111111, 0x222222, 0x333333, 0x444444);
    assert_eq!(f.outline_colors_raw(), [0x111111, 0x222222, 0x333333, 0x444444]);
    assert_eq!(f.get_outline_colors(), Some([0x111111, 0x222222, 0x333333, 0x444444]));
    f.set_outline_color_native(0x00AA_BBCC);
    assert_eq!(f.outline_colors_raw(), [0xAABBCC; 4]);
    // Without GS(): SetOutlineColors does nothing, GetOutlineColors fails.
    services::set_gs(None);
    f.set_outline_colors(1, 2, 3, 4);
    assert_eq!(f.outline_colors_raw(), [0xAABBCC; 4]);
    assert_eq!(f.get_outline_colors(), None);
}

#[test]
fn auto_size_modes() {
    let (_gs, parent) = env();
    let f = WinFlatRect::new();
    add(&parent, f.clone());
    let r = Rect::new(1, 2, 50, 60);
    let run = |mode: i32, r: &Rect| -> (bool, Rect) {
        f.set_area(10, 20, 30, 40);
        f.set_size_mode(mode);
        let ok = f.auto_size(r);
        (ok, f.get_area())
    };
    let base = Rect::new(10, 20, 30, 40);
    assert_eq!(run(0, &r), (true, base));
    assert_eq!(run(1, &r), (true, base));
    assert_eq!(run(2, &r), (true, base));
    assert_eq!(run(3, &r), (true, Rect::new(10, 20, 50, 40)));
    assert_eq!(run(4, &r), (true, Rect::new(10, 20, 30, 60)));
    assert_eq!(run(5, &r), (true, Rect::new(1, 20, 50, 40)));
    assert_eq!(run(6, &r), (true, base));
    assert_eq!(run(7, &r), (false, base));
    // Right/bottom are clamped to left/top.
    assert_eq!(run(3, &Rect::new(0, 0, 5, 5)), (true, Rect::new(10, 20, 10, 40)));
    assert_eq!(run(4, &Rect::new(0, 0, 5, 5)), (true, Rect::new(10, 20, 30, 20)));
    // The mode is a byte.
    f.set_size_mode(0x103);
    assert_eq!(f.get_size_mode(), 3);
}

#[test]
fn messages_go_to_the_parent() {
    let (_gs, parent) = env();
    let f = WinFlatRect::new();
    // No parent: dropped.
    let mut m = Message::new(msg::COMMAND, 1, 2, 3);
    assert!(!f.do_message(&mut m));
    add(&parent, f.clone());
    f.set_area(10, 20, 50, 60);
    parent.take();
    // Mouse types get the relative origin added; the parent's answer is returned.
    let mut m = Message::mouse(msg::MOUSE_DOWN_L, 3, 4, 0, 0);
    assert!(!f.do_message(&mut m));
    let mut k = Message::key(msg::KEY_DOWN, 65, 1, 1);
    assert!(f.do_message(&mut k));
    let mut c = Message::new(msg::COMMAND, 7, 8, 9);
    f.do_message(&mut c);
    assert_eq!(parent.take(), vec![(msg::MOUSE_DOWN_L, 13, 24, 0), (msg::KEY_DOWN, 65, 1, 1), (msg::COMMAND, 7, 8, 9)]);
    // The key handlers build {5/6, key, flags, 0} for the notification target.
    assert!(f.on_key_down(66, 2));
    f.on_key_up(66, 2);
    assert_eq!(parent.take(), vec![(msg::KEY_DOWN, 66, 2, 0), (msg::KEY_UP, 66, 2, 0)]);
}

fn u(id: u32, v: u32) -> ScriptParam {
    (id, Some(VariantValue::Uint32(v)))
}

fn s(id: u32, v: &str) -> ScriptParam {
    (id, Some(VariantValue::String(v.into())))
}

#[test]
fn interpret_properties() {
    let _e = env();
    let f = WinFlatRect::new();
    let w: WinRef = f.clone();
    // Every OUTLINE entry is OR'ed in (left, top, raised), then the colours.
    let params = vec![
        u(flat_rect::prop::OUTLINE, flat_rect::prop::OUTLINE_LEFT),
        u(flat_rect::prop::OUTLINE, flat_rect::prop::OUTLINE_TOP),
        u(flat_rect::prop::OUTLINE, flat_rect::prop::OUTLINE_RAISED),
        u(flat_rect::prop::OUTLINE, 12345),
        s(flat_rect::prop::OUTLINE_COLOR_LEFT, "(9,8,7)"),
    ];
    flat_rect::interpret_properties(&w, &params, true);
    assert_eq!(f.get_outline_flags(), 0x1F);
    assert_eq!(f.outline_colors_raw(), [0x090807, 0xC0C0C0, 0x404040, 0x404040]);
    // Post pass: nothing ((pre & QI) == 1 fails).
    flat_rect::interpret_properties(&w, &[u(flat_rect::prop::OUTLINE, flat_rect::prop::OUTLINE_NO_FILL)], false);
    assert_eq!(f.get_outline_flags(), 0x1F);
    // No OUTLINE at all: SetOutlineFlags(0) still runs.
    flat_rect::interpret_properties(&w, &[], true);
    assert_eq!(f.get_outline_flags(), 0);
    // The combined values.
    for (v, bits) in [
        (flat_rect::prop::OUTLINE_ALL, 0x0F),
        (flat_rect::prop::OUTLINE_NO_TOP, 0x0D),
        (flat_rect::prop::OUTLINE_NO_LEFT, 0x0E),
        (flat_rect::prop::OUTLINE_RIGHT, 0x04),
        (flat_rect::prop::OUTLINE_BOTTOM, 0x08),
        (flat_rect::prop::OUTLINE_NO_FILL, 0x40),
    ] {
        flat_rect::interpret_properties(&w, &[u(flat_rect::prop::OUTLINE, v)], true);
        assert_eq!(f.get_outline_flags(), bits, "value {v}");
    }
    flat_rect::interpret_properties(&w, &[u(flat_rect::prop::OUTLINE, flat_rect::prop::OUTLINE_SUNKEN)], true);
    assert_eq!(f.get_outline_flags(), 0x2F);
}

/// A class derived from WinFlatRect, shaped like WinGenTitleBar: it
/// overrides `AutoSize` and (to observe the virtual calls `SetOutlineFlags`
/// makes) SetOutlineColor(int, …).
struct TitleBar {
    fr: WinFlatRect,
    log: RefCell<Vec<String>>,
    min_h: Cell<i32>,
}

impl WinInterface for TitleBar {
    av_win::win_interface_ids! { TitleBar { dyn av_win::controls::flat_rect::WinFlatRectInterface } }
    fn as_flat_rect_win(
        self: ::std::rc::Rc<Self>,
    ) -> Option<::std::rc::Rc<dyn av_win::controls::flat_rect::WinFlatRectInterface>> {
        Some(self)
    }
    av_win::impl_win_plumbing!(fr.win);
    fn do_message(&self, m: &mut Message) -> bool {
        flat_rect::base::do_message(self, m)
    }
    fn on_paint(&self) -> bool {
        flat_rect::base::on_paint(self)
    }
}

impl WinFlatRectInterface for TitleBar {
    fn flat_rect(&self) -> &WinFlatRect {
        &self.fr
    }
    fn as_flat_rect_dyn(&self) -> &dyn WinFlatRectInterface {
        self
    }
    fn set_outline_color_index(&self, edge: i32, r: u8, g: u8, b: u8) {
        self.log.borrow_mut().push(format!("edge{edge}"));
        flat_rect::base::set_outline_color_index(self, edge, r, g, b);
    }
    fn auto_size(&self, r: &Rect) -> bool {
        self.log.borrow_mut().push("auto_size".into());
        flat_rect::base::auto_size(self, r);
        if self.get_h() < self.min_h.get() {
            self.set_h(self.min_h.get());
        }
        true
    }
}

#[test]
fn usable_as_a_base_class() {
    let (gs, parent) = env();
    let t = finish_new(TitleBar { fr: WinFlatRect::new_data(), log: RefCell::new(Vec::new()), min_h: Cell::new(18) });
    add(&parent, t.clone());
    t.set_area(0, 0, 100, 10);
    let w: WinRef = t.clone();
    // The interface cast reaches the derived overrides.
    let iface = as_flat_rect(w.as_win()).expect("derived cast");
    iface.set_size_mode(3);
    assert!(iface.auto_size(&Rect::new(0, 0, 120, 0)));
    assert_eq!(t.get_area(), Rect::new(0, 0, 120, 18));
    // SetOutlineFlags makes its four SetOutlineColor(edge, …) calls virtually.
    iface.set_outline_flags(i32::from(outline::SUNKEN));
    assert_eq!(*t.log.borrow(), vec!["auto_size", "edge0", "edge1", "edge2", "edge3"]);
    assert_eq!(t.fr.outline_colors_raw(), [0x404040, 0x404040, 0xC0C0C0, 0xC0C0C0]);
    // The shared paint code runs on the derived object.
    let d = dc(&gs);
    log(&d);
    t.on_paint();
    assert_eq!(log(&d).len(), 2 + 8);
}
