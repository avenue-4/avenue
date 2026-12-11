mod value_common;

use std::rc::Rc;

use av_win::com;
use av_win::controls::slider::{self, SliderClass, WinSlider, WinSliderInterface, as_slider};
use av_win::controls::value_support as vs;
use av_win::flags::{ACCEPT_FOCUS, DEFAULT_FLAGS};
use av_win::ids;
use av_win::message::{Message, msg};
use av_win::win::{WinInterface, WinRef};
use framework::math::Rect;
use framework::variant::VariantValue;
use value_common::*;

#[test]
fn constants_match_the_decompile() {
    // Registers the slider class ID (556945928) with the COM director, along with the factory function that creates new slider objects.
    assert_eq!(slider::CLSID_GZWIN_SLIDER, 556945928);
    // The slider interface ID is 0x21325207, which is matched when a query asks for the slider interface.
    assert_eq!(slider::IID_IGZWINSLIDER, 0x2132_5207);
    assert_eq!(slider::IID_IGZWINSLIDER, 556945927);
    // SetValue / SetPercentage: `movl $0x887113a3, %ecx`; OnMouseUpL: 0x887113a4.
    assert_eq!(slider::NOTIFY_VALUE_CHANGED.cast_signed(), -2005855325);
    assert_eq!(slider::NOTIFY_VALUE_FINAL.cast_signed(), -2005855324);
    // Setting a null image falls back to the default 16x16 rectangle at the origin, (0, 0, 16, 16).
    assert_eq!(slider::DEFAULT_IMAGE_RECT, Rect::new(0, 0, 16, 16));
}

#[test]
fn ctor_defaults() {
    let _e = env();
    let s = WinSlider::new();
    // ctor: f158 = 2, f160 = 32, f15c = 0, `andb $0x7f, 0x141`, SetArea(0, 0, 32, 96).
    assert_eq!(s.get_direction(), slider::direction::VERTICAL);
    assert_eq!(s.get_minimum_value(), 0);
    assert_eq!(s.get_maximum_value(), 32);
    assert_eq!(s.get_area(), Rect::new(0, 0, 32, 96));
    assert_eq!(s.win.flags(), DEFAULT_FLAGS & !ACCEPT_FOCUS);
    // The ctor's SetArea ran CalculateAllMetrics: vertical, thumb = GetW()
    // = 32, track from 96 - 32 down to 0, 0 % at the bottom.
    assert_eq!(s.track(), (64, 64, 0));
    assert_eq!(s.thumb_rect(), Rect::new(0, 64, 32, 96));
    assert_eq!(s.get_value(), 0);
    assert!(s.query_interface(slider::IID_IGZWINSLIDER));
    assert!(s.query_interface(ids::IID_IGZWIN));
    assert!(!s.query_interface(ids::IID_IGZWINSCROLLBAR));
}

#[test]
fn registered_factory_creates_a_slider() {
    let _e = env();
    let w = com::create_window(slider::CLSID_GZWIN_SLIDER).expect("factory");
    assert!(as_slider(&*w).is_some());
    assert_eq!(as_slider(&*w).unwrap().get_maximum_value(), 32);
}

#[test]
fn value_clamping_and_rounding() {
    let e = env();
    let s = WinSlider::new();
    let w: WinRef = s.clone();
    e.add(&w, 0, 0, 32, 96);
    s.set_id(5);
    s.set_minimum_value(0);
    s.set_maximum_value(10);
    e.parent.clear();
    // SetValue: percentage = (v - min) / (max - min); GetValue rounds with +0.5.
    assert!(s.set_value(3));
    assert_eq!(s.percentage(), 3.0f32 / 10.0);
    assert_eq!(s.get_value(), 3);
    // Vertical thumb: track_start - (int)((start - end) * pct) = 64 - (int)19.2.
    assert_eq!(s.track(), (64, 45, 0));
    // Same value: refused, no notification.
    assert!(!s.set_value(3));
    // Clamped to the maximum, then to the minimum.
    assert!(s.set_value(25));
    assert_eq!(s.get_value(), 10);
    assert!(s.set_value(-4));
    assert_eq!(s.get_value(), 0);
    assert_eq!(e.parent.commands(), vec![(slider::NOTIFY_VALUE_CHANGED, 5); 3]);
    // SetPercentage clamps with maxss/minss; NaN passes through and GetValue
    // converts it to 0x80000000.
    assert!(s.set_percentage(1.5));
    assert_eq!(s.percentage(), 1.0);
    assert!(s.set_percentage(-2.0));
    assert_eq!(s.percentage(), 0.0);
    assert!(!s.set_percentage(0.0));
    assert!(s.set_percentage(f32::NAN));
    assert!(s.percentage().is_nan());
    assert_eq!(s.get_value(), i32::MIN);
}

#[test]
fn equal_min_and_max_pin_the_thumb_to_the_track_start() {
    let _e = env();
    let s = WinSlider::new();
    s.set_minimum_value(4);
    s.set_maximum_value(4);
    s.set_percentage(0.5);
    // CalculateThumbPosition: max == min → thumb at track_start.
    assert_eq!(s.track().1, s.track().0);
    // GetValue: 0 * pct + 0.5 → 0, + min.
    assert_eq!(s.get_value(), 4);
}

#[test]
fn drag_sends_changes_then_the_final_notification() {
    let e = env();
    let s = WinSlider::new();
    s.set_direction(slider::direction::HORIZONTAL);
    let w: WinRef = s.clone();
    e.add(&w, 10, 10, 110, 30);
    s.set_id(77);
    // Horizontal: thumb = GetH() = 20; track 0 .. 100 - 20 = 80.
    assert_eq!(s.track(), (0, 0, 80));
    e.parent.clear();
    // Window x 50: pos = 50 - 20 / 2 = 40 → 40 / 80.
    e.mouse(msg::MOUSE_DOWN_L, 60, 20, 0);
    assert_eq!(s.percentage(), 0.5);
    assert_eq!(e.wm.get_capture().map(|c| c.win().handle()), Some(s.win.handle()));
    e.mouse(msg::MOUSE_MOVE, 80, 20, 0);
    assert_eq!(s.percentage(), 0.75);
    // Clamped to the track end.
    e.mouse(msg::MOUSE_MOVE, 400, 20, 0);
    assert_eq!(s.percentage(), 1.0);
    e.mouse(msg::MOUSE_UP_L, 400, 20, 0);
    assert!(e.wm.get_capture().is_none());
    let c = slider::NOTIFY_VALUE_CHANGED;
    assert_eq!(e.parent.commands(), vec![(c, 77), (c, 77), (c, 77), (slider::NOTIFY_VALUE_FINAL, 77)]);
    assert_eq!(s.get_value(), 32);
    // Without the capture a move does nothing.
    e.parent.clear();
    e.mouse(msg::MOUSE_MOVE, 30, 20, 0);
    assert_eq!(s.percentage(), 1.0);
    assert!(e.parent.commands().is_empty());
}

#[test]
fn keys_go_to_the_notification_target() {
    let e = env();
    let s = WinSlider::new();
    let w: WinRef = s.clone();
    e.add(&w, 0, 0, 32, 96);
    e.parent.clear();
    let mut m = Message::key(msg::KEY_DOWN, 65, 2, 1);
    s.do_message(&mut m);
    let mut m = Message::key(msg::KEY_UP, 66, 1, 1);
    s.do_message(&mut m);
    assert_eq!(e.parent.of_type(msg::KEY_DOWN), vec![(65, 2, 0)]);
    assert_eq!(e.parent.of_type(msg::KEY_UP), vec![(66, 1, 0)]);
}

#[test]
fn flat_paint_sequence() {
    let e = env();
    let s = WinSlider::new();
    let w: WinRef = s.clone();
    e.add(&w, 20, 30, 52, 126);
    s.set_fill_color_rgb(0x0033_6699);
    e.take_log();
    s.on_paint();
    // slider_paint_flat: SetColor(fill), Fill(area), SetColor(~fill),
    // Line(W/2, inset, right - W/2, bottom - 1 - inset), Fill(thumb).
    assert_eq!(
        e.take_log(),
        vec!["SetColor(0x336699)", "Fill(0,0,32,96)", "SetColor(0xffcc9966)", "Line(16,0,16,95)", "Fill(0,64,32,96)",]
    );
    s.set_direction(slider::direction::HORIZONTAL);
    s.set_area(20, 30, 120, 50);
    e.take_log();
    s.on_paint();
    let log = e.take_log();
    // Horizontal line at GetH() / 2.
    assert_eq!(log[3], "Line(0,10,100,10)");
    assert_eq!(log[4], "Fill(0,0,20,20)");
}

#[test]
fn image_cells_and_bitmap_paint_sequence() {
    let e = env();
    let s = WinSlider::new();
    s.set_direction(slider::direction::HORIZONTAL);
    let w: WinRef = s.clone();
    e.add(&w, 0, 0, 100, 40);
    let img = buffer(64, 16);
    assert!(s.set_image(Some(img.clone()), None));
    // Direction 1: a quarter of the width; SetH(height - top).
    assert_eq!(s.image_rect(), Rect::new(0, 0, 16, 16));
    assert_eq!(s.get_area(), Rect::new(0, 0, 100, 16));
    assert_eq!((s.get_thumb_width(), s.get_thumb_height()), (16, 16));
    assert_eq!(s.track(), (0, 0, 84));
    e.take_log();
    s.on_paint();
    // slider_paint_bmp: start cap, tiled track, end cap, thumb (cells 0..3).
    assert_eq!(
        e.take_log(),
        vec![
            "Blt(0,0,16,16 -> 0,0,16,16)",
            "BltTiled(16,0,32,16 -> 16,0,84,16)",
            "Blt(32,0,48,16 -> 84,0,100,16)",
            "Blt(48,0,64,16 -> 0,0,16,16)",
        ]
    );
    let (got, rect) = s.get_image();
    assert!(Rc::ptr_eq(&got.unwrap(), &img));
    assert_eq!(rect, Rect::new(0, 0, 16, 16));
    // A rect with an origin keeps the origin in the cell but not in the
    // extent (`SetH(f1a4 - f19c)` with f1a4 = height).
    assert!(s.set_image(Some(img.clone()), Some(&Rect::new(8, 4, 72, 20))));
    assert_eq!(s.image_rect(), Rect::new(8, 4, 16, 16));
    assert_eq!(s.get_h(), 12);
    // A null image resets the cell to {0, 0, 16, 16}.
    assert!(s.set_image(None, None));
    assert_eq!(s.image_rect(), Rect::new(0, 0, 16, 16));
    // Any other direction: false (the image is still taken).
    s.set_direction(0);
    assert!(!s.set_image(Some(img.clone()), None));
    assert!(s.get_image().0.is_some());
}

#[test]
fn vertical_image_cells() {
    let e = env();
    let s = WinSlider::new();
    let w: WinRef = s.clone();
    e.add(&w, 0, 0, 40, 100);
    let img = buffer(16, 64);
    assert!(s.set_image(Some(img), None));
    // Direction 2: a quarter of the height; SetW(width - left).
    assert_eq!(s.image_rect(), Rect::new(0, 0, 16, 16));
    assert_eq!(s.get_w(), 16);
    // Track from 100 - 16 down to 0.
    assert_eq!(s.track(), (84, 84, 0));
    e.take_log();
    s.on_paint();
    assert_eq!(
        e.take_log(),
        vec![
            "Blt(0,0,16,16 -> 0,0,16,16)",
            "BltTiled(0,16,16,32 -> 0,16,16,84)",
            "Blt(0,32,16,48 -> 0,84,16,100)",
            "Blt(0,48,16,64 -> 0,84,16,100)",
        ]
    );
}

#[test]
fn interpret_properties_applies_range_direction_image_and_value() {
    let e = env();
    let s = WinSlider::new();
    let w: WinRef = s.clone();
    e.add(&w, 0, 0, 32, 96);
    let img = buffer(16, 64);
    let im = img.clone();
    vs::set_buffer_loader(Some(Rc::new(move |g, i| if (g, i) == (0x1a, 0x2b) { Some(im.clone()) } else { None })));
    let params = vec![
        (3072, Some(VariantValue::String("(5,2)".into()))),
        (3073, Some(VariantValue::Uint32(3075))),
        (61462, Some(VariantValue::String("{1a,2b}".into()))),
    ];
    slider::interpret_properties(&w, &params, true);
    assert_eq!((s.get_minimum_value(), s.get_maximum_value()), (2, 5));
    assert_eq!(s.get_direction(), slider::direction::VERTICAL);
    assert!(Rc::ptr_eq(&s.get_image().0.unwrap(), &img));
    let key = s.get_param(slider::props::PARAM_IMAGE_KEY).expect("resource key param");
    assert_eq!(*key.borrow(), VariantValue::ArrayUint8(vec![0xAC, 0xDB, 0x6D, 0x85, 0x1a, 0, 0, 0, 0x2b, 0, 0, 0]));
    let image = s.get_param(vs::PARAM_GZWIN_IMAGE_BASE).expect("image param");
    assert_eq!(*image.borrow(), VariantValue::ArrayUint8(vec![0x1a, 0, 0, 0, 0x2b, 0, 0, 0]));
    // The value is the second pass (`pre` false).
    slider::interpret_properties(&w, &[(1034, Some(VariantValue::Uint32(4)))], true);
    assert_eq!(s.get_value(), 2);
    slider::interpret_properties(&w, &[(1034, Some(VariantValue::Uint32(4)))], false);
    assert_eq!(s.get_value(), 4);
    // Orientation other than 3075 → 1.
    slider::interpret_properties(&w, &[(3073, Some(VariantValue::Uint32(7)))], true);
    assert_eq!(s.get_direction(), slider::direction::HORIZONTAL);
    vs::set_buffer_loader(None);
}

#[test]
fn convert_cursor_position_uses_the_inset() {
    let _e = env();
    let s = WinSlider::new();
    s.set_direction(slider::direction::HORIZONTAL);
    s.set_area(0, 0, 120, 20);
    // (60 - 10 - 0) / (100 - 0 - 0)
    assert_eq!(s.cursor_position_to_percentage(60, 0), 0.5);
}
