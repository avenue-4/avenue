mod value_common;

use std::cell::Cell;
use std::rc::Rc;

use av_win::com;
use av_win::controls::spinner::{
    self, WinSpinner, WinSpinnerInterface, as_spinner, flag, font_color, mouse_pos, spinner_type,
};
use av_win::controls::value_support::{self as vs, LanguageUtility};
use av_win::ctrl_mgr::sys;
use av_win::draw::FontInterface;
use av_win::flags::ENABLED;
use av_win::ids;
use av_win::message::{Message, msg, vk};
use av_win::testing::MonoFont;
use av_win::win::{WinInterface, WinRef};
use framework::cast::*;
use framework::math::Rect;
use framework::variant::VariantValue;
use value_common::*;

const VALUE_MSG: u32 = spinner::MSG_VALUE_CHANGED;

/// The `{1747482313, ID, value, 0}` messages as values (checking the ID).
fn values(e: &Env, id: u32) -> Vec<i64> {
    e.parent
        .of_type(VALUE_MSG)
        .into_iter()
        .map(|(p1, p2, p3)| {
            assert_eq!((p1, p3), (u64::from(id), 0));
            p2.cast_signed()
        })
        .collect()
}

/// A buttons-only spinner at (100, 50) .. (116, 82): two 16 x 16 buttons,
/// range 0..100, ID 3.
fn buttons(e: &Env) -> Rc<WinSpinner> {
    let sp = WinSpinner::new();
    let w: WinRef = sp.clone();
    e.add(&w, 100, 50, 116, 82);
    sp.set_id(3);
    sp.set_min_max(0, 100);
    e.parent.clear();
    sp
}

/// Registers a 6 x 10 monospaced font as the default system font.
fn mono_font() -> Rc<MonoFont> {
    let font = MonoFont::new(6, 10);
    let f: Rc<dyn FontInterface> = font.clone();
    av_win::services::wcm().expect("control manager").set_system_font(sys::FONT_DEFAULT, Some(f));
    font
}

/// A text spinner (type 1) at (100, 50) .. (160, 70) with the mono font.
fn text_spinner(e: &Env) -> (Rc<WinSpinner>, Rc<MonoFont>) {
    let font = mono_font();
    let sp = WinSpinner::new();
    assert!(sp.set_spinner_type(spinner_type::BUTTONS_RIGHT));
    let w: WinRef = sp.clone();
    e.add(&w, 100, 50, 160, 70);
    sp.set_id(4);
    sp.set_min_max(-50, 50);
    e.parent.clear();
    (sp, font)
}

struct Lang;

impl LanguageUtility for Lang {
    fn make_money_string(&self, value: i64, out: &mut String, _symbol: Option<&str>) -> bool {
        *out = format!("money:{value}");
        true
    }
    fn make_number_string(&self, value: i64, out: &mut String) -> bool {
        *out = format!("number:{value}");
        true
    }
}

#[test]
fn constants_match_the_disassembly() {
    // The spinner's class ID is 1630331076, registered alongside its object-creation function.
    assert_eq!(spinner::CLSID_GZWIN_SPINNER, 1630331076);
    // The interface lookup: `cmpl $0x612ce0c3`.
    assert_eq!(spinner::IID_IGZWINSPINNER, 0x612C_E0C3);
    // SetValue: `movl $0x682876c9, %edx` (the message type).
    assert_eq!(spinner::MSG_VALUE_CHANGED, 1747482313);
    // Init: SystemBMP(0x68963ed6).
    assert_eq!(spinner::BMP_BUTTONS, 0x6896_3ED6);
    // OnMouseDownL / OnMouseUpL / OnMouseMove: `movl $0x190, 0x178(%rbx)`.
    assert_eq!(spinner::REPEAT_START_MS, 0x190);
    assert_eq!(spinner::REPEAT_STEP_MS, 50);
    assert_eq!(spinner::COLOR_UNSET, 0xDEAD_BEEF);
}

#[test]
fn ctor_defaults_and_init() {
    let e = env();
    let sp = WinSpinner::new();
    // ctor: f158 = 0x1000, f15c = 0, f178 = 400, f190 = 1, f1a0 = 1754676300,
    // f1a6 = 2, gutters 4 / 1, f1f0 = 16, f1f2 = 8; no SetArea.
    assert!(sp.get_spinner_flag(flag::CAPTION_FROM_VALUE));
    assert_eq!(sp.get_spinner_type(), spinner_type::BUTTONS);
    assert_eq!(sp.repeat_delay(), 400);
    assert_eq!(sp.get_step_size(), 1);
    assert_eq!(sp.get_min_max(), (0, 0));
    assert_eq!(sp.get_font_style(), sys::FONT_DEFAULT as u32);
    assert_eq!(sp.text_alignment(), Some(2));
    assert_eq!(sp.get_gutters(), (4, 1));
    assert_eq!(sp.get_outline_color(0), 0);
    // The font colours end up unset.
    let mut c = 0;
    for i in 0..3 {
        assert!(!sp.get_font_color(i, &mut c));
    }
    assert_eq!(sp.get_area(), Rect::new(0, 0, 0, 0));
    assert!(sp.query_interface(spinner::IID_IGZWINSPINNER));
    assert!(sp.query_interface(ids::IID_IGZWIN));
    assert!(!sp.query_interface(ids::IID_IGZWINSLIDER));
    // Init: no system bitmap, no font for type 0; at least 1 x 1 through
    // SetW (which SetArea grows to the 8 x 8 minimum); the caption "0".
    let w: WinRef = sp.clone();
    let p: WinRef = e.parent.clone();
    assert!(p.child_add(&w));
    assert_eq!(sp.get_area(), Rect::new(0, 0, 8, 8));
    assert_eq!(sp.button_size(), (8, 4));
    assert_eq!(sp.get_caption(), "0");
    let made = com::create_window(spinner::CLSID_GZWIN_SPINNER).expect("factory");
    assert!(as_spinner(&*made).is_some());
}

#[test]
fn set_value_clamps_and_notifies() {
    let e = env();
    let sp = buttons(&e);
    assert!(sp.set_value(5));
    assert_eq!(sp.get_caption(), "5");
    sp.set_value(500);
    assert_eq!(sp.get_value(), 100);
    sp.set_value(-3);
    assert_eq!(sp.get_value(), 0);
    // Unchanged: no message.
    sp.set_value(0);
    assert_eq!(values(&e, 3), vec![5, 100, 0]);
    e.parent.clear();
    // Clamped to the minimum first, so a maximum below it wins.
    sp.set_min_max(10, 5);
    sp.set_value(0);
    assert_eq!(sp.get_value(), 5);
    // Negative values are sign-extended.
    sp.set_min_max(-10, 10);
    sp.set_value(-7);
    assert_eq!(values(&e, 3), vec![5, -7]);
    assert_eq!(sp.get_caption(), "-7");
}

#[test]
fn keys_step_and_forward() {
    let e = env();
    let sp = buttons(&e);
    sp.set_step_size(7);
    assert!(sp.on_key_down(vk::END, 0));
    assert_eq!(sp.get_value(), 100);
    sp.on_key_down(vk::DOWN, 0);
    assert_eq!(sp.get_value(), 93);
    sp.on_key_down(vk::HOME, 0);
    assert_eq!(sp.get_value(), 0);
    sp.on_key_down(vk::UP, 0);
    assert_eq!(sp.get_value(), 7);
    // Other keys go to the notification target (type 5); key up is type 6.
    let mut m = Message::key(msg::KEY_DOWN, 65, 2, 1);
    sp.do_message(&mut m);
    let mut m = Message::key(msg::KEY_UP, vk::UP, 1, 1);
    sp.do_message(&mut m);
    assert_eq!(e.parent.of_type(msg::KEY_DOWN), vec![(65, 2, 0)]);
    assert_eq!(e.parent.of_type(msg::KEY_UP), vec![(u64::from(vk::UP), 1, 0)]);
    assert_eq!(values(&e, 3), vec![100, 93, 0, 7]);
}

#[test]
fn caption_formats() {
    let e = env();
    let sp = buttons(&e);
    sp.set_value(1234);
    assert_eq!(sp.get_caption(), "100");
    sp.set_min_max(0, 5000);
    sp.set_value(1234);
    // Without a language utility the formats fall back to %d.
    sp.set_spinner_flag(flag::NUMBER_FORMAT, true);
    assert_eq!(sp.get_caption(), "1234");
    vs::set_language_utility(Some(Rc::new(Lang)));
    sp.set_spinner_flag(flag::NUMBER_FORMAT, true);
    assert_eq!(sp.get_caption(), "number:1234");
    // 0x4000 and 0x2000 exclude each other.
    sp.set_spinner_flag(flag::MONEY_FORMAT, true);
    assert!(!sp.get_spinner_flag(flag::NUMBER_FORMAT));
    assert_eq!(sp.get_caption(), "money:1234");
    sp.set_spinner_flag(flag::NUMBER_FORMAT, true);
    assert!(!sp.get_spinner_flag(flag::MONEY_FORMAT));
    // Clearing a format refreshes the caption too.
    sp.set_spinner_flag(flag::NUMBER_FORMAT, false);
    assert_eq!(sp.get_caption(), "1234");
    // Without 0x1000 the caption is left alone.
    sp.set_spinner_flag(flag::CAPTION_FROM_VALUE, false);
    sp.set_value(77);
    assert_eq!(sp.get_caption(), "1234");
    sp.set_spinner_flag(flag::CAPTION_FROM_VALUE, true);
    // Setting 0x1000 does not refresh it either.
    assert_eq!(sp.get_caption(), "1234");
    sp.set_value(78);
    assert_eq!(sp.get_caption(), "78");
}

#[test]
fn area_rules() {
    let e = env();
    let sp = buttons(&e);
    // Type 0 without image: at least 8 x 8, buttons as wide as the window
    // and half as high (unsigned shift).
    sp.set_area(0, 0, 4, 6);
    assert_eq!(sp.get_area(), Rect::new(0, 0, 8, 8));
    assert_eq!(sp.button_size(), (8, 4));
    sp.set_area(0, 0, 20, 31);
    assert_eq!(sp.button_size(), (20, 15));
    // Types 1 / 2: at least font + 2 vertical gutters high and 8 + 2
    // horizontal gutters wide; square buttons of half the height, the
    // width kept between 8 and 16.
    sp.set_spinner_type(spinner_type::BUTTONS_RIGHT);
    sp.set_area(0, 0, 10, 40);
    assert_eq!(sp.get_area(), Rect::new(0, 0, 16, 40));
    assert_eq!(sp.button_size(), (16, 20));
    sp.set_area(0, 0, 30, 10);
    assert_eq!(sp.button_size(), (8, 5));
    sp.set_area(0, 0, 30, 1);
    assert_eq!(sp.get_area(), Rect::new(0, 0, 30, 2));
    // With an image (64 x 32: 16 x 16 cells) the buttons keep the image's
    // size: type 1 needs the cell plus the gutters across, two cells high.
    sp.set_button_image(Some(buffer(64, 32)));
    assert_eq!(sp.button_size(), (16, 16));
    sp.set_area(0, 0, 4, 4);
    assert_eq!(sp.get_area(), Rect::new(0, 0, 24, 32));
    sp.set_spinner_type(spinner_type::BUTTONS);
    sp.set_area(0, 0, 4, 4);
    assert_eq!(sp.get_area(), Rect::new(0, 0, 16, 32));
    // SetGutters re-applies the area.
    sp.set_spinner_type(spinner_type::BUTTONS_LEFT);
    sp.set_gutters(10, 1);
    assert_eq!(sp.get_gutters(), (10, 1));
    assert_eq!(sp.get_w(), 36);
    // Unknown types are refused.
    assert!(!sp.set_spinner_type(3));
    assert_eq!(sp.get_spinner_type(), spinner_type::BUTTONS_LEFT);
}

#[test]
fn mouse_positions() {
    let e = env();
    let (sp, _font) = text_spinner(&e);
    assert_eq!(sp.button_size(), (10, 10));
    let pos = |x: i32, y: i32| {
        let c = Cell::new(-1);
        let inside = sp.calc_mouse_pos(&c, x, y);
        (inside, c.get())
    };
    // Type 1: the buttons are the last button width of the window.
    assert_eq!(pos(49, 5), (true, mouse_pos::NONE));
    assert_eq!(pos(50, 5), (true, mouse_pos::UP));
    assert_eq!(pos(50, 9), (true, mouse_pos::UP));
    assert_eq!(pos(50, 10), (true, mouse_pos::DOWN));
    assert_eq!(pos(60, 5), (false, mouse_pos::NONE));
    // Type 2: x up to and including the button width (one pixel past the
    // buttons) counts.
    sp.set_spinner_type(spinner_type::BUTTONS_LEFT);
    assert_eq!(pos(10, 5), (true, mouse_pos::UP));
    assert_eq!(pos(11, 15), (true, mouse_pos::NONE));
    assert_eq!(pos(0, 15), (true, mouse_pos::DOWN));
}

#[test]
fn held_button_repeats_from_gzpaint_and_speeds_up() {
    let e = env();
    let sp = buttons(&e);
    // Entering a button captures the mouse (no press needed).
    e.mouse(msg::MOUSE_MOVE, 105, 55, 0);
    assert_eq!(sp.mouse_positions(), (mouse_pos::NONE, mouse_pos::UP));
    assert_eq!(e.wm.get_capture().map(|c| c.win().handle()), Some(sp.win().handle()));
    e.mouse(msg::MOUSE_DOWN_L, 105, 55, 0);
    assert_eq!(sp.mouse_positions(), (mouse_pos::UP, mouse_pos::UP));
    assert_eq!(sp.get_value(), 1);
    sp.on_paint();
    e.advance(400);
    sp.on_paint();
    // `elapsed > delay`, not >=.
    assert_eq!(sp.get_value(), 1);
    e.advance(1);
    sp.on_paint();
    assert_eq!(sp.get_value(), 2);
    assert_eq!(sp.repeat_delay(), 350);
    let mut expected = 2;
    for delay in [350, 300, 250, 200, 150, 100, 50] {
        e.advance(delay);
        sp.on_paint();
        assert_eq!(sp.get_value(), expected);
        e.advance(1);
        sp.on_paint();
        expected += 1;
        assert_eq!(sp.get_value(), expected);
        // 50 less while above 50.
        assert_eq!(sp.repeat_delay(), if delay > 50 { delay - 50 } else { 50 });
    }
    // Off the button while pressed: no repeat, the delay goes back to 400.
    e.mouse(msg::MOUSE_MOVE, 130, 55, 0);
    assert_eq!(sp.mouse_positions(), (mouse_pos::UP, mouse_pos::NONE));
    assert_eq!(sp.repeat_delay(), 400);
    e.advance(1000);
    sp.on_paint();
    assert_eq!(sp.get_value(), expected);
    // Back on it: the timer kept running.
    e.mouse(msg::MOUSE_MOVE, 105, 55, 0);
    sp.on_paint();
    assert_eq!(sp.get_value(), expected + 1);
    // Mouse up over a button keeps the capture; leaving releases it.
    e.mouse(msg::MOUSE_UP_L, 105, 55, 0);
    assert_eq!(sp.mouse_positions(), (mouse_pos::NONE, mouse_pos::UP));
    assert!(e.wm.get_capture().is_some());
    e.mouse(msg::MOUSE_MOVE, 130, 55, 0);
    assert!(e.wm.get_capture().is_none());
    // The lower button steps down.
    e.mouse(msg::MOUSE_MOVE, 105, 75, 0);
    e.mouse(msg::MOUSE_DOWN_L, 105, 75, 0);
    assert_eq!(sp.get_value(), expected);
    // Losing the capture ends the press.
    vs::release_capture(&*sp);
    assert_eq!(sp.mouse_positions().0, mouse_pos::NONE);
    let v = values(&e, 3);
    assert_eq!(v.len().trunc::<i32>(), expected + 2);
}

#[test]
fn flat_buttons_paint_sequence() {
    let e = env();
    let sp = buttons(&e);
    e.take_log();
    sp.on_paint();
    // DrawRaisedRect in the never-initialised button colour (0 here):
    // up button, then the rest of the window.
    let raised = |l: i32, t: i32, r: i32, b: i32, first: &str, second: &str| -> Vec<String> {
        vec![
            "SetColor(0xff000000)".to_string(),
            format!("Fill({l},{t},{r},{b})"),
            format!("SetColor({first})"),
            format!("Fill({l},{t},{r},{})", t + 1),
            format!("Fill({l},{t},{},{b})", l + 1),
            format!("SetColor({second})"),
            format!("Fill({},{},{r},{b})", l + 1, b - 1),
            format!("Fill({},{},{r},{b})", r - 1, t + 1),
        ]
    };
    let mut want = raised(0, 0, 16, 16, "0xff383838", "0xff000000");
    want.extend(raised(0, 16, 16, 32, "0xff383838", "0xff000000"));
    assert_eq!(e.take_log(), want);
    // Pressed and hovered: sunken.
    e.mouse(msg::MOUSE_MOVE, 105, 75, 0);
    e.mouse(msg::MOUSE_DOWN_L, 105, 75, 0);
    e.take_log();
    sp.on_paint();
    let log = e.take_log();
    assert_eq!(log[8..16], raised(0, 16, 16, 32, "0xff000000", "0xff383838")[..]);
    e.mouse(msg::MOUSE_UP_L, 105, 75, 0);
}

#[test]
fn text_spinner_paint_sequence() {
    let e = env();
    let (sp, font) = text_spinner(&e);
    // Init loaded the font style's system font: the height is CharHeight.
    assert_eq!(sp.button_size(), (10, 10));
    sp.set_value(42);
    sp.set_spinner_flag(flag::OUTLINE, true);
    sp.set_spinner_flag(flag::FILL, true);
    sp.set_fill_color_rgb(0x0033_6699);
    let n = |c: u32| sp.convert_packed_rgb_to_native(c);
    sp.set_outline_colors(n(0xFF11_2233), n(0xFF22_3344), n(0xFF33_4455), n(0xFF44_5566));
    font.drawn.borrow_mut().clear();
    e.take_log();
    sp.on_paint();
    let mut want: Vec<String> = [
        "SetColor(0xff112233)",
        "Line(0,0,0,19)",
        "SetColor(0xff223344)",
        "Line(0,0,45,0)",
        "SetColor(0xff334455)",
        "Line(45,0,45,19)",
        "SetColor(0xff445566)",
        "Line(0,19,45,19)",
        "SetColor(0x336699)",
        "Fill(1,1,45,19)",
    ]
    .iter()
    .map(std::string::ToString::to_string)
    .collect();
    for (t, b) in [(0, 10), (10, 20)] {
        want.push("SetColor(0xff000000)".into());
        want.push(format!("Fill(50,{t},60,{b})"));
        want.push("SetColor(0xff383838)".into());
        want.push(format!("Fill(50,{t},60,{})", t + 1));
        want.push(format!("Fill(50,{t},51,{b})"));
        want.push("SetColor(0xff000000)".into());
        want.push(format!("Fill(51,{},60,{b})", b - 1));
        want.push(format!("Fill(59,{},60,{b})", t + 1));
    }
    assert_eq!(e.take_log(), want);
    // DrawTextParagraph in {gutter, (H - font) / 2, frame - gutter, + font}.
    assert_eq!(*font.drawn.borrow(), vec![(4, 5, "42".to_string())]);
    // Buttons on the left: the text after the buttons and a gutter.
    sp.set_spinner_type(spinner_type::BUTTONS_LEFT);
    font.drawn.borrow_mut().clear();
    e.take_log();
    sp.on_paint();
    assert_eq!(*font.drawn.borrow(), vec![(18, 5, "42".to_string())]);
    let log = e.take_log();
    assert_eq!(log[1], "Line(14,0,14,19)");
    assert_eq!(log[10], "SetColor(0xff000000)");
    assert_eq!(log[11], "Fill(0,0,10,10)");
}

#[test]
fn image_buttons_paint() {
    let e = env();
    let sp = buttons(&e);
    let img = buffer(64, 32);
    assert!(sp.set_image(Some(img.clone()), None));
    assert!(!sp.get_spinner_flag(flag::IMAGE_AREA));
    assert_eq!(sp.button_size(), (16, 16));
    sp.set_area(100, 50, 116, 90);
    e.take_log();
    sp.on_paint();
    // Centred in each half (20 high): column 1 (normal).
    assert_eq!(e.take_log(), vec!["Blt(16,0,32,16 -> 0,2,16,18)", "Blt(16,16,32,32 -> 0,22,16,38)"]);
    // Hovered: column 3; pressed under the cursor: column 2.
    e.mouse(msg::MOUSE_MOVE, 105, 55, 0);
    e.take_log();
    sp.on_paint();
    assert_eq!(e.take_log()[0], "Blt(48,0,64,16 -> 0,2,16,18)");
    e.mouse(msg::MOUSE_DOWN_L, 105, 55, 0);
    e.take_log();
    sp.on_paint();
    assert_eq!(e.take_log(), vec!["Blt(32,0,48,16 -> 0,2,16,18)", "Blt(16,16,32,32 -> 0,22,16,38)"]);
    // Pressed up, cursor over down: both normal.
    e.mouse(msg::MOUSE_MOVE, 105, 85, 0);
    e.take_log();
    sp.on_paint();
    assert_eq!(e.take_log(), vec!["Blt(16,0,32,16 -> 0,2,16,18)", "Blt(16,16,32,32 -> 0,22,16,38)"]);
    e.mouse(msg::MOUSE_UP_L, 105, 85, 0);
    // Disabled: column 0.
    sp.set_flag(ENABLED, false);
    e.take_log();
    sp.on_paint();
    assert_eq!(e.take_log(), vec!["Blt(0,0,16,16 -> 0,2,16,18)", "Blt(0,16,16,32 -> 0,22,16,38)"]);
    sp.set_flag(ENABLED, true);
    // An image area sets 0x8000: cells from the area's origin.
    assert!(sp.set_image(Some(img.clone()), Some(&Rect::new(8, 4, 72, 36))));
    assert!(sp.get_spinner_flag(flag::IMAGE_AREA));
    assert_eq!(sp.get_button_image_area(), Rect::new(8, 4, 72, 36));
    e.take_log();
    sp.on_paint();
    assert_eq!(e.take_log()[0], "Blt(24,4,40,20 -> 0,2,16,18)");
    // SetButtonImageArea alone does not set the flag.
    sp.set_image(Some(img.clone()), None);
    sp.set_button_image_area(&Rect::new(0, 0, 32, 16));
    assert!(!sp.get_spinner_flag(flag::IMAGE_AREA));
    assert_eq!(sp.button_size(), (16, 16));
    sp.set_spinner_flag(flag::IMAGE_AREA, true);
    assert_eq!(sp.button_size(), (8, 8));
    assert!(Rc::ptr_eq(&sp.get_button_image().unwrap(), &img));
}

#[test]
fn init_takes_the_system_bitmap_and_font() {
    let e = env();
    let cm = av_win::services::wcm().expect("control manager");
    let img = buffer(64, 32);
    cm.set_system_bmp(spinner::BMP_BUTTONS, Some(img.clone()));
    let font = mono_font();
    let sp = WinSpinner::new();
    sp.set_spinner_type(spinner_type::BUTTONS_LEFT);
    let w: WinRef = sp.clone();
    e.add(&w, 0, 0, 10, 10);
    assert!(Rc::ptr_eq(&sp.get_button_image().unwrap(), &img));
    assert_eq!(sp.button_size(), (16, 16));
    // Two cells high; the cell plus two gutters wide.
    assert_eq!(sp.get_area(), Rect::new(0, 0, 24, 32));
    let _ = font;
    // Once initialised, SetFontStyle loads the font at once.
    let big = MonoFont::new(8, 40);
    let f: Rc<dyn FontInterface> = big.clone();
    cm.set_system_font(77, Some(f));
    sp.set_font_style(77);
    assert_eq!(sp.get_font_style(), 77);
    // 40 + 2 vertical gutters.
    assert_eq!(sp.get_h(), 42);
}

#[test]
fn colours_alignment_and_outline() {
    let e = env();
    let sp = buttons(&e);
    let native = sp.convert_packed_rgb_to_native(0xFF10_2030);
    assert!(sp.set_font_color(font_color::HIGHLIGHT, native));
    let mut c = 0;
    assert!(sp.get_font_color(font_color::HIGHLIGHT, &mut c));
    assert_eq!(c, native);
    assert_eq!(sp.font_color_packed(font_color::HIGHLIGHT), Some(0xFF10_2030));
    // ClearFontColor stores ConvertNativeToPackedRGB(0xDEADBEEF): still set.
    assert!(sp.clear_font_color(font_color::HIGHLIGHT));
    let p = sp.font_color_packed(font_color::HIGHLIGHT).expect("still set");
    assert_eq!(p, sp.convert_native_to_packed_rgb(0xDEAD_BEEF));
    assert_ne!(p, spinner::COLOR_UNSET);
    // The packed setter can store the marker itself.
    sp.set_font_color_packed(font_color::HIGHLIGHT, spinner::COLOR_UNSET);
    assert_eq!(sp.font_color_packed(font_color::HIGHLIGHT), None);
    // Alignment 0..2 only.
    assert!(!sp.set_text_alignment(3));
    assert!(sp.set_text_alignment(1));
    assert_eq!(sp.text_alignment(), Some(1));
    // Outline colours: natives in, packed stored, natives out.
    let n = |c: u32| sp.convert_packed_rgb_to_native(c);
    sp.set_outline_colors(n(0xFF01_0101), n(0xFF02_0202), n(0xFF03_0303), n(0xFF04_0404));
    assert_eq!(sp.get_outline_colors(), [n(0xFF01_0101), n(0xFF02_0202), n(0xFF03_0303), n(0xFF04_0404)]);
    assert_eq!(sp.get_outline_color(2), 0xFF03_0303);
    sp.set_outline_color(3, 0x1234_5678);
    assert_eq!(sp.get_outline_color(3), 0x1234_5678);
}

#[test]
fn interpret_properties() {
    let e = env();
    let font = mono_font();
    let sp = WinSpinner::new();
    let w: WinRef = sp.clone();
    e.add(&w, 0, 0, 60, 20);
    let img = buffer(64, 32);
    let im = img.clone();
    vs::set_buffer_loader(Some(Rc::new(move |g, i| if (g, i) == (0x1a, 0x2b) { Some(im.clone()) } else { None })));
    let s = |v: &str| Some(VariantValue::String(v.into()));
    let u = |v: u32| Some(VariantValue::Uint32(v));
    let params = vec![
        (4096, u(61447)),
        (61465, u(1)),
        (61453, u(1)),
        (4097, u(0)),
        (4098, u(1)),
        (61440, u(sys::FONT_DEFAULT as u32)),
        (61455, s("(1,2,3)")),
        (61456, s("(4,5,6)")),
        (61457, s("(7,8,9)")),
        (61462, s("{1a,2b}")),
        (61461, u(61448)),
        (61444, s("(6,2)")),
        (4102, s("(10,10,10)")),
        (4105, s("(30,30,30)")),
        (1034, u(12)),
    ];
    spinner::interpret_properties(&w, &params, true);
    assert_eq!(sp.get_spinner_type(), spinner_type::BUTTONS_LEFT);
    assert!(sp.get_spinner_flag(flag::OUTLINE) && sp.get_spinner_flag(flag::FILL));
    assert!(!sp.get_spinner_flag(flag::CAPTION_FROM_VALUE));
    assert!(sp.get_spinner_flag(flag::NUMBER_FORMAT));
    let fp = sp.get_param(vs::PARAM_GZWIN_FONT_BASE).expect("font param");
    assert_eq!(*fp.borrow(), VariantValue::Uint32(sys::FONT_DEFAULT as u32));
    // 61455 → index 0, 61456 → 2, 61457 → 1.
    assert_eq!(sp.font_color_packed(font_color::NORMAL), Some(0xFF01_0203));
    assert_eq!(sp.font_color_packed(font_color::DISABLED), Some(0xFF04_0506));
    assert_eq!(sp.font_color_packed(font_color::HIGHLIGHT), Some(0xFF07_0809));
    assert!(Rc::ptr_eq(&sp.get_button_image().unwrap(), &img));
    let key = sp.get_param(spinner::props::PARAM_IMAGE_KEY).expect("resource key");
    assert_eq!(*key.borrow(), VariantValue::ArrayUint8(vec![0xAC, 0xDB, 0x6D, 0x85, 0x1a, 0, 0, 0, 0x2b, 0, 0, 0]));
    assert_eq!(sp.text_alignment(), Some(1));
    assert_eq!(sp.get_gutters(), (6, 2));
    // 4102 is the default of every edge; 4105 the right edge.
    let o: Vec<u32> = (0..4).map(|i| sp.get_outline_color(i)).collect();
    assert_eq!(o, vec![0xFF0A_0A0A, 0xFF0A_0A0A, 0xFF1E_1E1E, 0xFF0A_0A0A]);
    // The value is the second pass, after min/max and step.
    assert_eq!(sp.get_value(), 0);
    let params = vec![(4100, s("(-5,50)")), (4101, u(5)), (1034, u(12))];
    spinner::interpret_properties(&w, &params, false);
    assert_eq!(sp.get_min_max(), (-5, 50));
    assert_eq!(sp.get_step_size(), 5);
    assert_eq!(sp.get_value(), 12);
    // Edge colours alone use 0 for the others; nothing at all leaves them.
    spinner::interpret_properties(&w, &[(4103, s("(1,1,1)"))], true);
    let o: Vec<u32> = (0..4).map(|i| sp.get_outline_color(i)).collect();
    assert_eq!(o[0], 0xFF01_0101);
    assert_eq!(o[3], sp.convert_native_to_packed_rgb(0));
    spinner::interpret_properties(&w, &[], true);
    assert_eq!(sp.get_outline_color(0), 0xFF01_0101);
    let _ = font;
}
