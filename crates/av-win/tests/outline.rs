//! Tests for the outline window: default values, `SetShapePoly` (rotation, bounds and resizing), scanlines of hand-computed polygons, `Paint` call sequences, message forwarding, and UI script properties.

mod common;

use std::rc::Rc;

use av_win::com;
use av_win::controls::outline::{self, WinOutline, WinOutlineInterface, outline_flag, prop};
use av_win::draw::Rect;
use av_win::ids;
use av_win::message::{Message, msg};
use av_win::mgr::WindowManager;
use av_win::script_props::ScriptParam;
use av_win::testing;
use av_win::types::Point;
use av_win::win::{WinInterface, WinRef};
use common::*;
use framework::VariantValue;
use framework::cast::*;

fn setup() -> (Rc<WindowManager>, WinRef) {
    let (wm, _gs) = testing::setup(800, 600);
    let main = wm.get_main_window().unwrap();
    (wm, main)
}

fn add_outline(parent: &WinRef, l: i32, t: i32, r: i32, b: i32) -> Rc<WinOutline> {
    let o = outline::new_outline();
    o.set_area(l, t, r, b);
    assert!(parent.child_add(&as_ref(&o)));
    o
}

fn pts(v: &[(i32, i32)]) -> Vec<Point> {
    v.iter().map(|&(x, y)| Point::new(x, y)).collect()
}

#[test]
fn ctor_defaults_and_registration() {
    let (_wm, main) = setup();
    let o = add_outline(&main, 10, 20, 60, 50);
    // Default values are `{1, 0, -1, 0}`, followed by the colours from WCM DefaultColor: `-1466548307` maps to (64, 64, 64), `144064431` to (192, 192, 192), and `1754677103`, whose meaning is unknown, to (0, 0, 0).
    assert_eq!(o.get_flags(), 1);
    assert_eq!(o.outline_colors(), (0xFF40_4040, 0xFFC0_C0C0));
    assert_eq!(o.get_color(0), Some((0, 0, 0)));
    assert_eq!(o.get_color(1), Some((0x40, 0x40, 0x40)));
    assert_eq!(o.get_color(2), Some((0xC0, 0xC0, 0xC0)));
    assert_eq!(o.get_color(3), None);
    assert_eq!(o.get_vertex_bounds(), Rect::new(0, 0, 0, 0));
    // No polygon: 4 corners of the area to draw to.
    assert_eq!(o.get_poly_count(), 4);
    assert_eq!(o.get_shape_poly(), pts(&[(0, 0), (0, 30), (50, 30), (50, 0)]));
    // The interface lookup: 0xE303E5AE, else Window's.
    assert_eq!(outline::IID_IGZWINOUTLINE, (-486283858i32).cast_unsigned());
    assert!(o.query_interface(0xE303_E5AE));
    assert!(o.query_interface(ids::IID_IGZWIN));
    assert!(!o.query_interface(ids::IID_IGZWINTEXT));
    assert!(outline::as_outline(o.as_win()).is_some());
    assert!(std::ptr::eq(o.as_igz_win().win(), &raw const o.win));
    let w = com::create_window(1124328886).expect("registered");
    assert!(outline::as_outline(&*w).is_some());
}

#[test]
fn set_shape_poly_rotates_bounds_and_resizes() {
    let (_wm, main) = setup();
    let o = add_outline(&main, 100, 100, 150, 150);
    // Topmost, then leftmost: (5, 0) at index 1 starts the array.
    assert!(o.set_shape_poly(&pts(&[(20, 10), (5, 0), (0, 10), (10, 0)]), false, false));
    assert_eq!(o.vertices(), pts(&[(5, 0), (0, 10), (10, 0), (20, 10)]));
    assert_eq!(o.get_shape_poly(), o.vertices());
    assert_eq!(o.get_vertex_bounds(), Rect::new(0, 0, 20, 10));
    assert_eq!(o.get_flags(), 1 | outline_flag::POLYGON);
    assert_eq!(o.get_poly_count(), 4);
    // Not resized: still 50 x 50.
    assert_eq!((o.get_w(), o.get_h()), (50, 50));
    // Non-exact resize never shrinks...
    o.resize_to_fit_vertex_bounds(false);
    assert_eq!((o.get_w(), o.get_h()), (50, 50));
    // ...exact takes (max(right, 0), max(bottom, 0)).
    o.resize_to_fit_vertex_bounds(true);
    assert_eq!(o.get_area(), Rect::new(100, 100, 120, 110));
    o.set_size(5, 30);
    o.resize_to_fit_vertex_bounds(false);
    assert_eq!((o.get_w(), o.get_h()), (20, 30));
    // Through SetShapePoly(…, true, exact).
    o.set_shape_poly(&pts(&[(3, 4), (8, 9), (1, 9)]), true, true);
    assert_eq!((o.get_w(), o.get_h()), (8, 9));
    assert_eq!(o.get_poly_count(), 3);
    // Negative bounds clamp to 0; an empty polygon keeps the start bounds.
    o.set_shape_poly(&pts(&[(-5, -5), (-1, -2), (-3, -1)]), true, true);
    assert_eq!((o.get_w(), o.get_h()), (0, 0));
    o.set_shape_poly(&[], false, false);
    assert_eq!(o.get_vertex_bounds(), outline::EMPTY_BOUNDS);
    assert_eq!(o.get_poly_count(), 0);
}

#[test]
fn scanlines_of_a_triangle() {
    let (_wm, main) = setup();
    let o = add_outline(&main, 0, 0, 1, 1);
    o.set_shape_poly(&pts(&[(10, 0), (20, 10), (0, 10)]), true, true);
    assert!(o.scanlines_built());
    let s = o.scanlines();
    assert_eq!(s.len(), 10);
    // Row 0: the apex once (edge (10,0)-(20,10) adds its start vertex; the
    // edge ending there adds nothing).
    assert_eq!(s[0], vec![10]);
    // Rows 1..9: (r - 0) * 10 / 10 + 10 and (r - 10) * 10 / -10 + 0.
    // The range is a part of the rows, not the whole slice.
    for (row, r) in s[1..10].iter().zip(1usize..10) {
        assert_eq!(*row, vec![10 - r.trunc::<i32>(), 10 + r.trunc::<i32>()], "row {r}");
    }
}

#[test]
fn scanlines_of_horizontal_edges() {
    let (_wm, main) = setup();
    let o = add_outline(&main, 0, 0, 1, 1);
    // A box: the top edge is a local extremum (both neighbours below), so
    // it adds min(x) = 0; the right edge adds its start (10).
    o.set_shape_poly(&pts(&[(0, 0), (10, 0), (10, 5), (0, 5)]), true, true);
    let s = o.scanlines();
    assert_eq!(s.len(), 5);
    // The range is a part of the rows, not the whole slice.
    for (r, row) in s[..5].iter().enumerate() {
        assert_eq!(*row, vec![0, 10], "row {r}");
    }
    // A step: the edge (10,4)-(20,4) has one neighbour above and one below,
    // so it adds nothing; the edge leaving it downwards adds 20.
    o.set_shape_poly(&pts(&[(0, 0), (10, 0), (10, 4), (20, 4), (20, 8), (0, 8)]), true, true);
    let s = o.scanlines();
    assert_eq!(s.len(), 8);
    // The range is a part of the rows, not the whole slice.
    for (r, row) in s[..4].iter().enumerate() {
        assert_eq!(*row, vec![0, 10], "row {r}");
    }
    // The range is a part of the rows, not the whole slice.
    for (row, r) in s[4..8].iter().zip(4usize..8) {
        assert_eq!(*row, vec![0, 20], "row {r}");
    }
}

#[test]
fn scanlines_of_a_concave_polygon_truncate_like_c() {
    let (_wm, main) = setup();
    let o = add_outline(&main, 0, 0, 1, 1);
    // W shape: the interpolations at row 4 are 2.5 → 2 (C division).
    o.set_shape_poly(&pts(&[(0, 0), (5, 8), (10, 0), (15, 8), (20, 0), (20, 10), (0, 10)]), true, true);
    let s = o.scanlines();
    assert_eq!(s.len(), 10);
    assert_eq!(s[0], vec![0, 10, 20]);
    assert_eq!(s[4], vec![0, 2, 7, 12, 17, 20]);
    // SetArea rebuilds them for the new height.
    o.set_size(20, 4);
    assert_eq!(o.scanlines().len(), 4);
    o.set_size(20, 10);
    assert_eq!(o.scanlines()[4], vec![0, 2, 7, 12, 17, 20]);
}

#[test]
fn paint_rectangle_modes() {
    let (_wm, main) = setup();
    let o = add_outline(&main, 10, 20, 60, 50);
    let _ = take_dc_log(o.as_win());
    // FLAT: one colour (dark), no second SetColor.
    assert!(o.on_paint());
    assert_eq!(
        take_dc_log(o.as_win()),
        vec!["SetColor(0xff404040)", "Line(0,0,49,0)", "Line(0,0,0,29)", "Line(49,0,49,29)", "Line(0,29,49,29)"]
    );
    // FILL | SUNKEN: GetFillColorRGB fill, dark top/left, light right/bottom.
    o.set_flags(outline_flag::FILL | outline_flag::SUNKEN);
    o.on_paint();
    assert_eq!(
        take_dc_log(o.as_win()),
        vec![
            "SetColor(0x0)",
            "Fill(0,0,50,30)",
            "SetColor(0xff404040)",
            "Line(0,0,49,0)",
            "Line(0,0,0,29)",
            "SetColor(0xffc0c0c0)",
            "Line(49,0,49,29)",
            "Line(0,29,49,29)",
        ]
    );
    // RAISED: light first.
    o.set_flags(outline_flag::RAISED);
    o.on_paint();
    assert_eq!(
        take_dc_log(o.as_win()),
        vec![
            "SetColor(0xffc0c0c0)",
            "Line(0,0,49,0)",
            "Line(0,0,0,29)",
            "SetColor(0xff404040)",
            "Line(49,0,49,29)",
            "Line(0,29,49,29)"
        ]
    );
    // No style bit: the rectangle is still outlined (dark).
    o.set_flags(0);
    o.on_paint();
    assert_eq!(take_dc_log(o.as_win()).len(), 5);
    // An empty area draws nothing.
    o.set_size(0, 30);
    o.on_paint();
    assert!(take_dc_log(o.as_win()).is_empty());
}

#[test]
fn paint_polygon_fill_and_edges() {
    let (_wm, main) = setup();
    let o = add_outline(&main, 0, 0, 1, 1);
    o.set_flags(outline_flag::FILL | outline_flag::SUNKEN);
    o.set_fill_color_rgb(0x00_1122);
    o.set_shape_poly(&pts(&[(0, 0), (10, 0), (10, 5), (0, 5)]), true, true);
    let _ = take_dc_log(o.as_win());
    o.on_paint();
    let mut want: Vec<String> = Vec::new();
    // The range is a part of the rows, not the whole slice.
    for r in 0..5 {
        want.push("SetColor(0x1122)".into());
        want.push(format!("Line(0,{r},10,{r})"));
    }
    // Edges: down or leftward along a row → first colour (dark when sunken).
    for (c, l) in [
        ("0xffc0c0c0", "Line(0,0,10,0)"),
        ("0xff404040", "Line(10,0,10,5)"),
        ("0xff404040", "Line(10,5,0,5)"),
        ("0xffc0c0c0", "Line(0,5,0,0)"),
    ] {
        want.push(format!("SetColor({c})"));
        want.push(l.into());
    }
    assert_eq!(take_dc_log(o.as_win()), want);
    // Concave rows: one line per pair of crossings; equal pairs and a last
    // odd crossing are skipped.
    o.set_flags(outline_flag::FILL);
    o.set_shape_poly(&pts(&[(0, 0), (5, 8), (10, 0), (15, 8), (20, 0), (20, 10), (0, 10)]), true, true);
    let _ = take_dc_log(o.as_win());
    o.on_paint();
    let log = take_dc_log(o.as_win());
    // FILL | POLYGON without a style bit: no edges.
    assert_eq!(log.len(), 10 + log.iter().filter(|s| s.starts_with("Line")).count());
    assert!(log.contains(&"Line(0,0,10,0)".to_string()));
    for l in ["Line(0,4,2,4)", "Line(7,4,12,4)", "Line(17,4,20,4)"] {
        assert!(log.contains(&l.to_string()), "{l}");
    }
    // Fewer than 3 vertices: no fill, only the edge.
    o.set_flags(outline_flag::FILL | outline_flag::FLAT);
    o.set_shape_poly(&pts(&[(0, 0), (4, 4)]), true, true);
    let _ = take_dc_log(o.as_win());
    o.on_paint();
    assert_eq!(
        take_dc_log(o.as_win()),
        vec!["SetColor(0xff404040)", "Line(0,0,4,4)", "SetColor(0xff404040)", "Line(4,4,0,0)"]
    );
}

#[test]
fn every_message_goes_to_the_parent() {
    let (wm, main) = setup();
    let log = log();
    let parent = Rec::new("p", &log);
    parent.set_area(100, 100, 300, 300);
    assert!(main.child_add(&as_ref(&parent)));
    let o = add_outline(&as_ref(&parent), 10, 20, 60, 50);
    // A triangle: the window's hit test stays Window's rectangle, so a click
    // outside the polygon but inside the window still lands here and goes up.
    o.set_shape_poly(&pts(&[(25, 0), (50, 30), (0, 30)]), false, false);
    let mut m = mouse(msg::MOUSE_DOWN_L, 100 + 10 + 1, 100 + 20 + 1);
    assert!(wm.process_mouse_message(&mut m));
    assert_eq!(log.borrow().as_slice(), ["p:downL(11,21,0x0)"]);
    // Keys too (unlike WinText).
    log.borrow_mut().clear();
    let mut k = Message::key(msg::KEY_DOWN, 65, 0, 1);
    assert!(o.do_message(&mut k));
    assert_eq!(log.borrow().as_slice(), ["p:keydown(65,0x0)"]);
    // No parent: false.
    let lone = outline::new_outline();
    assert!(!lone.do_message(&mut Message::new(msg::COMMAND, 1, 2, 3)));
}

#[test]
fn colour_accessors() {
    let _ = setup();
    let o = outline::new_outline();
    o.set_color(outline::color_idx::DARK, 1, 2, 3);
    assert_eq!(o.get_color(1), Some((1, 2, 3)));
    assert_eq!(o.outline_colors().0, 0xFF01_0203);
    // Native setters go through GS() (native = packed RGB in the tests).
    o.set_dark_outline_color(0x11_2233);
    assert_eq!(o.outline_colors().0, 0xFF11_2233);
    assert_eq!(o.get_dark_outline_color(), 0x11_2233);
    o.set_light_outline_color(0x44_5566);
    assert_eq!(o.outline_colors().1, 0xFF44_5566);
    assert_eq!(o.get_light_outline_color(), 0x44_5566);
    o.outline_set_fill_color(0x77_8899);
    assert_eq!(o.get_color(0), Some((0x77, 0x88, 0x99)));
    assert_eq!(o.outline_get_fill_color(), 0x77_8899);
    o.set_fill_color_native(0x01_0101);
    assert_eq!(o.get_fill_color_rgb(), 0x01_0101);
    // Unknown indices are ignored.
    o.set_color(9, 9, 9, 9);
    assert_eq!(o.outline_colors(), (0xFF11_2233, 0xFF44_5566));
}

fn p(id: u32, v: VariantValue) -> ScriptParam {
    (id, Some(v))
}

#[test]
fn interpret_properties_style_colours_nodes() {
    let (_wm, main) = setup();
    let o = add_outline(&main, 0, 0, 50, 50);
    let w: WinRef = o.clone();
    let params = vec![
        p(prop::STYLE, VariantValue::Uint32(prop::SUNKEN)),
        p(prop::STYLE, VariantValue::Uint32(prop::FILL)),
        p(prop::STYLE, VariantValue::Uint32(prop::NORMAL)),
        p(prop::STYLE, VariantValue::String("raised".into())),
        p(prop::COLOR_DARK, VariantValue::String("(1,2,3)".into())),
        p(prop::COLOR_LIGHT, VariantValue::String("(4,5,6)".into())),
        p(prop::NODE, VariantValue::String("(10,0)".into())),
        p(prop::NODE, VariantValue::String("(20,10)".into())),
        // Unchecked sscanf: y keeps the previous node's 10.
        p(prop::NODE, VariantValue::String("(0".into())),
    ];
    // Only the pre pass does anything.
    outline::interpret_properties(&w, &params, false);
    assert_eq!(o.get_flags(), 1);
    outline::interpret_properties(&w, &params, true);
    assert_eq!(o.get_flags(), outline_flag::SUNKEN | outline_flag::FILL | outline_flag::POLYGON);
    assert_eq!(o.outline_colors(), (0xFF01_0203, 0xFF04_0506));
    assert_eq!(o.vertices(), pts(&[(10, 0), (20, 10), (0, 10)]));
    // SetShapePoly(n, nodes, true, true): exact resize.
    assert_eq!((o.get_w(), o.get_h()), (20, 10));
    // `normal` alone sets no flag: SetFlags is not called.
    outline::interpret_properties(&w, &[p(prop::STYLE, VariantValue::Uint32(prop::NORMAL))], true);
    assert_eq!(o.get_flags(), outline_flag::SUNKEN | outline_flag::FILL | outline_flag::POLYGON);
    // At most 32 nodes.
    let many: Vec<ScriptParam> = (0..40).map(|i| p(prop::NODE, VariantValue::String(format!("({i},{i})")))).collect();
    outline::interpret_properties(&w, &many, true);
    assert_eq!(o.get_poly_count(), 32);
    assert_eq!(o.get_vertex_bounds(), Rect::new(0, 0, 31, 31));
    // Not an outline: nothing.
    let other: WinRef = Rec::new("x", &log());
    outline::interpret_properties(&other, &params, true);
    // register() puts the three interpreters in the script vocabulary.
    let iids = av_win::script_props::interpreters();
    for iid in [outline::IID_IGZWINOUTLINE, av_win::ids::IID_IGZWINTEXT, av_win::ids::IID_IGZWINTEXTTICKER] {
        assert!(iids.contains(&iid), "{iid}");
    }
    assert!(av_win::script_props::interpret(
        outline::IID_IGZWINOUTLINE,
        &w,
        &[p(prop::STYLE, VariantValue::Uint32(prop::RAISED))],
        true
    ));
    assert_eq!(o.get_flags(), outline_flag::RAISED);
}
