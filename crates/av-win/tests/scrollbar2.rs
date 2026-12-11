//! Covers the `Window` scrollbar2 window class.

mod value_common;

use std::rc::Rc;

use av_win::com;
use av_win::controls::scrollbar2::{self, WinScrollbar2, WinScrollbar2Interface, as_scrollbar2, bmp, flat, part};
use av_win::flags::{ACCEPT_FOCUS, ENABLED};
use av_win::ids;
use av_win::message::msg;
use av_win::win::{WinInterface, WinRef};
use value_common::*;

const VALUE_MSG: u32 = scrollbar2::MSG_VALUE_CHANGED;

/// The values of the recorded `{1262673095, this, ID, value}` messages,
/// checking the window and the ID.
fn values(e: &Env, sb: &WinScrollbar2) -> Vec<i64> {
    e.parent
        .of_type(VALUE_MSG)
        .into_iter()
        .map(|(p1, p2, p3)| {
            assert_eq!(p1, sb.win().handle());
            assert_eq!(p2, u64::from(sb.get_id()));
            p3.cast_signed()
        })
        .collect()
}

/// A vertical bar at (100, 50) of the parent, 18 x 200 after Init (the
/// flat minimum width), range 0..100 with 10 visible, ID 7.
fn vertical(e: &Env) -> Rc<WinScrollbar2> {
    let sb = WinScrollbar2::new();
    let w: WinRef = sb.clone();
    e.add(&w, 100, 50, 140, 250);
    sb.set_id(7);
    sb.set_maximum_value(100);
    sb.set_visible_range(10);
    e.parent.clear();
    sb
}

#[test]
fn constants_match_the_disassembly() {
    // Registers class ID `1262672477` with the scrollbar2 object factory.
    assert_eq!(scrollbar2::CLSID_GZWIN_SCROLLBAR2, 1262672477);
    // The interface lookup: `cmpl $0x4b42da53`.
    assert_eq!(scrollbar2::IID_IGZWINSCROLLBAR2, 0x4B42_DA53);
    // SetValue: `movl $0x4b42dcc7, %edx` (the message type).
    assert_eq!(scrollbar2::MSG_VALUE_CHANGED, 1262673095);
    // TimerCallback: SetPeriod(`$0x46`), PostMsg type `$0x8b443261`.
    assert_eq!(scrollbar2::REPEAT_PERIOD_MS, 0x46);
    assert_eq!(scrollbar2::MSG_REPEAT.cast_signed(), -1958464927);
    // OnMouseDownL: StartPeriodic(`$0x12c`, ...).
    assert_eq!(scrollbar2::REPEAT_DELAY_MS, 0x12C);
}

#[test]
fn ctor_defaults_and_interfaces() {
    let _e = env();
    let sb = WinScrollbar2::new();
    // ctor: f15c = 0, f160 = 256, f164 = 16, f168 = 1, f16c = 1, f1a8 = 1,
    // f1b1 = 1, `andb $0x7f, 0x141`, SetArea(0, 0, 32, 96) (the minimum
    // size is not known before Init).
    assert_eq!(sb.get_value(), 0);
    assert_eq!((sb.get_minimum_value(), sb.get_maximum_value()), (0, 256));
    assert_eq!(sb.get_visible_range(), 16);
    assert_eq!((sb.get_page_overlap_range(), sb.get_increment_delta()), (1, 1));
    assert_eq!(sb.get_orientation(), scrollbar2::orientation::VERTICAL);
    assert_eq!(sb.get_area(), framework::math::Rect::new(0, 0, 32, 96));
    assert_eq!(sb.thumb(), (0, 1));
    assert_eq!(sb.parts(), (part::NONE, part::NONE));
    assert!(!sb.get_flag(ACCEPT_FOCUS));
    assert_eq!(sb.value_ref(), 0);
    assert!(sb.query_interface(scrollbar2::IID_IGZWINSCROLLBAR2));
    assert!(sb.query_interface(ids::IID_IGZWIN));
    assert!(!sb.query_interface(ids::IID_IGZWINSCROLLBAR));
    assert!(!sb.query_interface(ids::IID_IGZWINSLIDER));
    let made = com::create_window(scrollbar2::CLSID_GZWIN_SCROLLBAR2).expect("factory");
    assert!(as_scrollbar2(&*made).is_some());
}

#[test]
fn init_sizes_without_images() {
    let e = env();
    let sb = WinScrollbar2::new();
    let w: WinRef = sb.clone();
    e.add(&w, 0, 0, 40, 200);
    // CalcImageSizes without images: arrows 18, thumb caps 4, 18 x 54.
    assert_eq!(sb.image_metrics(), (18, 0, 4));
    assert_eq!(sb.get_minimum_size(), (18, 54));
    // SetArea: the width is the minimum width.
    assert_eq!(sb.get_w(), 18);
    // Horizontal (set before Init): 54 x 18, the height is fixed.
    let h = WinScrollbar2::new();
    h.set_orientation(0);
    let w: WinRef = h.clone();
    e.add(&w, 0, 0, 200, 40);
    assert_eq!(h.get_minimum_size(), (54, 18));
    assert_eq!((h.get_w(), h.get_h()), (200, 18));
}

#[test]
fn init_takes_the_system_bitmaps() {
    let e = env();
    let cm = av_win::services::wcm().expect("control manager");
    let arrows = buffer(72, 36);
    let container = buffer(18, 40);
    let thumb = buffer(72, 16);
    cm.set_system_bmp(bmp::ARROWS_VERTICAL, Some(arrows.clone()));
    cm.set_system_bmp(bmp::CONTAINER_VERTICAL, Some(container.clone()));
    cm.set_system_bmp(bmp::THUMB_VERTICAL, Some(thumb.clone()));
    let sb = WinScrollbar2::new();
    let w: WinRef = sb.clone();
    e.add(&w, 0, 0, 40, 200);
    assert!(Rc::ptr_eq(&sb.get_arrows_image().unwrap(), &arrows));
    assert!(Rc::ptr_eq(&sb.get_container_image().unwrap(), &container));
    assert!(Rc::ptr_eq(&sb.get_thumb_image().unwrap(), &thumb));
    // Arrows: 4 states across, 2 arrows down (18 each); container caps a
    // quarter of 40; thumb caps a quarter of 16; minimum height 2 * 10 + 2 * 18.
    assert_eq!(sb.image_metrics(), (18, 10, 4));
    assert_eq!(sb.get_minimum_size(), (18, 56));
    // A bar with its own arrows image gets nothing from the manager.
    let own = buffer(72, 36);
    let sb2 = WinScrollbar2::new();
    sb2.set_arrows_image(Some(own.clone()));
    let w: WinRef = sb2.clone();
    e.add(&w, 0, 0, 40, 200);
    assert!(Rc::ptr_eq(&sb2.get_arrows_image().unwrap(), &own));
    assert!(sb2.get_container_image().is_none());
    assert!(sb2.get_thumb_image().is_none());
    // Horizontal bars ask for the horizontal IDs.
    cm.set_system_bmp(bmp::ARROWS_HORIZONTAL, Some(buffer(36, 72)));
    let h = WinScrollbar2::new();
    h.set_orientation(0);
    let w: WinRef = h.clone();
    e.add(&w, 0, 0, 200, 40);
    assert_eq!(h.get_arrows_image().unwrap().width(), 36);
    assert!(h.get_container_image().is_none());
    // Shutdown drops the images.
    sb.shutdown();
    assert!(sb.get_arrows_image().is_none() && sb.get_thumb_image().is_none());
}

#[test]
fn set_value_clamps_and_notifies() {
    let e = env();
    let sb = vertical(&e);
    // The maximum is max - visible.
    assert!(sb.set_value(50, true));
    assert!(sb.set_value(500, true));
    assert_eq!(sb.get_value(), 90);
    assert!(sb.set_value(-5, true));
    assert_eq!(sb.get_value(), 0);
    // Unchanged: no message; notify false: no message.
    assert!(sb.set_value(0, true));
    assert!(sb.set_value(7, false));
    assert_eq!(sb.get_value(), 7);
    assert_eq!(values(&e, &sb), vec![50, 90, 0]);
    e.parent.clear();
    // The value is sign-extended into the message.
    sb.set_minimum_value(-20);
    sb.set_value(-10, true);
    assert_eq!(values(&e, &sb), vec![-10]);
    e.parent.clear();
    // A new minimum re-clamps through SetValue(value, true); the minimum
    // wins over max - visible.
    sb.set_minimum_value(30);
    assert_eq!(sb.get_value(), 30);
    sb.set_maximum_value(35);
    assert_eq!(sb.get_value(), 30);
    assert_eq!(values(&e, &sb), vec![30]);
    // Negative ranges and deltas become 0.
    sb.set_visible_range(-3);
    sb.set_page_overlap_range(-1);
    sb.set_increment_delta(-2);
    assert_eq!((sb.get_visible_range(), sb.get_page_overlap_range(), sb.get_increment_delta()), (0, 0, 0));
}

#[test]
fn orientation_one_is_ignored() {
    let _e = env();
    let sb = WinScrollbar2::new();
    assert!(sb.set_orientation(0));
    assert_eq!(sb.get_orientation(), 0);
    // `cmpl $0x1` returns before storing: a horizontal bar stays horizontal.
    assert!(sb.set_orientation(1));
    assert_eq!(sb.get_orientation(), 0);
    // Other values are stored as a byte.
    sb.set_orientation(2);
    assert_eq!(sb.get_orientation(), 2);
    sb.set_orientation(0x103);
    assert_eq!(sb.get_orientation(), 3);
}

#[test]
fn part_picking_and_thumb_geometry() {
    let e = env();
    let sb = vertical(&e);
    assert_eq!((sb.get_w(), sb.get_h()), (18, 200));
    // Track 200 - 2 * 18 = 164; thumb 10 * 164 / 100 = 16; offset 0.
    assert_eq!(sb.pick_part(5, 5), part::ARROW_PREVIOUS);
    assert_eq!(sb.thumb(), (0, 16));
    assert_eq!(sb.pick_part(5, 18), part::THUMB);
    assert_eq!(sb.pick_part(5, 33), part::THUMB);
    assert_eq!(sb.pick_part(5, 34), part::PAGE_NEXT);
    assert_eq!(sb.pick_part(5, 181), part::PAGE_NEXT);
    assert_eq!(sb.pick_part(5, 182), part::ARROW_NEXT);
    assert_eq!(sb.pick_part(18, 5), part::NONE);
    assert_eq!(sb.pick_part(5, 200), part::NONE);
    assert_eq!(sb.pick_part(-1, 5), part::NONE);
    // Offset ((45 - 0) * (164 - 16) + 90 / 2) / 90 = 74.
    sb.set_value(45, false);
    assert_eq!(sb.pick_part(5, 50), part::PAGE_PREVIOUS);
    assert_eq!(sb.thumb(), (74, 16));
    assert_eq!(sb.pick_part(5, 92), part::THUMB);
    // The whole range visible: the thumb fills the track.
    sb.set_visible_range(100);
    sb.calc_positions();
    assert_eq!(sb.thumb(), (0, 164));
    // A track of at most two caps + 2: no thumb.
    sb.set_area(100, 50, 118, 96);
    sb.calc_positions();
    assert_eq!(sb.thumb(), (0, 0));
}

#[test]
fn held_arrow_repeats_after_300_then_every_70_ms() {
    let e = env();
    let sb = vertical(&e);
    // The cursor is over the bottom arrow (window y 195) before pressing.
    e.mouse(msg::MOUSE_MOVE, 105, 245, 0);
    assert_eq!(sb.parts(), (part::ARROW_NEXT, part::NONE));
    e.mouse(msg::MOUSE_DOWN_L, 105, 245, 0);
    assert_eq!(sb.parts(), (part::ARROW_NEXT, part::ARROW_NEXT));
    assert_eq!(sb.get_value(), 1);
    assert!(sb.repeat_timer().is_running());
    assert_eq!(sb.repeat_timer().get_period(), 300);
    e.advance(299);
    e.tick();
    assert_eq!(sb.get_value(), 1);
    e.advance(1);
    e.tick();
    // TimerCallback: SetPeriod(70) and the posted repeat message.
    assert_eq!(sb.get_value(), 2);
    assert_eq!(sb.repeat_timer().get_period(), 70);
    e.advance(69);
    e.tick();
    assert_eq!(sb.get_value(), 2);
    e.advance(1);
    e.tick();
    assert_eq!(sb.get_value(), 3);
    e.advance(70);
    e.tick();
    assert_eq!(sb.get_value(), 4);
    // Off the pressed part: the timer fires but DoMessage does nothing.
    e.mouse(msg::MOUSE_MOVE, 105, 150, 0);
    assert_eq!(sb.parts(), (part::PAGE_NEXT, part::ARROW_NEXT));
    e.advance(70);
    e.tick();
    assert_eq!(sb.get_value(), 4);
    e.mouse(msg::MOUSE_MOVE, 105, 245, 0);
    e.advance(70);
    e.tick();
    assert_eq!(sb.get_value(), 5);
    // Mouse up: released, the hovered part picked again, the timer stopped.
    e.mouse(msg::MOUSE_UP_L, 105, 245, 0);
    assert!(e.wm.get_capture().is_none());
    assert_eq!(sb.parts(), (part::ARROW_NEXT, part::NONE));
    assert!(!sb.repeat_timer().is_running());
    e.advance(1000);
    e.tick();
    assert_eq!(sb.get_value(), 5);
    assert_eq!(values(&e, &sb), vec![1, 2, 3, 4, 5]);
}

#[test]
fn track_pages_by_visible_minus_overlap() {
    let e = env();
    let sb = vertical(&e);
    // Window y 100: below the thumb.
    e.mouse(msg::MOUSE_MOVE, 105, 150, 0);
    e.mouse(msg::MOUSE_DOWN_L, 105, 150, 0);
    // 10 - 1 per page.
    assert_eq!(sb.get_value(), 9);
    e.advance(300);
    e.tick();
    assert_eq!(sb.get_value(), 18);
    e.advance(70);
    e.tick();
    assert_eq!(sb.get_value(), 27);
    e.mouse(msg::MOUSE_UP_L, 105, 150, 0);
    // Offset (27 * 148 + 45) / 90 = 44: window y 30 is above the thumb.
    assert_eq!(sb.pick_part(5, 30), part::PAGE_PREVIOUS);
    e.mouse(msg::MOUSE_MOVE, 105, 80, 0);
    e.mouse(msg::MOUSE_DOWN_L, 105, 80, 0);
    assert_eq!(sb.get_value(), 18);
    e.mouse(msg::MOUSE_UP_L, 105, 80, 0);
    // An overlap at least the visible range pages by 1.
    sb.set_page_overlap_range(10);
    e.mouse(msg::MOUSE_DOWN_L, 105, 230, 0);
    assert_eq!(sb.get_value(), 19);
    e.mouse(msg::MOUSE_UP_L, 105, 230, 0);
    // The top arrow by the increment delta.
    sb.set_increment_delta(5);
    e.mouse(msg::MOUSE_MOVE, 105, 55, 0);
    e.mouse(msg::MOUSE_DOWN_L, 105, 55, 0);
    assert_eq!(sb.get_value(), 14);
    e.mouse(msg::MOUSE_UP_L, 105, 55, 0);
}

#[test]
fn thumb_drag_ignores_the_minimum() {
    let e = env();
    let sb = vertical(&e);
    // Grab the thumb 2 pixels into it (window y 20, offset 0).
    e.mouse(msg::MOUSE_MOVE, 105, 70, 0);
    assert_eq!(sb.parts().0, part::THUMB);
    e.mouse(msg::MOUSE_DOWN_L, 105, 70, 0);
    assert_eq!(sb.parts().1, part::THUMB);
    assert!(!sb.repeat_timer().is_running());
    // (94 - 20) * (100 - 10) / (200 - 16 - 36) = 45.
    e.mouse(msg::MOUSE_MOVE, 105, 144, 0);
    assert_eq!(sb.get_value(), 45);
    // The hovered part is not updated while dragging.
    assert_eq!(sb.parts(), (part::THUMB, part::THUMB));
    e.mouse(msg::MOUSE_MOVE, 105, 600, 0);
    assert_eq!(sb.get_value(), 90);
    e.mouse(msg::MOUSE_UP_L, 105, 600, 0);
    assert_eq!(sb.parts(), (part::NONE, part::NONE));
    assert_eq!(values(&e, &sb), vec![45, 90]);
    // With a minimum of 10 (thumb 18 long) the same drag gives
    // (94 - 20) * 80 / 146 = 40, not 10 + 40.
    sb.set_minimum_value(10);
    sb.set_value(10, false);
    sb.calc_positions();
    assert_eq!(sb.thumb().0, 0);
    e.mouse(msg::MOUSE_MOVE, 105, 70, 0);
    e.mouse(msg::MOUSE_DOWN_L, 105, 70, 0);
    e.mouse(msg::MOUSE_MOVE, 105, 144, 0);
    assert_eq!(sb.get_value(), 40);
    e.mouse(msg::MOUSE_UP_L, 105, 144, 0);
}

#[test]
fn mouse_exit_forgets_the_hovered_part_unless_capturing() {
    let e = env();
    let sb = vertical(&e);
    e.mouse(msg::MOUSE_MOVE, 105, 150, 0);
    assert_eq!(sb.parts().0, part::PAGE_NEXT);
    assert!(!sb.on_mouse_exit(None));
    assert_eq!(sb.parts().0, part::NONE);
    e.mouse(msg::MOUSE_MOVE, 105, 150, 0);
    e.mouse(msg::MOUSE_DOWN_L, 105, 150, 0);
    sb.on_mouse_exit(None);
    assert_eq!(sb.parts().0, part::PAGE_NEXT);
    e.mouse(msg::MOUSE_UP_L, 105, 150, 0);
}

fn raised(rect: (i32, i32, i32, i32), base: &str, first: &str, second: &str) -> Vec<String> {
    let (l, t, r, b) = rect;
    vec![
        format!("SetColor({base})"),
        format!("Fill({l},{t},{r},{b})"),
        format!("SetColor({first})"),
        format!("Fill({l},{t},{r},{})", t + 1),
        format!("Fill({l},{t},{},{b})", l + 1),
        format!("SetColor({second})"),
        format!("Fill({},{},{r},{b})", l + 1, b - 1),
        format!("Fill({},{},{r},{b})", r - 1, t + 1),
    ]
}

#[test]
fn flat_paint_sequence() {
    let e = env();
    let sb = vertical(&e);
    e.take_log();
    sb.on_paint();
    // DrawRaisedRect(0xFFC8C8FF, raised): +56 / -56 per component.
    let normal = |r| raised(r, "0xffc8c8ff", "0xffffffff", "0xff9090c7");
    let mut want = Vec::new();
    want.extend(normal((0, 182, 18, 200)));
    want.extend(normal((0, 0, 18, 18)));
    want.push("SetColor(0xff646482)".to_string());
    want.push("Draw(6,[9.0, 4.0, 4.0, 14.0, 14.0, 14.0])".to_string());
    want.push("Draw(6,[9.0, 196.0, 14.0, 186.0, 4.0, 186.0])".to_string());
    want.push("SetColor(0xff9696be)".to_string());
    want.push("Fill(0,18,18,182)".to_string());
    want.extend(normal((0, 18, 18, 34)));
    assert_eq!(e.take_log(), want);
    // Hovered top arrow, then pressed (sunken: -56 / +56).
    e.mouse(msg::MOUSE_MOVE, 105, 55, 0);
    e.take_log();
    sb.on_paint();
    let log = e.take_log();
    assert_eq!(log[..8], normal((0, 182, 18, 200))[..]);
    assert_eq!(log[8..16], raised((0, 0, 18, 18), "0xffdcdcff", "0xffffffff", "0xffa4a4c7")[..]);
    e.mouse(msg::MOUSE_DOWN_L, 105, 55, 0);
    e.take_log();
    sb.on_paint();
    let log = e.take_log();
    assert_eq!(log[8..16], raised((0, 0, 18, 18), "0xffb4b4ff", "0xff7c7cc7", "0xffececff")[..]);
    e.mouse(msg::MOUSE_UP_L, 105, 55, 0);
    // Disabled: grey arrows, a flat grey thumb.
    sb.set_flag(ENABLED, false);
    e.take_log();
    sb.on_paint();
    let log = e.take_log();
    assert_eq!(log[0], "SetColor(0xff808080)");
    assert_eq!(log[log.len() - 2..], ["SetColor(0xffbebebe)".to_string(), "Fill(0,18,18,34)".to_string()]);
    assert_eq!(flat::THUMB_DISABLED, 0xFFBE_BEBE);
}

#[test]
fn flat_horizontal_highlights_the_opposite_arrow() {
    let e = env();
    let sb = WinScrollbar2::new();
    sb.set_orientation(0);
    let w: WinRef = sb.clone();
    e.add(&w, 100, 50, 300, 90);
    assert_eq!((sb.get_w(), sb.get_h()), (200, 18));
    // The left arrow is ARROW_PREVIOUS for PickPart...
    e.mouse(msg::MOUSE_MOVE, 105, 55, 0);
    assert_eq!(sb.parts().0, part::ARROW_PREVIOUS);
    e.take_log();
    sb.on_paint();
    let log = e.take_log();
    // ... but Paint's ARROW_PREVIOUS rectangle is the right arrow.
    assert_eq!(log[..8], raised((0, 0, 18, 18), "0xffc8c8ff", "0xffffffff", "0xff9090c7")[..]);
    assert_eq!(log[8..10], ["SetColor(0xffdcdcff)".to_string(), "Fill(182,0,200,18)".to_string()]);
}

#[test]
fn image_paint_vertical() {
    let e = env();
    let sb = vertical(&e);
    sb.set_arrows_image(Some(buffer(72, 36)));
    sb.set_container_image(Some(buffer(18, 40)));
    sb.set_thumb_image(Some(buffer(72, 16)));
    e.take_log();
    sb.on_paint();
    assert_eq!(sb.image_metrics(), (18, 10, 4));
    assert_eq!(sb.thumb(), (0, 16));
    assert_eq!(
        e.take_log(),
        vec![
            // Arrows: the "at rest" column (q = 18).
            "Blt(18,0,36,18 -> 0,0,18,18)",
            "Blt(18,18,36,36 -> 0,182,18,200)",
            // Container: caps of 10, the middle tiled.
            "Blt(0,0,18,10 -> 0,18,18,28)",
            "Blt(0,30,18,40 -> 0,172,18,182)",
            "BltTiled(0,10,18,30 -> 0,28,18,172)",
            // Thumb: caps of 4 at offset 0 + 18.
            "Blt(18,0,36,4 -> 0,18,18,22)",
            "Blt(18,12,36,16 -> 0,30,18,34)",
            "BltTiled(18,4,36,12 -> 0,22,18,30)",
        ]
    );
    // Hovered and pressed bottom arrow: columns 2q, then 3q.
    e.mouse(msg::MOUSE_MOVE, 105, 245, 0);
    e.take_log();
    sb.on_paint();
    assert_eq!(e.take_log()[1], "Blt(36,18,54,36 -> 0,182,18,200)");
    e.mouse(msg::MOUSE_DOWN_L, 105, 245, 0);
    e.take_log();
    sb.on_paint();
    assert_eq!(e.take_log()[1], "Blt(54,18,72,36 -> 0,182,18,200)");
    e.mouse(msg::MOUSE_UP_L, 105, 245, 0);
    // Disabled: column 0 everywhere.
    sb.set_flag(ENABLED, false);
    e.take_log();
    sb.on_paint();
    let log = e.take_log();
    assert_eq!(log[0], "Blt(0,0,18,18 -> 0,0,18,18)");
    assert!(log[5].starts_with("Blt(0,0,18,4 ->"));
}

#[test]
fn image_paint_horizontal() {
    let e = env();
    let sb = WinScrollbar2::new();
    sb.set_orientation(0);
    sb.set_arrows_image(Some(buffer(36, 72)));
    sb.set_container_image(Some(buffer(40, 18)));
    sb.set_thumb_image(Some(buffer(16, 72)));
    let w: WinRef = sb.clone();
    e.add(&w, 100, 50, 300, 90);
    sb.set_maximum_value(100);
    sb.set_visible_range(10);
    assert_eq!(sb.get_minimum_size(), (56, 18));
    assert_eq!((sb.get_w(), sb.get_h()), (200, 18));
    e.take_log();
    sb.on_paint();
    assert_eq!(
        e.take_log(),
        vec![
            "Blt(0,18,18,36 -> 0,0,18,18)",
            "Blt(18,18,36,36 -> 182,0,200,18)",
            "Blt(0,0,10,18 -> 18,0,28,18)",
            "Blt(30,0,40,18 -> 172,0,182,18)",
            "BltTiled(10,0,30,18 -> 28,0,172,18)",
            "Blt(0,18,4,36 -> 18,0,22,18)",
            "Blt(12,18,16,36 -> 30,0,34,18)",
            "BltTiled(4,18,12,36 -> 22,0,30,18)",
        ]
    );
    // Hovered thumb: row 2q.
    e.mouse(msg::MOUSE_MOVE, 125, 55, 0);
    assert_eq!(sb.parts().0, part::THUMB);
    e.take_log();
    sb.on_paint();
    assert_eq!(e.take_log()[5], "Blt(0,36,4,54 -> 18,0,22,18)");
}
