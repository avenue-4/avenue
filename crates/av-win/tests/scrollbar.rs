//! Checks how the scrollbar interprets its properties.

mod value_common;

use std::rc::Rc;

use av_win::com;
use av_win::controls::scrollbar::{self, WinScrollbar, WinScrollbarInterface, as_scrollbar, hit, orientation};
use av_win::controls::slider::{self, WinSliderInterface, as_slider};
use av_win::controls::value_support as vs;
use av_win::flags::ACCEPT_FOCUS;
use av_win::ids;
use av_win::message::msg;
use av_win::win::{WinInterface, WinRef};
use framework::math::Rect;
use framework::variant::VariantValue;
use value_common::*;

const CHANGED: u32 = slider::NOTIFY_VALUE_CHANGED;

/// A vertical scrollbar at (100, 50) .. (116, 250) of the recording parent,
/// range 0..100, line size 1, page size 10, ID 9.
fn vertical(e: &Env) -> Rc<WinScrollbar> {
    let sb = WinScrollbar::new();
    let w: WinRef = sb.clone();
    e.add(&w, 100, 50, 116, 250);
    sb.set_id(9);
    sb.set_min_max(0, 100);
    sb.set_line_size(1);
    sb.set_page_size(10);
    e.parent.clear();
    sb
}

#[test]
fn constants_match_the_decompile() {
    // Registers the scrollbar class ID `1630689838` with the COM director, mapped to its object constructor.
    assert_eq!(scrollbar::CLSID_GZWIN_SCROLLBAR, 1630689838);
    // Interface query for the scrollbar accepts the scrollbar interface ID `0x61325a2d`; any other ID is handled by the slider's query logic.
    assert_eq!(scrollbar::IID_IGZWINSCROLLBAR, 0x6132_5A2D);
    // Paint: `cmpl $0xc9, %eax` / `jb`.
    assert_eq!(scrollbar::REPEAT_MS, 0xC9);
    // SetImage: `imulq $0x2aaaaaab` + `sarq $0x21`, a signed division by 12.
    assert_eq!(scrollbar::IMAGE_CELLS, 12);
}

#[test]
fn ctor_defaults_and_interfaces() {
    let _e = env();
    let sb = WinScrollbar::new();
    // The slider ctor: direction 2, range 0..32, area 0, 0, 32, 96.
    assert_eq!(sb.get_orientation(), orientation::VERTICAL);
    assert_eq!(sb.get_min_max(), (0, 32));
    assert_eq!(sb.get_area(), Rect::new(0, 0, 32, 96));
    // WinScrollbar ctor: f1b0 = f1b4 = max - min, f174 = 0, f1d4 = 1.
    assert_eq!(sb.get_line_and_page_count(), (32, 32));
    assert_eq!(sb.pressed_part(), hit::NONE);
    assert!(sb.is_over_pressed_part());
    assert!(!sb.get_flag(ACCEPT_FOCUS));
    // The slider ctor's SetArea ran the slider's CalculateAllMetrics (the
    // scrollbar vtable is not in place yet): the track runs from the bottom.
    assert_eq!(sb.slider.track(), (64, 64, 0));
    // A later SetArea runs the scrollbar's: between the buttons.
    sb.set_area(0, 0, 32, 160);
    assert_eq!(sb.slider.track(), (32, 32, 96));
    // The interface lookup: scrollbar, slider and Window.
    assert!(sb.query_interface(scrollbar::IID_IGZWINSCROLLBAR));
    assert!(sb.query_interface(slider::IID_IGZWINSLIDER));
    assert!(sb.query_interface(ids::IID_IGZWIN));
    assert!(!sb.query_interface(ids::IID_IGZWINSCROLLBAR2));
    let w: WinRef = sb.clone();
    assert!(as_scrollbar(&*w).is_some());
    let s = as_slider(&*w).expect("slider interface");
    assert_eq!(s.get_maximum_value(), 32);
    // The registered factory.
    let made = com::create_window(scrollbar::CLSID_GZWIN_SCROLLBAR).expect("factory");
    assert!(as_scrollbar(&*made).is_some());
}

#[test]
fn line_and_page_sizes() {
    let e = env();
    let sb = WinScrollbar::new();
    let w: WinRef = sb.clone();
    e.add(&w, 0, 0, 16, 200);
    sb.set_min_max(0, 100);
    // The counts keep the ctor's 32: line size (max - min) / 32, page size
    // (max + 1 - min) / 32.
    assert_eq!((sb.get_line_size(), sb.get_page_size()), (3, 3));
    assert!(sb.set_line_size(1));
    assert!(sb.set_page_size(10));
    assert_eq!(sb.get_line_and_page_count(), (100, 10));
    assert_eq!((sb.get_line_size(), sb.get_page_size()), (1, 10));
    assert!(!sb.set_page_size(0));
    assert!(!sb.set_line_size(0));
    // SetLineSize divides signed (`idivl`) and stores the quotient as the
    // unsigned count; GetLineSize divides unsigned (`divl`).
    assert!(sb.set_line_size(-7));
    assert_eq!(sb.get_line_and_page_count().0, (-14i32).cast_unsigned());
    assert_eq!(sb.get_line_size(), 0);
    // SetLineAndPageCount: 0 lines → max - min, 0 pages → 1.
    sb.set_line_and_page_count(0, 0);
    assert_eq!(sb.get_line_and_page_count(), (100, 1));
    sb.set_line_and_page_count(5, 4);
    assert_eq!(sb.get_line_and_page_count(), (5, 4));
    // GetCurrentLine / GetValueOfGivenLine in floats.
    sb.set_line_and_page_count(100, 10);
    sb.set_value(45);
    assert_eq!(sb.get_current_line(), 44); // 99 * 45 / 100 = 44.55
    assert_eq!(sb.get_current_page(), 4); // 9 * 45 / 100 = 4.05
    assert_eq!(sb.get_value_of_given_line(50), 50); // 100 * 50 / 99 = 50.5
    assert_eq!(sb.get_value_of_given_page(5), 55); // 100 * 5 / 9 = 55.5
    sb.set_line_and_page_count(1, 1);
    assert_eq!(sb.get_current_line(), 0);
    assert_eq!(sb.get_value_of_given_page(3), 0);
}

#[test]
fn orientation_is_normalised() {
    let _e = env();
    let sb = WinScrollbar::new();
    assert!(sb.set_orientation(1));
    assert_eq!(sb.get_orientation(), orientation::HORIZONTAL);
    sb.set_orientation(7);
    assert_eq!(sb.get_orientation(), orientation::NONE);
    assert_eq!(sb.get_direction(), 0);
    sb.set_orientation(2);
    assert_eq!(sb.get_orientation(), orientation::VERTICAL);
    // GetMinMaxInfo: three thumbs along the track, one across.
    sb.set_area(0, 0, 16, 200);
    let mut r = Rect::new(0, 0, 0, 0);
    assert!(sb.get_min_max_info(&mut r));
    assert_eq!(r, Rect::new(16, 48, 16, 0xFFFF));
    sb.set_orientation(1);
    sb.set_area(0, 0, 200, 20);
    assert!(sb.get_min_max_info(&mut r));
    assert_eq!(r, Rect::new(60, 20, 0xFFFF, 20));
    sb.set_orientation(0);
    let mut r2 = Rect::new(1, 2, 3, 4);
    assert!(!sb.get_min_max_info(&mut r2));
    assert_eq!(r2, Rect::new(1, 2, 3, 4));
}

#[test]
fn hit_test_regions() {
    let e = env();
    let sb = vertical(&e);
    // Vertical 16 x 200: buttons 0..16 and 184..200, thumb 16 high at 16
    // (0 % is at the top for the scrollbar).
    assert_eq!(sb.slider.track(), (16, 16, 168));
    let probe = |x: i32, y: i32| {
        let r = sb.cursor_position_hit_test(x, y);
        (r.is_some(), r.unwrap_or(hit::NONE))
    };
    assert_eq!(probe(5, 5), (true, hit::LINE_PREVIOUS));
    assert_eq!(probe(5, 20), (true, hit::THUMB));
    assert_eq!(probe(5, 100), (true, hit::PAGE_NEXT));
    assert_eq!(probe(5, 190), (true, hit::LINE_NEXT));
    assert_eq!(probe(20, 5), (false, hit::NONE));
    assert_eq!(probe(-1, 5), (false, hit::NONE));
    sb.set_value(50);
    // 16 + (int)(152 * 0.5)
    assert_eq!(sb.slider.track().1, 92);
    assert_eq!(probe(5, 50), (true, hit::PAGE_PREVIOUS));
    assert_eq!(probe(5, 100), (true, hit::THUMB));
    assert_eq!(probe(5, 108), (true, hit::PAGE_NEXT));
    // Horizontal 200 x 16.
    sb.set_orientation(1);
    sb.set_area(0, 0, 200, 16);
    assert_eq!(sb.slider.track(), (16, 92, 168));
    assert_eq!(probe(5, 5), (true, hit::LINE_PREVIOUS));
    assert_eq!(probe(50, 5), (true, hit::PAGE_PREVIOUS));
    assert_eq!(probe(100, 5), (true, hit::THUMB));
    assert_eq!(probe(150, 5), (true, hit::PAGE_NEXT));
    assert_eq!(probe(190, 5), (true, hit::LINE_NEXT));
}

#[test]
fn held_line_button_repeats_every_201_ms_while_painting() {
    let e = env();
    let sb = vertical(&e);
    // Window (5, 195): the next button.
    e.mouse(msg::MOUSE_DOWN_L, 105, 245, 0);
    assert_eq!(sb.pressed_part(), hit::LINE_NEXT);
    assert_eq!(e.wm.get_capture().map(|c| c.win().handle()), Some(sb.win().handle()));
    assert_eq!(sb.get_value(), 1);
    sb.on_paint();
    e.advance(200);
    sb.on_paint();
    assert_eq!(sb.get_value(), 1);
    e.advance(1);
    sb.on_paint();
    assert_eq!(sb.get_value(), 2);
    e.advance(201);
    sb.on_paint();
    assert_eq!(sb.get_value(), 3);
    // Off the pressed part: no repeat.
    e.mouse(msg::MOUSE_MOVE, 105, 150, 0);
    assert!(!sb.is_over_pressed_part());
    e.advance(300);
    sb.on_paint();
    assert_eq!(sb.get_value(), 3);
    // Back over it: the timer kept running, the next paint moves.
    e.mouse(msg::MOUSE_MOVE, 105, 245, 0);
    assert!(sb.is_over_pressed_part());
    sb.on_paint();
    assert_eq!(sb.get_value(), 4);
    e.mouse(msg::MOUSE_UP_L, 105, 245, 0);
    assert_eq!(sb.pressed_part(), hit::NONE);
    assert!(e.wm.get_capture().is_none());
    e.advance(500);
    sb.on_paint();
    assert_eq!(sb.get_value(), 4);
    // One notification per move, none on mouse up.
    assert_eq!(e.parent.commands(), vec![(CHANGED, 9); 4]);
}

#[test]
fn page_moves_and_clamping() {
    let e = env();
    let sb = vertical(&e);
    sb.set_value(4);
    e.parent.clear();
    // 16 + (int)(152 * 0.04) = 22: the track below the thumb is page next.
    assert_eq!(sb.slider.track().1, 22);
    e.mouse(msg::MOUSE_DOWN_L, 105, 150, 0);
    assert_eq!(sb.pressed_part(), hit::PAGE_NEXT);
    // (max + 1 - min) / pageCount = 101 / 10.
    assert_eq!(sb.get_value(), 14);
    e.advance(201);
    sb.on_paint();
    assert_eq!(sb.get_value(), 24);
    e.mouse(msg::MOUSE_UP_L, 105, 150, 0);
    // 16 + (int)(152 * 0.24) = 52: window y 30 is page previous.
    assert_eq!(sb.slider.track().1, 52);
    e.mouse(msg::MOUSE_DOWN_L, 105, 80, 0);
    assert_eq!(sb.pressed_part(), hit::PAGE_PREVIOUS);
    assert_eq!(sb.get_value(), 14);
    e.mouse(msg::MOUSE_UP_L, 105, 80, 0);
    // Line previous at the minimum: SetValue(-1) differs from GetValue(),
    // is clamped to 0 and still notifies.
    sb.set_value(0);
    e.parent.clear();
    e.mouse(msg::MOUSE_DOWN_L, 105, 55, 0);
    assert_eq!(sb.pressed_part(), hit::LINE_PREVIOUS);
    assert_eq!(sb.get_value(), 0);
    assert_eq!(e.parent.commands(), vec![(CHANGED, 9)]);
    e.mouse(msg::MOUSE_UP_L, 105, 55, 0);
    // A press outside the window (through a direct call) only stores 0.
    assert!(sb.on_mouse_down_l(40, 5, 0));
    assert_eq!(sb.pressed_part(), hit::NONE);
    assert!(e.wm.get_capture().is_none());
}

#[test]
fn thumb_drag_sets_the_fraction() {
    let e = env();
    let sb = vertical(&e);
    // Window (5, 20): the thumb; no move, no repeat.
    e.mouse(msg::MOUSE_DOWN_L, 105, 70, 0);
    assert_eq!(sb.pressed_part(), hit::THUMB);
    e.advance(1000);
    sb.on_paint();
    assert_eq!(sb.get_value(), 0);
    assert!(e.parent.commands().is_empty());
    // y 92 - 16 / 2 = 84: (84 - 16) / 152.
    e.mouse(msg::MOUSE_MOVE, 105, 142, 0);
    assert_eq!(sb.slider.percentage(), 68.0f32 / 152.0);
    assert_eq!(sb.get_value(), 45);
    // Clamped to the track end.
    e.mouse(msg::MOUSE_MOVE, 105, 550, 0);
    assert_eq!(sb.slider.percentage(), 1.0);
    // Mouse up: the same fraction, no notification; no final notification.
    e.mouse(msg::MOUSE_UP_L, 105, 550, 0);
    assert_eq!(sb.get_value(), 100);
    assert_eq!(e.parent.commands(), vec![(CHANGED, 9); 2]);
}

#[test]
fn flat_paint_sequences() {
    let e = env();
    let sb = vertical(&e);
    sb.set_fill_color_rgb(0x0033_6699);
    sb.set_value(50);
    e.take_log();
    sb.on_paint();
    // scrollbar_paint_flat (vertical): top button, inverted track, bottom
    // button, thumb at its top.
    assert_eq!(
        e.take_log(),
        vec![
            "SetColor(0x336699)",
            "Fill(0,0,16,16)",
            "SetColor(0xffcc9966)",
            "Fill(0,16,16,184)",
            "SetColor(0x336699)",
            "Fill(0,184,16,200)",
            "Fill(0,92,16,108)",
        ]
    );
    sb.set_orientation(1);
    sb.set_area(100, 50, 300, 66);
    e.take_log();
    sb.on_paint();
    assert_eq!(
        e.take_log(),
        vec![
            "SetColor(0x336699)",
            "Fill(0,0,16,16)",
            "SetColor(0xffcc9966)",
            "Fill(16,0,184,16)",
            "SetColor(0x336699)",
            "Fill(184,0,200,16)",
            "Fill(92,0,108,16)",
        ]
    );
}

#[test]
fn image_cells_and_bitmap_paint() {
    let e = env();
    let sb = WinScrollbar::new();
    sb.set_orientation(1);
    let w: WinRef = sb.clone();
    e.add(&w, 100, 50, 300, 90);
    let img = buffer(192, 16);
    // Through the slider interface: the scrollbar's SetImage.
    let s: &dyn WinSliderInterface = &*sb;
    assert!(s.set_image(Some(img.clone()), None));
    // A twelfth of the width; SetH(height).
    assert_eq!(sb.slider.image_rect(), Rect::new(0, 0, 16, 16));
    assert_eq!(sb.get_area(), Rect::new(100, 50, 300, 66));
    assert_eq!(sb.slider.track(), (16, 16, 168));
    e.take_log();
    sb.on_paint();
    assert_eq!(
        e.take_log(),
        vec![
            "Blt(0,0,16,16 -> 0,0,16,16)",
            "BltTiled(48,0,64,16 -> 16,0,184,16)",
            "Blt(64,0,80,16 -> 184,0,200,16)",
            "Blt(32,0,48,16 -> 16,0,32,16)",
        ]
    );
    // Pressed buttons use cells 1 and 5.
    e.mouse(msg::MOUSE_DOWN_L, 105, 55, 0);
    assert_eq!(sb.pressed_part(), hit::LINE_PREVIOUS);
    e.take_log();
    sb.on_paint();
    assert_eq!(e.take_log()[0], "Blt(16,0,32,16 -> 0,0,16,16)");
    e.mouse(msg::MOUSE_UP_L, 105, 55, 0);
    e.mouse(msg::MOUSE_DOWN_L, 295, 55, 0);
    assert_eq!(sb.pressed_part(), hit::LINE_NEXT);
    e.take_log();
    sb.on_paint();
    assert_eq!(e.take_log()[2], "Blt(80,0,96,16 -> 184,0,200,16)");
    e.mouse(msg::MOUSE_UP_L, 295, 55, 0);
    // GetImage: the cell, the image and 0.
    let mut r = Rect::new(0, 0, 0, 0);
    let mut got = None;
    let mut extra = -1;
    assert!(sb.get_image(&mut r, &mut got, &mut extra));
    assert_eq!((r, extra), (Rect::new(0, 0, 16, 16), 0));
    assert!(Rc::ptr_eq(&got.unwrap(), &img));
    // ImageSetup with a rect: the cell keeps its origin, SetH(bottom - top).
    assert!(sb.image_setup(&Rect::new(0, 16, 192, 40), Some(img.clone()), 0));
    assert_eq!(sb.slider.image_rect(), Rect::new(0, 16, 16, 40));
    assert_eq!(sb.get_h(), 24);
    // A null image clears it and returns true; the cell is left alone.
    assert!(sb.image_setup(&Rect::new(0, 0, 0, 0), None, 0));
    let mut got = None;
    assert!(!sb.get_image(&mut r, &mut got, &mut extra));
    assert_eq!(r, Rect::new(0, 16, 16, 40));
    // Any orientation but 1 and 2: false, the image is kept.
    sb.set_orientation(0);
    assert!(!sb.image_setup(&Rect::new(0, 0, 192, 16), Some(img.clone()), 0));
    assert!(sb.get_image(&mut r, &mut got, &mut extra));
}

#[test]
fn vertical_image_uses_the_second_half_of_the_strip() {
    let e = env();
    let sb = WinScrollbar::new();
    let w: WinRef = sb.clone();
    e.add(&w, 0, 0, 30, 200);
    let img = buffer(192, 16);
    assert!(sb.image_setup(&img.get_buffer_area(), Some(img.clone()), 0));
    // SetW(cell), the cell moved by 6 cells.
    assert_eq!(sb.slider.image_rect(), Rect::new(96, 0, 112, 16));
    assert_eq!(sb.get_area(), Rect::new(0, 0, 16, 200));
    e.take_log();
    sb.on_paint();
    assert_eq!(
        e.take_log(),
        vec![
            "Blt(96,0,112,16 -> 0,0,16,16)",
            "BltTiled(144,0,160,16 -> 0,16,16,184)",
            "Blt(160,0,176,16 -> 0,184,16,200)",
            "Blt(128,0,144,16 -> 0,16,16,32)",
        ]
    );
}

#[test]
fn interpret_properties() {
    let e = env();
    let sb = WinScrollbar::new();
    let w: WinRef = sb.clone();
    e.add(&w, 0, 0, 16, 200);
    let img = buffer(192, 16);
    let im = img.clone();
    vs::set_buffer_loader(Some(Rc::new(move |g, i| if (g, i) == (0x10, 0x20) { Some(im.clone()) } else { None })));
    let params = vec![
        // Coords are ordered: SetMinMax(20, 100).
        (3072, Some(VariantValue::String("(100,20)".into()))),
        (3073, Some(VariantValue::Uint32(5))),
        (3328, Some(VariantValue::Uint32(10))),
        (3329, Some(VariantValue::Uint32(4))),
        (61462, Some(VariantValue::String("{10,20}".into()))),
        (61464, Some(VariantValue::String("(0,0,192,16)".into()))),
    ];
    scrollbar::interpret_properties(&w, &params, true);
    assert_eq!(sb.get_min_max(), (20, 100));
    // Anything but 3075 is horizontal.
    assert_eq!(sb.get_orientation(), orientation::HORIZONTAL);
    // (100 - 20) / 10 pages, (100 - 20) / 4 lines.
    assert_eq!(sb.get_line_and_page_count(), (20, 8));
    let mut r = Rect::new(0, 0, 0, 0);
    let mut got = None;
    let mut extra = 0;
    assert!(sb.get_image(&mut r, &mut got, &mut extra));
    assert!(Rc::ptr_eq(&got.unwrap(), &img));
    assert_eq!(r, Rect::new(0, 0, 16, 16));
    let key = sb.get_param(slider::props::PARAM_IMAGE_KEY).expect("resource key");
    assert_eq!(*key.borrow(), VariantValue::ArrayUint8(vec![0xAC, 0xDB, 0x6D, 0x85, 0x10, 0, 0, 0, 0x20, 0, 0, 0]));
    // The counts property and a missing image (the params are still set).
    let params = vec![
        (3073, Some(VariantValue::Uint32(3075))),
        (3330, Some(VariantValue::String("(7,3)".into()))),
        (61462, Some(VariantValue::String("{99,98}".into()))),
    ];
    scrollbar::interpret_properties(&w, &params, true);
    assert_eq!(sb.get_orientation(), orientation::VERTICAL);
    assert_eq!(sb.get_line_and_page_count(), (7, 3));
    let image = sb.get_param(vs::PARAM_GZWIN_IMAGE_BASE).expect("image param");
    assert_eq!(*image.borrow(), VariantValue::ArrayUint8(vec![0x99, 0, 0, 0, 0x98, 0, 0, 0]));
    // The value (sint32) in the second pass, clamped by SetValue.
    scrollbar::interpret_properties(&w, &[(1034, Some(VariantValue::Uint32(60)))], true);
    assert_eq!(sb.get_value(), 20);
    scrollbar::interpret_properties(&w, &[(1034, Some(VariantValue::Uint32(60)))], false);
    assert_eq!(sb.get_value(), 60);
    scrollbar::interpret_properties(&w, &[(1034, Some(VariantValue::Uint32((-5i32).cast_unsigned())))], false);
    assert_eq!(sb.get_value(), 20);
}
