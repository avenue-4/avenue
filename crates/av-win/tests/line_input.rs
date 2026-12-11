mod value_common;

use std::cell::RefCell;
use std::rc::Rc;

use av_win::com;
use av_win::controls::line_input::{
    self, WinLineInput, WinLineInputInterface, as_line_input, font_color, outline_type, sound,
};
use av_win::controls::value_support as vs;
use av_win::ctrl_mgr::sys;
use av_win::draw::FontInterface;
use av_win::flags::ENABLED;
use av_win::ids;
use av_win::message::{Message, key_flags, msg, vk};
use av_win::services::{SndEventStd, SndSysInterface};
use av_win::testing::MonoFont;
use av_win::win::{WinInterface, WinRef};
use framework::cast::*;
use framework::math::Rect;
use framework::variant::VariantValue;
use value_common::*;

const CHANGED: u32 = line_input::NOTIFY_TEXT_CHANGED;
const RETURN: u32 = line_input::NOTIFY_RETURN;

/// Registers a 6 x 10 monospaced font as the default system font (Init
/// takes it).
fn mono_font() -> Rc<MonoFont> {
    let font = MonoFont::new(6, 10);
    let f: Rc<dyn FontInterface> = font.clone();
    av_win::services::wcm().expect("control manager").set_system_font(sys::FONT_DEFAULT, Some(f));
    font
}

/// An editable field at (100, 50) .. (100 + w, 70) with the mono font, ID 11.
fn field_w(e: &Env, w: i32) -> (Rc<WinLineInput>, Rc<MonoFont>) {
    let font = mono_font();
    let li = WinLineInput::new();
    let r: WinRef = li.clone();
    e.add(&r, 100, 50, 100 + w, 70);
    li.set_id(11);
    li.set_fill_color_rgb(0x0010_2030);
    e.parent.clear();
    (li, font)
}

fn field(e: &Env) -> (Rc<WinLineInput>, Rc<MonoFont>) {
    field_w(e, 120)
}

fn text(li: &WinLineInput) -> String {
    String::from_utf8(li.text_bytes()).unwrap()
}

fn focus(e: &Env, li: &Rc<WinLineInput>) {
    let w: WinRef = li.clone();
    e.wm.set_focus(Some(&w));
}

fn drawn(font: &MonoFont) -> Vec<(i32, i32, String)> {
    std::mem::take(&mut *font.drawn.borrow_mut())
}

/// DrawRectangleOutline(dc, {0, 0, 120, 20}, 0xFF000000, 1): the flat
/// outline in the ctor's outline colour 0.
fn flat_outline() -> Vec<String> {
    [
        "PushState",
        "SetLineThickness(1)",
        "SetColor(0xff000000)",
        "Fill(0,0,120,1)",
        "Fill(0,1,1,20)",
        "Fill(120,1,121,20)",
        "Fill(0,20,121,21)",
        "PopState",
    ]
    .iter()
    .map(std::string::ToString::to_string)
    .collect()
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(std::string::ToString::to_string).collect()
}

struct Snd {
    log: RefCell<Vec<(u32, u32, u32)>>,
}

/// The sound event the fake hands out: the sound id it was created with.
struct SndEvt(#[allow(dead_code, reason = "the fake keeps the id it was created with; nothing reads it")] u32);
impl SndEventStd for SndEvt {}

impl SndSysInterface for Snd {
    fn event_create(
        &self,
        class: u32,
        iid: u32,
        sound_id: u32,
        _a: u32,
        _b: u32,
        _c: u32,
    ) -> Option<Rc<dyn SndEventStd>> {
        self.log.borrow_mut().push((class, iid, sound_id));
        Some(Rc::new(SndEvt(sound_id)))
    }
    fn do_event(&self, _event: &Rc<dyn SndEventStd>) -> bool {
        true
    }
}

#[test]
fn constants_match_the_disassembly() {
    // Registers the line input class under class ID 557014106, with `CreateNewObject` as its constructor.
    assert_eq!(line_input::CLSID_GZWIN_LINE_INPUT, 557014106);
    // The interface lookup: `a2 == 557014105`.
    assert_eq!(line_input::IID_IGZWINLINEINPUT, 557014105);
    // OnMouseDownL: the parent's interface lookup(1093461142).
    assert_eq!(line_input::IID_IGZWINCOMBO, 1093461142);
    // InsertChar / DeleteChar / SetText: -1468985041; Return: -1468985040.
    assert_eq!(line_input::NOTIFY_TEXT_CHANGED.cast_signed(), -1468985041);
    assert_eq!(line_input::NOTIFY_RETURN.cast_signed(), -1468985040);
    // GetMinMaxInfo: d_100a1bc14[type - 1] and 0x7FFFFFFF7FFFFFFF.
    assert_eq!(line_input::OUTLINE_EXTRA, [2, 2, 4]);
    assert_eq!(line_input::MAX_SIZE, 0x7FFF_FFFF);
    // PlaySoundA: EventCreate(5, 1532115876, ...).
    assert_eq!(line_input::SOUND_EVENT_CLASS, 5);
    assert_eq!(av_win::services::IID_SND_EVENT, 1532115876);
    assert_eq!(line_input::DEFAULT_COLOR_FILL, -1466548302);
    assert_eq!(line_input::DEFAULT_COLOR_HIGHLIGHT_FILL, -2003419212);
}

#[test]
fn ctor_defaults() {
    let _e = env();
    let li = WinLineInput::new();
    // ctor: f1a8 = 1, f1b8 = 1, f1d0 = 1.0, filled, editable (CreateNewObject
    // passes true), f1d8 = -1, gutters 2, 0, 2, 0, SetArea(0, 0, 128, 64).
    assert_eq!(li.get_area(), Rect::new(0, 0, 128, 64));
    assert_eq!(li.get_outline_type(), outline_type::FLAT);
    assert_eq!(li.get_highlight_fill_alpha(), 1.0);
    assert!(li.is_filled() && li.is_editable());
    assert_eq!(li.get_character_limit(), u32::MAX);
    assert_eq!(li.get_gutters(), (2, 0, 2, 0));
    assert_eq!(li.positions(), (0, 0, 0, 0));
    assert_eq!(li.code_page(), 0);
    // f1ac = 0, f1b0 = 0, f1b4 = -1 (written after SetArea): all "set".
    let mut c = 7;
    assert!(li.get_font_color(font_color::NORMAL, &mut c));
    assert_eq!(c, 0);
    assert!(li.get_font_color(font_color::DISABLED, &mut c));
    assert_eq!(c, 0);
    assert!(li.get_font_color(font_color::HIGHLIGHT, &mut c));
    assert_eq!(c, u32::MAX);
    assert!(!li.get_font_color(3, &mut c));
    // The fill colour is DefaultColor(-1466548302).
    let wcm = av_win::services::wcm().unwrap();
    assert_eq!(li.get_fill_color_native(), wcm.default_color(line_input::DEFAULT_COLOR_FILL));
    // GetMinMaxInfo: gutters + outline across; + the font height (1) down.
    let mut r = Rect::new(0, 0, 0, 0);
    assert!(li.get_min_max_info(&mut r));
    assert_eq!(r, Rect::new(6, 3, 0x7FFF_FFFF, 0x7FFF_FFFF));
    assert!(li.query_interface(line_input::IID_IGZWINLINEINPUT));
    assert!(li.query_interface(ids::IID_IGZWIN));
    assert!(!li.query_interface(ids::IID_IGZWINSPINNER));
    assert!(!WinLineInput::new_with(false).is_editable());
    let made = com::create_window(line_input::CLSID_GZWIN_LINE_INPUT).expect("factory");
    assert!(as_line_input(&*made).expect("line input").is_editable());
}

#[test]
fn init_takes_font_code_page_and_default_colours() {
    let e = env();
    let (li, _font) = field(&e);
    // The system font 1754676300 and its height.
    let mut r = Rect::new(0, 0, 0, 0);
    li.get_min_max_info(&mut r);
    assert_eq!((r.left, r.top), (6, 12));
    assert_eq!(li.code_page(), vs::CODE_PAGE_UTF8);
    // The ctor's colours 1 and 2 are not 0xDEADBEEF, so Init keeps them.
    let mut c = 9;
    li.get_font_color(font_color::DISABLED, &mut c);
    assert_eq!(c, 0);
    // The highlight fill was unset: DefaultColor(-2003419212), packed.
    let wcm = av_win::services::wcm().unwrap();
    let want = li.convert_native_to_packed_rgb(wcm.default_color(line_input::DEFAULT_COLOR_HIGHLIGHT_FILL));
    li.set_text(Some("hello"));
    li.set_selection(1, 2);
    focus(&e, &li);
    e.take_log();
    li.on_paint();
    assert_eq!(e.take_log()[2], format!("SetColor({want:#x})"));
    // Init runs once.
    li.set_font(None);
    assert!(li.init());
    li.get_min_max_info(&mut r);
    assert_eq!(r.top, 3);
}

#[test]
fn set_text_and_notifications() {
    let e = env();
    let (li, _font) = field(&e);
    assert!(li.set_text(Some("hello")));
    let mut s = Vec::new();
    assert_eq!(li.get_text(&mut s), 5);
    assert_eq!(s, b"hello");
    li.set_positions_raw(3, 1, 4, 2);
    // SetText resets caret, selection and view.
    li.set_text_ref("world");
    assert_eq!(li.positions(), (0, 0, 0, 0));
    // Cut to the limit.
    li.set_character_limit(3);
    li.set_text_cstr("abcdef");
    assert_eq!(text(&li), "abc");
    li.set_text(None);
    assert_eq!(text(&li), "");
    assert_eq!(e.parent.commands(), vec![(CHANGED, 11); 4]);
}

#[test]
fn typing_inserts_at_the_caret() {
    let e = env();
    let (li, _font) = field(&e);
    let snd = Rc::new(Snd { log: RefCell::new(Vec::new()) });
    av_win::services::set_ss(Some(snd.clone()));
    li.set_sound_id(sound::INVALID_CHAR, 100);
    li.set_sound_id(sound::LIMIT, 101);
    assert!(!li.set_sound_id(3, 5));
    for c in b"abc" {
        assert!(li.on_character((*c).cast_signed()));
    }
    assert_eq!(text(&li), "abc");
    assert_eq!(li.positions(), (3, 3, 3, 0));
    assert_eq!(e.parent.commands(), vec![(CHANGED, 11); 3]);
    // Control characters: sound 0.
    assert!(!li.on_character(9));
    // The limit (len minus the selection must stay below it): sound 1.
    li.set_character_limit(3);
    assert!(!li.on_character((b'd').cast_signed()));
    assert_eq!(text(&li), "abc");
    assert_eq!(*snd.log.borrow(), vec![(5, 1532115876, 100), (5, 1532115876, 101)]);
    // A selection is replaced (through OnKeyDown(Backspace)).
    li.set_selection(0, 1);
    assert!(li.on_character((b'X').cast_signed()));
    assert_eq!(text(&li), "Xbc");
    assert_eq!(li.positions().0, 1);
    // Bytes from 0x80 on are characters too.
    li.set_character_limit(u32::MAX);
    li.set_cursor_loc(3);
    assert!(li.on_character(0xC3u8.cast_signed()));
    assert!(li.on_character(0xA9u8.cast_signed()));
    assert_eq!(text(&li), "Xbcé");
    // Not editable: nothing, no sound.
    li.set_editable(false);
    assert!(!li.on_character((b'z').cast_signed()));
    assert!(!li.on_character(1));
    assert_eq!(snd.log.borrow().len(), 2);
    // Sound 2 has no ID.
    assert!(!li.play_sound(2));
}

#[test]
fn backspace_deletes_one_byte_too_early() {
    let e = env();
    let (li, _font) = field(&e);
    li.set_text(Some("abc"));
    li.set_cursor_loc(3);
    e.parent.clear();
    // GetPreviousCharLength(data, caret) reads the size byte before the
    // data: 1. DeleteChar(caret - 1, 1) erases index caret - 2.
    assert!(li.on_key_down(vk::BACK, 0));
    assert_eq!(text(&li), "ac");
    assert_eq!(li.positions(), (2, 2, 2, 0));
    li.on_key_down(vk::BACK, 0);
    assert_eq!(text(&li), "c");
    // At caret 1: DeleteChar(0, 1) does nothing, the caret still moves.
    li.on_key_down(vk::BACK, 0);
    assert_eq!(text(&li), "c");
    assert_eq!(li.positions().0, 0);
    // At 0: nothing.
    li.on_key_down(vk::BACK, 0);
    assert_eq!(e.parent.commands(), vec![(CHANGED, 11); 2]);
    // Not editable without a selection: nothing.
    li.set_text(Some("xyz"));
    li.set_cursor_loc(2);
    li.set_editable(false);
    li.on_key_down(vk::BACK, 0);
    assert_eq!((text(&li).as_str(), li.positions().0), ("xyz", 2));
}

#[test]
fn backspace_at_the_view_start_steps_the_view_back() {
    let e = env();
    // 30 wide: 26 pixels between the gutters, four characters.
    let (li, _font) = field_w(&e, 30);
    li.set_text(Some("abcdefghijklmnop"));
    li.on_key_down(vk::END, 0);
    assert_eq!(li.positions(), (16, 16, 16, 12));
    for _ in 0..3 {
        li.on_key_down(vk::LEFT, 0);
    }
    assert_eq!(li.positions(), (13, 13, 13, 12));
    // The caret lands on the view start: view - 10, then UpdateViewLocation
    // moves it forward until caret - view fits (8, not 12).
    li.on_key_down(vk::BACK, 0);
    assert_eq!(text(&li), "abcdefghijkmnop");
    assert_eq!(li.positions(), (12, 12, 12, 8));
}

#[test]
fn caret_keys_and_utf8() {
    let e = env();
    let (li, _font) = field(&e);
    // a, é (C3 A9), space, b.
    li.set_text(Some("aé b"));
    assert!(li.on_key_down(vk::HOME, 0));
    li.on_key_down(vk::RIGHT, 0);
    assert_eq!(li.positions().0, 1);
    // GetCharLength: two bytes for é.
    li.on_key_down(vk::RIGHT, 0);
    assert_eq!(li.positions().0, 3);
    // Left uses the same GetPreviousCharLength as Backspace: one byte,
    // into the middle of é.
    li.on_key_down(vk::LEFT, 0);
    assert_eq!(li.positions(), (2, 2, 2, 0));
    // Shift extends: caret and selection end move, the anchor stays.
    li.on_key_down(vk::RIGHT, key_flags::SHIFT);
    assert_eq!(li.positions(), (3, 2, 3, 0));
    assert_eq!(li.get_selection(), (2, 1));
    li.on_key_down(vk::RIGHT, key_flags::SHIFT);
    assert_eq!(li.positions(), (4, 2, 4, 0));
    li.on_key_down(vk::LEFT, key_flags::SHIFT);
    assert_eq!(li.positions(), (3, 2, 3, 0));
    // Without shift the selection collapses on the caret.
    li.on_key_down(vk::RIGHT, 0);
    assert_eq!(li.positions(), (4, 4, 4, 0));
    li.on_key_down(vk::END, 0);
    assert_eq!(li.positions(), (5, 5, 5, 0));
    // At the end: shift + right does nothing, right re-places the caret.
    li.set_positions_raw(5, 1, 5, 0);
    li.on_key_down(vk::RIGHT, key_flags::SHIFT);
    assert_eq!(li.positions(), (5, 1, 5, 0));
    li.on_key_down(vk::RIGHT, 0);
    assert_eq!(li.positions(), (5, 5, 5, 0));
    // At 0: shift + left does nothing, left collapses the selection.
    li.set_positions_raw(0, 0, 3, 0);
    li.on_key_down(vk::LEFT, key_flags::SHIFT);
    assert_eq!(li.positions(), (0, 0, 3, 0));
    li.on_key_down(vk::LEFT, 0);
    assert_eq!(li.positions(), (0, 0, 0, 0));
    // Shift + left at 1 with the selection end at 0: only the caret moves.
    li.set_positions_raw(1, 1, 0, 0);
    li.on_key_down(vk::LEFT, key_flags::SHIFT);
    assert_eq!(li.positions(), (0, 1, 0, 0));
}

#[test]
fn delete_and_selection_deletion() {
    let e = env();
    let (li, _font) = field(&e);
    li.set_text(Some("abcdef"));
    li.set_cursor_loc(1);
    // DeleteChar(caret + 1, length): the character at the caret.
    li.on_key_down(vk::DELETE, 0);
    assert_eq!(text(&li), "acdef");
    assert_eq!(li.positions().0, 1);
    // At the end GetCharLength gives 0: DeleteChar(6, 0) does nothing.
    li.on_key_down(vk::END, 0);
    li.on_key_down(vk::DELETE, 0);
    assert_eq!(text(&li), "acdef");
    // A selection: DeleteChar(lo + 1, hi - lo), SetCursorLoc(lo).
    li.set_selection(1, 3);
    assert_eq!(li.positions(), (4, 1, 4, 0));
    li.on_key_down(vk::DELETE, 0);
    assert_eq!(text(&li), "af");
    assert_eq!(li.positions(), (1, 1, 1, 0));
    // Reversed anchor and end.
    li.set_text(Some("abcd"));
    li.set_positions_raw(1, 2, 0, 0);
    li.on_key_down(vk::BACK, 0);
    assert_eq!(text(&li), "cd");
    assert_eq!(li.positions(), (0, 0, 0, 0));
    // Not editable: the selection only moves the caret.
    li.set_selection(1, 1);
    li.set_editable(false);
    li.on_key_down(vk::DELETE, 0);
    assert_eq!(text(&li), "cd");
    assert_eq!(li.positions(), (1, 1, 1, 0));
    li.set_cursor_loc(0);
    li.on_key_down(vk::DELETE, 0);
    assert_eq!(text(&li), "cd");
}

#[test]
fn return_tab_escape_and_other_keys() {
    let e = env();
    let (li, _font) = field(&e);
    li.set_text(Some("hello"));
    e.parent.clear();
    assert!(li.on_key_down(vk::RETURN, 0));
    assert_eq!(e.parent.commands(), vec![(RETURN, 11)]);
    // With a selection Return collapses it on the caret.
    li.set_selection(1, 2);
    li.on_key_down(vk::RETURN, 0);
    assert_eq!(li.positions(), (3, 3, 3, 0));
    // Not editable: no notification.
    li.set_editable(false);
    e.parent.clear();
    li.on_key_down(vk::RETURN, 0);
    assert!(e.parent.commands().is_empty());
    // Tab and Escape go to the notification target as key messages.
    li.on_key_down(vk::TAB, key_flags::SHIFT);
    li.on_key_down(vk::ESCAPE, 0);
    assert_eq!(e.parent.of_type(msg::KEY_DOWN), vec![(u64::from(vk::TAB), 1, 0), (u64::from(vk::ESCAPE), 0, 0)]);
    // Anything else is consumed.
    li.set_editable(true);
    assert!(li.on_key_down(65, 0));
    assert_eq!(li.positions(), (3, 3, 3, 0));
}

#[test]
fn keyboard_through_the_window_manager() {
    let e = env();
    let (li, _font) = field(&e);
    li.set_text(Some("ab"));
    focus(&e, &li);
    let mut m = Message::key(msg::KEY_DOWN, vk::END, 0, 1);
    e.wm.process_keyboard_message(&mut m);
    assert_eq!(li.positions().0, 2);
    let mut m = Message::new(msg::CHARACTER, u64::from(b'!'), 0, 0);
    e.wm.process_keyboard_message(&mut m);
    assert_eq!(text(&li), "ab!");
}

#[test]
fn mouse_places_and_drags_the_selection() {
    let e = env();
    let (li, _font) = field(&e);
    li.set_text(Some("abcdef"));
    // Window x 9: 7 pixels past the gutter, nearer to 6 than to 12 → 1.
    e.mouse(msg::MOUSE_DOWN_L, 109, 55, 0);
    assert_eq!(e.wm.get_capture().map(|c| c.win().handle()), Some(li.win().handle()));
    assert_eq!(li.positions(), (1, 1, 1, 0));
    // x 26 → 24 pixels: exactly at the boundary of 4.
    e.mouse(msg::MOUSE_MOVE, 126, 55, 0);
    assert_eq!(li.positions(), (1, 1, 4, 0));
    // Past the text → its length.
    e.mouse(msg::MOUSE_UP_L, 132, 55, 0);
    assert!(e.wm.get_capture().is_none());
    assert_eq!(li.positions(), (1, 1, 6, 0));
    // Shift: the caret and the end move, the anchor stays.
    e.mouse(msg::MOUSE_DOWN_L, 115, 55, key_flags::SHIFT);
    assert_eq!(li.positions(), (2, 1, 2, 0));
    e.mouse(msg::MOUSE_UP_L, 115, 55, 0);
    // FindTextIndexFromCursorLocation: rounding and the left gutter.
    assert_eq!(li.find_text_index_from_cursor_location(12), 2);
    assert_eq!(li.find_text_index_from_cursor_location(2), 0);
    assert_eq!(li.find_text_index_from_cursor_location(-40), 0);
    assert_eq!(li.find_text_index_from_cursor_location(500), 6);
    // Moves without the capture do nothing.
    e.mouse(msg::MOUSE_MOVE, 101, 55, 0);
    assert_eq!(li.positions(), (2, 1, 2, 0));
}

#[test]
fn not_editable_forwards_mouse_downs_inside_a_combo() {
    let e = env();
    let font = mono_font();
    let li = WinLineInput::new_with(false);
    let r: WinRef = li.clone();
    e.add(&r, 100, 50, 220, 70);
    li.set_text(Some("abc"));
    e.parent.clear();
    // The parent is not a combo: nothing, and no capture.
    assert!(li.on_mouse_down_l(9, 5, 0));
    assert!(e.parent.of_type(msg::MOUSE_DOWN_L).is_empty());
    assert!(e.wm.get_capture().is_none());
    // A parent answering 1093461142: SendMsg(target, 7, x, y, flags).
    e.parent.extra_iid.set(line_input::IID_IGZWINCOMBO);
    li.on_mouse_down_l(9, 5, 0x10);
    li.on_mouse_down_l(-3, 5, 0);
    assert_eq!(e.parent.of_type(msg::MOUSE_DOWN_L), vec![(9, 5, 0x10), ((-3i64).cast_unsigned(), 5, 0)]);
    assert_eq!(li.positions(), (0, 0, 0, 0));
    let _ = font;
}

#[test]
fn the_view_follows_the_caret() {
    let e = env();
    let (li, _font) = field_w(&e, 30);
    for c in b"abcdefgh" {
        li.on_character((*c).cast_signed());
    }
    // Width from the view to the caret at most 26: four characters.
    assert_eq!(li.positions(), (8, 8, 8, 4));
    assert_eq!(li.find_text_index_from_cursor_location(9), 5);
    li.on_key_down(vk::HOME, 0);
    assert_eq!(li.positions(), (0, 0, 0, 0));
    li.on_key_down(vk::END, 0);
    assert_eq!(li.positions().3, 4);
    // A caret before the view moves it there (at most the last byte).
    li.set_positions_raw(2, 2, 2, 4);
    li.update_view_location();
    assert_eq!(li.positions().3, 2);
    li.set_positions_raw(9, 9, 9, 9);
    li.update_view_location();
    assert_eq!(li.positions().3, 7);
    // Empty text: caret and view 0.
    li.set_text(Some(""));
    li.set_positions_raw(3, 0, 0, 2);
    li.update_view_location();
    assert_eq!(li.positions(), (0, 0, 0, 0));
}

#[test]
fn set_selection_rules() {
    let e = env();
    let (li, _font) = field(&e);
    li.set_text(Some("hello"));
    // A start past the end becomes the last byte, the length is cut.
    li.set_selection(10, 2);
    assert_eq!(li.positions(), (5, 4, 5, 0));
    assert_eq!(li.get_selection(), (4, 1));
    li.set_selection(1, 3);
    assert_eq!(li.get_selection(), (1, 3));
    assert_eq!(li.get_cursor_loc(), 4);
    // `start + length` is a 32-bit sum (`leal`): it wraps and is not cut.
    li.set_selection(1, u32::MAX);
    assert_eq!(li.positions(), (0, 1, 0, 0));
    li.set_selection(0, u32::MAX);
    assert_eq!(li.get_selection(), (0, 5));
    // Empty text.
    li.set_text(None);
    li.set_selection(3, 3);
    assert_eq!(li.positions(), (0, 0, 0, 0));
    // SetCursorLoc clamps to the length.
    li.set_text(Some("ab"));
    li.set_cursor_loc(9);
    assert_eq!(li.positions(), (2, 2, 2, 0));
}

#[test]
fn min_max_info_and_area() {
    let e = env();
    let (li, _font) = field(&e);
    let info = |li: &WinLineInput| {
        let mut r = Rect::new(0, 0, 0, 0);
        li.get_min_max_info(&mut r);
        (r.left, r.top)
    };
    assert_eq!(info(&li), (6, 12));
    li.set_outline_type(outline_type::DOUBLE_BEVEL);
    assert_eq!(info(&li), (8, 14));
    li.set_outline_type(outline_type::NONE);
    assert_eq!(info(&li), (4, 10));
    li.set_outline_type(7);
    assert_eq!(info(&li), (4, 10));
    li.set_outline(true);
    assert_eq!(li.get_outline_type(), outline_type::FLAT);
    li.set_gutters(5, 3, 5, 3);
    li.set_outline_type(outline_type::BEVEL);
    assert_eq!(info(&li), (12, 18));
    li.set_area(0, 0, 1, 1);
    assert_eq!(li.get_area(), Rect::new(0, 0, 12, 18));
    assert_eq!(li.get_gutters(), (5, 3, 5, 3));
}

#[test]
fn paint_unfocused() {
    let e = env();
    let (li, font) = field(&e);
    li.set_text(Some("hello"));
    drawn(&font);
    e.take_log();
    assert!(li.on_paint());
    let mut want = strings(&["SetColor(0x102030)", "Fill(0,0,120,20)"]);
    want.extend(flat_outline());
    assert_eq!(e.take_log(), want);
    // At the left gutter, centred: (20 - 10) / 2.
    assert_eq!(drawn(&font), vec![(2, 5, "hello".to_string())]);
    // Not filled, no outline.
    li.set_filled(false);
    li.set_outline_type(outline_type::NONE);
    li.on_paint();
    assert!(e.take_log().is_empty());
    assert_eq!(drawn(&font).len(), 1);
    // No font: only the fill, and false.
    li.set_filled(true);
    li.set_outline_type(outline_type::FLAT);
    li.set_font(None);
    assert!(!li.on_paint());
    assert_eq!(e.take_log(), strings(&["SetColor(0x102030)", "Fill(0,0,120,20)"]));
}

#[test]
fn paint_focused_caret() {
    let e = env();
    let (li, font) = field(&e);
    li.set_text(Some("hello"));
    li.set_cursor_loc(5);
    focus(&e, &li);
    drawn(&font);
    e.take_log();
    li.on_paint();
    // The caret: x - 1 - thickness / 2 + width(view .. caret), from
    // ty + thickness to ty - thickness + font height, in black.
    let mut want = strings(&[
        "SetColor(0x102030)",
        "Fill(0,0,120,20)",
        "SetColor(0xff000000)",
        "SetLineThickness(1)",
        "Line(31,6,31,14)",
        "SetLineThickness(1)",
    ]);
    want.extend(flat_outline());
    assert_eq!(e.take_log(), want);
    assert_eq!(drawn(&font), vec![(2, 5, "hello".to_string())]);
    // Caret 0: at the gutter.
    li.set_cursor_loc(0);
    li.on_paint();
    assert_eq!(e.take_log()[4], "Line(2,6,2,14)");
    // Fonts of 24 and more: two pixels.
    let big = MonoFont::new(6, 30);
    li.set_font(Some(big.clone()));
    li.set_cursor_loc(5);
    li.on_paint();
    let log = e.take_log();
    assert_eq!(log[3..5], strings(&["SetLineThickness(2)", "Line(30,-3,30,23)"])[..]);
    // Not editable: no caret.
    li.set_editable(false);
    li.on_paint();
    assert_eq!(e.take_log()[2], "PushState");
}

#[test]
fn paint_selection() {
    let e = env();
    let (li, font) = field(&e);
    li.set_text(Some("hello"));
    let n = li.convert_packed_rgb_to_native(0xFF40_5060);
    li.set_highlight_fill_color(n);
    li.set_selection(1, 3);
    focus(&e, &li);
    drawn(&font);
    e.take_log();
    li.on_paint();
    // The highlight from width(..lo) to width(..end), between the gutters'
    // y and bottom; the text, then the selected part in colour 2.
    let mut want = strings(&["SetColor(0x102030)", "Fill(0,0,120,20)", "SetColor(0xff405060)", "Fill(8,0,26,20)"]);
    want.extend(flat_outline());
    assert_eq!(e.take_log(), want);
    assert_eq!(drawn(&font), vec![(2, 5, "hello".to_string()), (8, 5, "ell".to_string())]);
    // The end before the anchor gives the same picture.
    li.set_positions_raw(1, 4, 1, 0);
    li.on_paint();
    assert_eq!(e.take_log()[3], "Fill(8,0,26,20)");
    assert_eq!(drawn(&font)[1], (8, 5, "ell".to_string()));
    // A scrolled view: widths relative to the view start.
    li.set_positions_raw(4, 1, 4, 2);
    li.on_paint();
    assert_eq!(e.take_log()[3], "Fill(2,0,14,20)");
    assert_eq!(drawn(&font), vec![(2, 5, "llo".to_string()), (2, 5, "ll".to_string())]);
    // Only an alpha of exactly 1 draws the highlight.
    li.set_highlight_fill_alpha(0.5);
    assert_eq!(li.get_highlight_fill_alpha(), 0.5);
    li.set_positions_raw(4, 1, 4, 0);
    li.on_paint();
    assert_eq!(e.take_log()[2], "PushState");
    assert_eq!(drawn(&font).len(), 2);
    li.set_highlight_fill_alpha(7.0);
    assert_eq!(li.get_highlight_fill_alpha(), 1.0);
    li.set_highlight_fill_alpha(-1.0);
    assert_eq!(li.get_highlight_fill_alpha(), 0.0);
}

#[test]
fn outline_types() {
    let e = env();
    let (li, _font) = field(&e);
    let n = |c: u32| li.convert_packed_rgb_to_native(c);
    for (i, c) in [0xFF00_00AA, 0xFF00_00BB, 0xFF00_00CC, 0xFF00_00DD].into_iter().enumerate() {
        assert!(li.set_outline_color(i.trunc::<u32>(), n(c)));
    }
    assert!(!li.set_outline_color(4, 0));
    assert_eq!(li.outline_color(1), Some(n(0xFF00_00BB)));
    li.set_outline_type(outline_type::BEVEL);
    e.take_log();
    li.on_paint();
    assert_eq!(
        e.take_log()[2..],
        strings(&[
            "SetColor(0xff0000aa)",
            "Fill(0,0,120,1)",
            "Fill(0,0,1,20)",
            "SetColor(0xff0000bb)",
            "Fill(1,19,120,20)",
            "Fill(119,1,120,20)",
        ])[..]
    );
    li.set_outline_type(outline_type::DOUBLE_BEVEL);
    li.on_paint();
    assert_eq!(
        e.take_log()[8..],
        strings(&[
            "SetColor(0xff0000cc)",
            "Fill(1,1,119,2)",
            "Fill(1,1,2,19)",
            "SetColor(0xff0000dd)",
            "Fill(2,18,119,19)",
            "Fill(118,2,119,19)",
        ])[..]
    );
    // Flat converts colour 0 to packed once more.
    li.set_outline_type(outline_type::FLAT);
    li.on_paint();
    assert_eq!(e.take_log()[4], "SetColor(0xff0000aa)");
}

#[test]
fn font_colours_and_flags() {
    let e = env();
    let (li, _font) = field(&e);
    // Stored as given (no conversion), invalid indices refused.
    assert!(li.set_font_color(font_color::HIGHLIGHT, 0x1234_5678));
    let mut c = 0;
    li.get_font_color(font_color::HIGHLIGHT, &mut c);
    assert_eq!(c, 0x1234_5678);
    assert!(!li.set_font_color(3, 1));
    assert!(li.set_font_color_default(0x55));
    li.get_font_color(font_color::NORMAL, &mut c);
    assert_eq!(c, 0x55);
    // ClearFontColor stores 0xDEADBEEF: unset.
    li.clear_font_color(font_color::NORMAL);
    assert!(!li.get_font_color(font_color::NORMAL, &mut c));
    // Disabling and re-enabling the control goes through the window's flag setter.
    li.set_flag(ENABLED, false);
    assert!(!li.get_flag(ENABLED));
    li.set_flag(ENABLED, true);
    assert!(li.get_flag(ENABLED));
    // Focus: an editable field takes it, a read-only one returns false.
    assert!(li.on_set_focus(None));
    li.set_editable(false);
    assert!(!li.on_set_focus(None));
    assert!(li.on_kill_focus(None));
}

#[test]
fn interpret_properties() {
    let e = env();
    let (li, _font) = field(&e);
    let w: WinRef = li.clone();
    let gs = av_win::services::gs().unwrap();
    let s = |v: &str| Some(VariantValue::String(v.into()));
    let u = |v: u32| Some(VariantValue::Uint32(v));
    let params = vec![
        (61440, u(sys::FONT_DEFAULT as u32)),
        (61455, s("(1,2,3)")),
        (61456, s("(4,5,6)")),
        (61457, s("(7,8,9)")),
        (3587, s("(0,0,170)")),
        (3590, s("(0,0,187)")),
        (3591, s("(64,80,96)")),
        (3592, u(300)),
        (3584, u(0)),
        (61445, u(3586)),
        (61444, s("(1,2,3,4)")),
        (3593, u(2)),
    ];
    line_input::interpret_properties(&w, &params, true);
    let fp = li.get_param(vs::PARAM_GZWIN_FONT_BASE).expect("font param");
    assert_eq!(*fp.borrow(), VariantValue::Uint32(sys::FONT_DEFAULT as u32));
    let mut c = 0;
    for (idx, rgb) in [(0, (1, 2, 3)), (1, (4, 5, 6)), (2, (7, 8, 9))] {
        li.get_font_color(idx, &mut c);
        assert_eq!(c, gs.convert_rgb_value_to_native(rgb.0, rgb.1, rgb.2));
    }
    let c = li.outline_color(3).expect("outline colour 3");
    assert_eq!(li.convert_native_to_packed_rgb(c), 0xFF00_00BB);
    assert_eq!(li.convert_native_to_packed_rgb(li.get_highlight_fill_color()), 0xFF40_5060);
    // Alpha 300 → 255 → 1.0.
    assert_eq!(li.get_highlight_fill_alpha(), 1.0);
    assert!(!li.is_filled());
    assert_eq!(li.get_outline_type(), outline_type::DOUBLE_BEVEL);
    assert_eq!(li.get_gutters(), (1, 2, 3, 4));
    // The cursor is the second pass.
    assert_eq!(li.positions().0, 0);
    let more = vec![(3592, u(51)), (61445, u(3585)), (61444, s("(5,6)"))];
    line_input::interpret_properties(&w, &more, true);
    assert_eq!(li.get_highlight_fill_alpha(), 51.0 / 255.0);
    assert_eq!(li.get_outline_type(), outline_type::BEVEL);
    assert_eq!(li.get_gutters(), (5, 6, 5, 6));
    // Two commas and unknown styles are ignored.
    line_input::interpret_properties(
        &w,
        &[(61444, s("(7,8,9)")), (61445, u(5)), (61440, u(sys::FONT_DEFAULT as u32))],
        true,
    );
    assert_eq!(li.get_gutters(), (5, 6, 5, 6));
    assert_eq!(li.get_outline_type(), outline_type::BEVEL);
    line_input::interpret_properties(&w, &[(61445, u(61450)), (61440, u(sys::FONT_DEFAULT as u32))], true);
    assert_eq!(li.get_outline_type(), outline_type::FLAT);
    // Second pass: cursor, editable, limit, selection `(start,end)`.
    li.set_text(Some("hello"));
    let second = vec![(3593, u(9)), (1024, u(0)), (3594, u(10)), (3595, s("(1,3)"))];
    line_input::interpret_properties(&w, &second, false);
    assert!(!li.is_editable());
    assert_eq!(li.get_character_limit(), 10);
    assert_eq!(li.get_selection(), (1, 2));
    line_input::interpret_properties(&w, &[(3593, u(9))], false);
    assert_eq!(li.positions().0, 5);
    // Without a font property: SystemFont(GetFontMappingID("main9")),
    // none here, so the height falls back to 1.
    line_input::interpret_properties(&w, &[], true);
    let mut r = Rect::new(0, 0, 0, 0);
    li.get_min_max_info(&mut r);
    assert_eq!(r.top, 1 + 2 + 6 + 6);
}

/// `GetText` copies the raw bytes. Cursor movement left steps back one byte even inside a UTF-8 character, so the text can hold split characters, which must come back unchanged.
#[test]
fn get_text_returns_the_raw_bytes() {
    let e = env();
    let (li, _font) = field(&e);
    assert!(li.set_text_bytes(Some(&[0xC3, 0x78, 0xA9])));
    let mut out = Vec::new();
    assert_eq!(li.get_text(&mut out), 3);
    assert_eq!(out, [0xC3, 0x78, 0xA9]);
}
