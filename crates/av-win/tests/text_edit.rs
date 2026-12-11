//! Tests for the text edit control: constructor defaults, editing, caret movement, selection by keys and mouse, the line table with `MonoFont`, scrolling, scrollbars, notifications, the caret timer, the clipboard, undo/redo, `Paint` call sequences and property interpretation. Expected values are worked out by hand.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::com;
use av_win::controls::text_edit::{
    self, InsertionPosition, WinScrollbarOps, WinTextEdit, WinTextEditInterface, color_idx, flag, kmod, notify, prop,
    sound,
};
use av_win::ctrl_mgr::{CtrlFactory, WinCtrlMgr};
use av_win::draw::{BufferInterface, FontInterface, Rect};
use av_win::flags::*;
use av_win::message::{Message, msg, vk};
use av_win::mgr::WindowManager;
use av_win::rz;
use av_win::script_props::{self, ScriptParam};
use av_win::services::{self, SndEventStd, SndSysInterface};
use av_win::testing::{self, MemBuffer, MonoFont};
use av_win::win::{WinInterface, WinRef, Window, finish_new};
use common::*;
use framework::VariantValue;

thread_local! {
    static NOW: Cell<u32> = const { Cell::new(1000) };
}

fn set_now(t: u32) {
    NOW.with(|n| n.set(t));
}

fn setup() -> (Rc<WindowManager>, WinRef) {
    let (wm, _gs) = testing::setup(800, 600);
    rz::set_clock(Some(Rc::new(|| NOW.with(std::cell::Cell::get))));
    set_now(1000);
    text_edit::set_sdl_mod_state_hook(None);
    text_edit::set_clipboard_manager_service(None);
    let main = wm.get_main_window().unwrap();
    (wm, main)
}

fn mono(cw: i32, lh: i32) -> Rc<dyn FontInterface> {
    MonoFont::new(cw, lh)
}

/// A text edit with `flags` at (l, t, r, b) under `parent`, with `font`
/// as the default system font Init picks up.
fn add_edit(
    parent: &WinRef,
    font: Rc<dyn FontInterface>,
    flags: u32,
    l: i32,
    t: i32,
    r: i32,
    b: i32,
) -> Rc<WinTextEdit> {
    services::wcm().unwrap().set_system_font(text_edit::FONT_DEFAULT, Some(font));
    let e = text_edit::new_text_edit(flags);
    e.set_area(l, t, r, b);
    assert!(parent.child_add(&as_ref(&e)));
    e
}

fn text(e: &WinTextEdit) -> String {
    String::from_utf8_lossy(&e.get_text()).into_owned()
}

fn ctrl(on: bool) {
    text_edit::set_sdl_mod_state_hook(if on { Some(Rc::new(|| kmod::LCTRL)) } else { None });
}

fn typed(e: &WinTextEdit, s: &str) {
    for b in s.bytes() {
        e.on_character(b.cast_signed());
    }
}

/// A window that records every message it gets.
struct Sink {
    win: Window,
    got: RefCell<Vec<(u32, u64, u64, u64)>>,
    result: Cell<bool>,
}

impl WinInterface for Sink {
    av_win::impl_win_plumbing!(win);
    fn do_message(&self, m: &mut Message) -> bool {
        self.got.borrow_mut().push((m.msg_type, m.p1, m.p2, m.p3));
        self.result.get()
    }
}

fn sink(parent: &WinRef) -> Rc<Sink> {
    let s = finish_new(Sink { win: Window::new(), got: RefCell::new(Vec::new()), result: Cell::new(true) });
    assert!(parent.child_add(&as_ref(&s)));
    s
}

/// `SS()` recording `EventCreate` / `DoEvent`.
#[derive(Default)]
struct Snd {
    events: RefCell<Vec<(u32, u32, u32)>>,
}

/// The sound event the fake hands out: the sound id it was created with.
struct SndEvt(#[allow(dead_code, reason = "the fake keeps the id it was created with; nothing reads it")] u32);
impl SndEventStd for SndEvt {}

impl SndSysInterface for Snd {
    fn event_create(&self, class: u32, iid: u32, sound_id: u32, a: u32, b: u32, c: u32) -> Option<Rc<dyn SndEventStd>> {
        assert_eq!((a, b, c), (0, 0, 0));
        self.events.borrow_mut().push((class, iid, sound_id));
        Some(Rc::new(SndEvt(sound_id)))
    }
    fn do_event(&self, _event: &Rc<dyn SndEventStd>) -> bool {
        true
    }
}

fn install_sound() -> Rc<Snd> {
    let s = Rc::new(Snd::default());
    services::set_ss(Some(s.clone()));
    s
}

// ---------------------------------------------------------------------------
// Construction
// ---------------------------------------------------------------------------

#[test]
fn ctor_defaults_match_initialize_member_variables() {
    let _ = setup();
    let e = text_edit::new_text_edit(text_edit::DIRECTOR_CTOR_FLAGS);
    let d = &e.edit;
    // CreateWinTextEdit: new WinTextEdit(4607); SetFlags clears
    // HSCROLLBAR because of WRAPPED: 4603.
    assert_eq!(text_edit::DIRECTOR_CTOR_FLAGS, 4607);
    assert_eq!(d.flags(), 4603);
    assert_eq!(text_edit::DEFAULT_FLAGS, 4603);
    // Constructor defaults: password character 42 (`*`), code page 8, `"-"` at offset 0x210, gutters (5, 0), max text 0xFFFFFFFF, remembered x -1, edge mode 1, max undo 0x4000, line height 1, caret period 1000, double-click 500.
    assert_eq!(d.password_char(), b'*');
    assert_eq!(d.code_page(), 8);
    assert_eq!(d.string_0x210(), b"-".to_vec());
    assert_eq!((e.get_text_gutter_x(), e.get_text_gutter_y()), (5, 0));
    assert_eq!(e.get_maximum_text_to_allow(), u32::MAX);
    assert_eq!(d.remembered_x(), -1);
    assert!(e.get_background_image().1);
    assert_eq!(e.get_max_undo_level_count(), 0x4000);
    assert_eq!(e.get_line_height(), 1);
    assert_eq!(e.get_caret_period(), 1000);
    assert_eq!(d.double_click_ms(), 500);
    assert_eq!(d.click_timer().get_units(), text_edit::timer::units::MILLISECONDS);
    // memset_pattern16 0xFF000000, then ClearFontColor(0..=5):
    // 0/2 -> 0xFF000000, 4 -> 0xFFFFFFFF, others 0x40000000.
    assert_eq!(
        d.colors(),
        [
            0xFF00_0000,
            0x4000_0000,
            0xFF00_0000,
            0x4000_0000,
            0xFFFF_FFFF,
            0x4000_0000,
            0xFF00_0000,
            0xFF00_0000,
            0xFF00_0000
        ]
    );
    // The fill colour is set to white, (255, 255, 255).
    assert_eq!(e.get_fill_color_rgb(), 0xFF_FFFF);
    assert_eq!(d.pos(), InsertionPosition::default());
    assert!(e.get_font().is_none());
    assert_eq!(e.get_font_style(), None);
    assert_eq!(d.sound_ids(), [0; 4]);
    assert!(!d.caret_timer().is_running());
    assert!(e.get_text().is_empty());
    assert_eq!(e.get_line_count(), 0);
}

#[test]
fn query_interface_registration_and_casts() {
    let _ = setup();
    // The interface ID is 0x231A1C57, which is 588913751.
    assert_eq!(text_edit::IID_IGZWINTEXTEDIT, 588913751);
    assert_eq!(text_edit::CLSID_GZWIN_TEXT_EDIT, 588913752);
    let w = com::create_window(text_edit::CLSID_GZWIN_TEXT_EDIT).expect("AddCls(588913752)");
    assert!(w.query_interface(588913751));
    assert!(w.query_interface(av_win::ids::IID_IGZWIN));
    let te = text_edit::query_text_edit(w.as_win()).expect("cIGZWinTextEdit");
    assert_eq!(te.get_edit_flags(), 4603);
    assert!(text_edit::as_text_edit(w.as_win()).is_some());
    assert!(script_props::interpreters().contains(&588913751));
}

#[test]
fn set_flags_adjustments_and_init() {
    let (_wm, main) = setup();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE, 0, 0, 200, 100);
    // Password mode forces single-line editing and drops wrapping and the horizontal scrollbar. Single-line mode drops wrapping.
    e.set_edit_flags(flag::EDITABLE | flag::PASSWORD_MODE | flag::WRAPPED | flag::HSCROLLBAR);
    assert_eq!(e.get_edit_flags(), flag::EDITABLE | flag::PASSWORD_MODE | flag::SINGLE_LINE);
    e.set_edit_flags(flag::EDITABLE | flag::WRAPPED | flag::HSCROLLBAR);
    assert_eq!(e.get_edit_flags(), flag::EDITABLE | flag::WRAPPED);
    // SetFlag(int) / ClearFlag(int) go through SetFlags only on a change.
    e.set_edit_flag(flag::OPAQUE);
    assert!(e.is_edit_flag_set(flag::OPAQUE));
    e.clear_edit_flag(flag::OPAQUE);
    assert!(!e.is_edit_flag_set(flag::OPAQUE));
    // Init: the system font, the visible area (gutters 5), line height.
    assert!(e.get_flag(INITIALIZED));
    assert_eq!(e.get_line_height(), 16);
    assert_eq!(e.edit.visible_size(), (190, 100));
    assert_eq!(e.edit.visible_lines(), 6);
    assert_eq!(e.get_text_area(), Rect::new(5, 0, 195, 100));
    // SetInsertMode / GetInsertMode use OVERWRITE.
    assert!(e.get_insert_mode());
    e.set_insert_mode(false);
    assert!(e.is_edit_flag_set(flag::OVERWRITE));
    assert!(!e.get_insert_mode());
}

// ---------------------------------------------------------------------------
// Line table
// ---------------------------------------------------------------------------

#[test]
fn line_table_wraps_with_monofont_and_splits_at_newlines() {
    let (_wm, main) = setup();
    // Visible width 60 - 2*5 = 50: MonoFont fits 5 characters a line.
    let e = add_edit(&main, mono(10, 16), flag::EDITABLE | flag::WRAPPED, 0, 0, 60, 100);
    assert_eq!(e.edit.visible_size().0, 50);
    e.set_text_string("abcdefghijkl", false);
    // Recomputes all line lengths: for each line, the number of words that fit the width is calculated, and the line position table grows to hold the result.
    assert_eq!(e.edit.lines(), vec![0, 5, 10]);
    assert_eq!(e.get_line_count(), 3);
    assert_eq!(e.get_character_count_of_line(0), 5);
    assert_eq!(e.get_character_count_of_line(2), 2);
    // GetLineAndColumnFromIndex: index 10 is the start of line 2.
    assert_eq!(e.get_line_and_column_from_index(7), (1, 2));
    assert_eq!(e.get_line_and_column_from_index(10), (2, 0));
    assert_eq!(e.get_line_and_column_from_index(12), (2, 2));
    assert_eq!(e.get_index_from_line_and_column(1, 3), (true, 8));
    assert_eq!(e.get_index_from_line_and_column(9, 1), (true, 11));
    assert_eq!(e.get_index_from_line_and_column(2, 9), (false, 12));

    // Not wrapped: a line ends after each '\n'; a trailing '\n' adds an
    // empty line.
    e.set_edit_flags(flag::EDITABLE);
    e.set_text_string("ab\ncd\n", false);
    assert_eq!(e.edit.lines(), vec![0, 3, 6]);
    assert_eq!(e.get_character_count_of_line(0), 3);
    assert_eq!(e.get_character_count_of_line(2), 0);
    // After a '\n' the index maps to column 0 of the last line.
    assert_eq!(e.get_line_and_column_from_index(6), (2, 0));
    // Single line: one line for everything.
    e.set_edit_flags(flag::EDITABLE | flag::SINGLE_LINE);
    e.set_text_string("abcdefghijkl", false);
    assert_eq!(e.edit.lines(), vec![0]);
    // Empty text: no lines.
    e.set_text_string("", false);
    assert!(e.edit.lines().is_empty());
}

#[test]
fn positions_round_trip_through_pixels() {
    let (_wm, main) = setup();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE, 0, 0, 200, 100);
    e.set_text_string("hello\nworld", false);
    // GetPositionFromLineAndColumn: width + gutterX - hsp, line * lh.
    assert_eq!(e.get_position_from_line_and_column(1, 2), (5 + 16, 16));
    // Clamped to the last line and the end of the text.
    assert_eq!(e.get_position_from_line_and_column(5, 20), (5 + 40, 16));
    // A character counts toward the position once x is past its middle. When `target - prevW <= w - target`, the position backs up one, so exactly the middle stays before the character.
    assert_eq!(e.get_line_and_column_from_position(5 + 12, 20), (1, 1));
    assert_eq!(e.get_line_and_column_from_position(5 + 13, 20), (1, 2));
    assert_eq!(e.get_line_and_column_from_position(-4, 3), (0, 0));
    assert_eq!(e.get_line_and_column_from_position(500, 500), (1, 5));
    assert_eq!(e.get_index_from_position(5 + 13, 20), 8);
    // GetColumnFromPosition returns the character whose right edge reaches
    // x: at exactly 16 pixels that is column 1.
    assert_eq!(e.get_column_from_position(0, 5 + 16), 1);
    assert_eq!(e.get_column_from_position(0, 5 + 17), 2);
    assert_eq!(e.get_column_from_position(0, 2), 0);
}

// ---------------------------------------------------------------------------
// Editing
// ---------------------------------------------------------------------------

#[test]
fn typing_deleting_and_replacing_a_selection() {
    let (_wm, main) = setup();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE | flag::ALLOW_UNDO, 0, 0, 200, 100);
    typed(&e, "hello");
    assert_eq!(text(&e), "hello");
    assert_eq!(e.get_insertion_index(), 5);
    assert_eq!(e.get_insertion_line_and_column(), (0, 5));
    // OnCharacter returns 0 after inserting, 1 for control characters.
    assert!(!e.on_character((b'!').cast_signed()));
    assert!(e.on_character(7));
    assert_eq!(text(&e), "hello!");
    // Backspace deletes the character before the caret. The previous character's length is looked up and the removal starts at `i - 1`.
    e.on_key_down(vk::BACK, 0);
    assert_eq!(text(&e), "hello");
    assert_eq!(e.get_insertion_index(), 5);
    // Delete at the end: PlaySound(1), nothing removed.
    e.on_key_down(vk::DELETE, 0);
    assert_eq!(text(&e), "hello");
    e.set_insertion_index(1);
    e.on_key_down(vk::DELETE, 0);
    assert_eq!(text(&e), "hllo");
    assert_eq!(e.get_insertion_index(), 1);
    // Typing over a selection replaces it.
    e.set_selection(1, 3);
    typed(&e, "XY");
    // Upper case without Shift or Caps Lock is lowered (OnCharacter).
    assert_eq!(text(&e), "hxyo");
    assert_eq!(e.get_selection(), (3, 3));
    // Return becomes '\n' in a multi-line edit.
    e.on_character(13);
    assert_eq!(text(&e), "hxy\no");
    assert_eq!(e.get_insertion_line_and_column(), (1, 0));
    // A read-only edit takes nothing.
    e.set_edit_flags(flag::ALLOW_UNDO);
    assert!(!e.on_character((b'z').cast_signed()));
    assert_eq!(text(&e), "hxy\no");
}

#[test]
fn shift_and_caps_lock_set_the_case() {
    let (wm, main) = setup();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE, 0, 0, 200, 100);
    e.on_character((b'A').cast_signed());
    // Caps Lock (SDL KMOD_CAPS through the Mac GetKeyState(VK_CAPITAL)).
    text_edit::set_sdl_mod_state_hook(Some(Rc::new(|| kmod::CAPS)));
    assert_eq!(text_edit::get_key_state(20), 1);
    e.on_character((b'B').cast_signed());
    e.on_character((b'c').cast_signed());
    text_edit::set_sdl_mod_state_hook(None);
    // Shift from the window's keyboard: lower case goes up.
    wm.get_keyboard().process_key_down(vk::SHIFT);
    e.on_character((b'd').cast_signed());
    wm.get_keyboard().process_key_up(vk::SHIFT);
    assert_eq!(text(&e), "aBcD");
    // The other VKs of GetKeyState.
    text_edit::set_sdl_mod_state_hook(Some(Rc::new(|| kmod::RCTRL | kmod::LSHIFT)));
    assert_eq!(text_edit::get_key_state(17).cast_unsigned(), 0x8000);
    assert_eq!(text_edit::get_key_state(16).cast_unsigned(), 0x8000);
    assert_eq!(text_edit::get_key_state(18), 0);
    assert_eq!(text_edit::get_key_state(19), 0);
}

#[test]
fn utf8_input_collects_follow_bytes_and_steps_by_character() {
    let (_wm, main) = setup();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE, 0, 0, 200, 100);
    let s = "é€".as_bytes();
    // A lead byte waits (returns 1) until GetFollowByteCount + 1 bytes.
    assert!(e.on_character(s[0].cast_signed()));
    assert_eq!(e.edit.composing(), vec![s[0]]);
    assert!(!e.on_character(s[1].cast_signed()));
    assert!(e.on_character(s[2].cast_signed()));
    assert!(e.on_character(s[3].cast_signed()));
    assert!(!e.on_character(s[4].cast_signed()));
    assert_eq!(e.get_text(), s.to_vec());
    assert_eq!(e.get_insertion_index(), 5);
    // Left steps one composed character back.
    e.on_key_down(vk::LEFT, 0);
    assert_eq!(e.get_insertion_index(), 2);
    e.increment_insertion_position(-1);
    assert_eq!(e.get_insertion_index(), 0);
    e.increment_insertion_position(2);
    assert_eq!(e.get_insertion_index(), 5);
    // Backspace removes the whole character.
    e.on_key_down(vk::BACK, 0);
    assert_eq!(e.get_text(), "é".as_bytes().to_vec());
}

#[test]
fn bad_characters_are_filtered() {
    let (_wm, main) = setup();
    let snd = install_sound();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE | flag::SINGLE_LINE, 0, 0, 200, 100);
    e.set_sound_id(sound::BAD_CHARACTERS, 0x51);
    // RemoveBadCharacters drops '\n' in single-line mode; PlaySound(0).
    e.set_text_string("ab\ncd", false);
    assert_eq!(text(&e), "abcd");
    assert_eq!(snd.events.borrow().as_slice(), [(5, text_edit::IID_SND_EVENT, 0x51)]);
    // FixBadCharacterComposition: an undecodable byte drops the rest; a
    // Thai tone mark that cannot follow what precedes it is dropped.
    e.set_text(b"\x80cd", 3, false);
    assert_eq!(text(&e), "");
    e.set_text_string("\u{0E48}", false);
    assert_eq!(text(&e), "");
    e.set_text_string("\u{0E01}\u{0E48}", false);
    assert_eq!(text(&e), "\u{0E01}\u{0E48}");
    // Once an ASCII character is kept the rest is not checked.
    e.set_text_string("a\u{0E48}", false);
    assert_eq!(text(&e), "a\u{0E48}");
}

#[test]
fn maximum_text_truncates_and_plays_a_sound() {
    let (_wm, main) = setup();
    let snd = install_sound();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE, 0, 0, 200, 100);
    e.set_sound_id(sound::EDIT_FAILED, 0x77);
    e.set_maximum_text_to_allow(3);
    // SetText cuts at a character boundary of the input (code page 8).
    e.set_text_string("abcdef", false);
    assert_eq!(text(&e), "abc");
    assert_eq!(snd.events.borrow().len(), 1);
    // InsertText cuts to nothing; InsertTextHighLevel plays the sound again.
    e.set_insertion_index(3);
    typed(&e, "z");
    assert_eq!(text(&e), "abc");
    assert_eq!(snd.events.borrow().len(), 3);
    assert!(snd.events.borrow().iter().all(|&(c, i, id)| (c, i, id) == (5, 1532115876, 0x77)));
}

#[test]
fn insert_remove_and_find_text_api() {
    let (_wm, main) = setup();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE, 0, 0, 200, 100);
    e.set_text_string("abcabc", false);
    assert_eq!(e.find_text(b"bc", 2, 0, true), 1);
    assert_eq!(e.find_text(b"bc", 2, 2, true), 4);
    assert_eq!(e.find_text(b"bc", 2, 3, false), 1);
    assert_eq!(e.find_text(b"zz", 2, 0, true), u32::MAX);
    // InsertText(text, len, index) advances the insertion position by the
    // glyphs inserted.
    e.set_insertion_index(0);
    assert_eq!(e.insert_text(b"XY", 2, 3), 2);
    assert_eq!(text(&e), "abcXYabc");
    assert_eq!(e.get_insertion_index(), 2);
    // RemoveText(index, count, removed) cuts the count to the end.
    let mut removed = Vec::new();
    assert_eq!(e.remove_text(5, 10, Some(&mut removed)), 3);
    assert_eq!(removed, b"abc".to_vec());
    assert_eq!(text(&e), "abcXY");
    assert_eq!(e.get_insertion_index(), 5);
    assert_eq!(e.remove_text(9, 1, None), 0);
    // RemoveText(l1, c1, l2, c2) removes from the first position.
    e.remove_text_range(0, 1, 0, 3, None);
    assert_eq!(text(&e), "aXY");
    // GetText(char*, len) copies without a terminator and shrinks len.
    let mut buf = [0u8; 8];
    let mut len = 2;
    assert_eq!(e.get_text_into(&mut buf, &mut len), 2);
    assert_eq!(&buf[..2], b"aX");
    let mut len = 50;
    e.get_text_into(&mut buf, &mut len);
    assert_eq!(len, 3);
    assert_eq!(e.get_caption(), "aXY");
    e.set_caption("caption");
    assert_eq!(text(&e), "caption");
}

#[test]
fn undo_and_redo_swap_records() {
    let (_wm, main) = setup();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE | flag::ALLOW_UNDO, 0, 0, 200, 100);
    e.set_text_string("one two", false);
    e.set_selection(0, 3);
    typed(&e, "z");
    assert_eq!(text(&e), "z two");
    // An undo record for a text insertion stores the inserted text, the text it replaced, and the position before the insertion.
    let rec = e.edit.undo_records();
    assert_eq!(rec.len(), 1);
    assert!(rec[0].inserted && rec[0].removed);
    assert_eq!((rec[0].insert_index, rec[0].insert_len, rec[0].remove_index), (0, 1, 0));
    assert_eq!(rec[0].text, b"one".to_vec());
    assert_eq!(rec[0].pos.sel_end, 3);
    ctrl(true);
    // Ctrl+Z performs undo.
    e.on_key_down(0x5A, 0);
    assert_eq!(text(&e), "one two");
    assert_eq!(e.get_selection(), (0, 3));
    assert!(e.edit.undo_records().is_empty());
    assert_eq!(e.edit.redo_records().len(), 1);
    // Ctrl+Y: Redo.
    e.on_key_down(0x59, 0);
    assert_eq!(text(&e), "z two");
    assert_eq!(e.get_insertion_index(), 1);
    assert_eq!(e.edit.undo_records().len(), 1);
    assert!(e.edit.redo_records().is_empty());
    // Deletion records (AddUndoRecordForTextTextDeletion) undo too.
    ctrl(false);
    e.on_key_down(vk::BACK, 0);
    assert_eq!(text(&e), " two");
    assert_eq!(e.edit.undo_records().last().unwrap().text, b"z".to_vec());
    assert!(e.undo());
    assert_eq!(text(&e), "z two");
    // Nothing to redo with Alt held, nothing at all: PlaySound(3).
    let snd = install_sound();
    e.set_sound_id(sound::NOTHING_TO_UNDO, 9);
    ctrl(true);
    e.redo();
    e.on_key_down(0x59, 0);
    assert_eq!(snd.events.borrow().as_slice(), [(5, 1532115876, 9)]);
    // A full list drops its oldest quarter (max undo 4: one record goes).
    e.set_max_undo_level_count(4);
    let before = e.edit.undo_records().len();
    assert!(before <= 4);
    ctrl(false);
    for _ in 0..6 {
        typed(&e, "q");
    }
    assert!(e.edit.undo_records().len() <= 4);
}

// ---------------------------------------------------------------------------
// Caret movement and selection
// ---------------------------------------------------------------------------

#[test]
fn arrows_home_end_and_up_down_keep_the_column() {
    let (_wm, main) = setup();
    let snd = install_sound();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE, 0, 0, 200, 100);
    e.set_sound_id(sound::BOUNDARY, 2);
    e.set_text_string("ab\ncd\nef", false);
    e.on_key_down(vk::RIGHT, 0);
    assert_eq!(e.get_insertion_index(), 1);
    // End: the line end, then before the '\n'
    // (MoveInsertionPositionToBeforeReturnIfNecessary).
    e.on_key_down(vk::END, 0);
    assert_eq!((e.get_insertion_index(), e.get_insertion_line_and_column()), (2, (0, 2)));
    assert_eq!(e.edit.remembered_x(), -1);
    // Down: x from GetPositionFromLineAndColumn (5 + 16 = 21) is
    // remembered; GetColumnFromPosition(1, 21) gives column 1.
    e.on_key_down(vk::DOWN, 0);
    assert_eq!(e.get_insertion_line_and_column(), (1, 1));
    assert_eq!(e.get_insertion_index(), 4);
    assert_eq!(e.edit.remembered_x(), 21);
    e.on_key_down(vk::DOWN, 0);
    assert_eq!(e.get_insertion_line_and_column(), (2, 1));
    // At the last line: PlaySound(2).
    e.on_key_down(vk::DOWN, 0);
    assert_eq!(snd.events.borrow().len(), 1);
    e.on_key_down(vk::UP, 0);
    e.on_key_down(vk::UP, 0);
    assert_eq!(e.get_insertion_line_and_column(), (0, 1));
    // Home, then Left at index 0: PlaySound(2).
    e.on_key_down(vk::HOME, 0);
    assert_eq!(e.get_insertion_index(), 0);
    e.on_key_down(vk::LEFT, 0);
    assert_eq!(snd.events.borrow().len(), 2);
    // Ctrl+End / Ctrl+Home: the text end and start.
    ctrl(true);
    e.on_key_down(vk::END, 0);
    assert_eq!(e.get_insertion_index(), 8);
    e.on_key_down(vk::HOME, 0);
    assert_eq!(e.get_insertion_index(), 0);
    ctrl(false);
    // Alt+Right goes to the line end and still steps once more.
    e.on_key_down(vk::RIGHT, av_win::message::key_flags::ALT);
    assert_eq!(e.get_insertion_index(), 3);
    // Alt+Left: the line start.
    e.on_key_down(vk::RIGHT, 0);
    e.on_key_down(vk::LEFT, av_win::message::key_flags::ALT);
    assert_eq!(e.get_insertion_line_and_column(), (1, 0));
    // A single-line edit ignores Up/Down for the caret.
    e.set_edit_flags(flag::EDITABLE | flag::SINGLE_LINE);
    let i = e.get_insertion_index();
    e.on_key_down(vk::UP, 0);
    assert_eq!(e.get_insertion_index(), i);
}

#[test]
fn ctrl_arrows_jump_by_words() {
    let (_wm, main) = setup();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE, 0, 0, 200, 100);
    e.set_text_string("one two  three", false);
    ctrl(true);
    // Moves the insertion position forward by one word: it stops after a blank that is followed by a non-blank character, or at the end of the text if there is none.
    let mut seen = Vec::new();
    for _ in 0..3 {
        e.on_key_down(vk::RIGHT, 0);
        seen.push(e.get_insertion_index());
    }
    assert_eq!(seen, vec![4, 9, 14]);
    seen.clear();
    for _ in 0..3 {
        e.on_key_down(vk::LEFT, 0);
        seen.push(e.get_insertion_index());
    }
    assert_eq!(seen, vec![9, 4, 0]);
    // Two words at once.
    e.increment_insertion_position_by_word(2);
    assert_eq!(e.get_insertion_index(), 9);
    e.increment_insertion_position_by_word(-2);
    assert_eq!(e.get_insertion_index(), 0);
}

#[test]
fn shift_arrows_extend_the_selection() {
    let (_wm, main) = setup();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE, 0, 0, 200, 100);
    e.set_text_string("hello world", false);
    let shift = av_win::message::key_flags::SHIFT;
    for _ in 0..3 {
        e.on_key_down(vk::RIGHT, shift);
    }
    assert_eq!(e.get_selection(), (0, 3));
    ctrl(true);
    e.on_key_down(vk::RIGHT, shift);
    assert_eq!(e.get_selection(), (0, 6));
    ctrl(false);
    // Without Shift the selection collapses at the caret.
    e.on_key_down(vk::LEFT, 0);
    assert_eq!(e.get_selection(), (5, 5));
    // Escape on an editable edit collapses the selection and forwards the
    // key to the notification target (SendMsg(target, 5, 27, flags, 0)).
    let s = sink(&main);
    e.set_notification_target(Some(&as_ref(&s)));
    e.set_selection(1, 4);
    s.result.set(false);
    assert!(!e.on_key_down(vk::ESCAPE, 2));
    assert_eq!(e.get_selection(), (4, 4));
    assert!(e.on_key_up(vk::RETURN, 0));
    s.result.set(true);
    assert!(e.on_key_up(vk::ESCAPE, 1));
    assert_eq!(s.got.borrow().as_slice(), [(msg::KEY_DOWN, 27, 2, 0), (msg::KEY_UP, 27, 1, 0)]);
}

#[test]
fn page_up_and_down_move_by_visible_lines() {
    let (_wm, main) = setup();
    // Visible height 48 with line height 16: 3 lines.
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE, 0, 0, 200, 48);
    assert_eq!(e.edit.visible_lines(), 3);
    e.set_text_string("a0\na1\na2\na3\na4\na5\na6\na7", false);
    e.set_insertion_index(1);
    // Page Down moves down by the number of visible lines. The column comes from the caret's x position (13). The column lookup stops at the character whose right edge reaches that x, giving column 0.
    e.on_key_down(vk::NEXT, 0);
    assert_eq!(e.get_insertion_line_and_column(), (3, 0));
    assert_eq!(e.edit.remembered_x(), 13);
    // The caret line is scrolled into view (PutInsertionPositionInView).
    assert_eq!(e.get_first_visible_line(), 1);
    e.on_key_down(vk::NEXT, 0);
    assert_eq!(e.get_insertion_line_and_column().0, 6);
    // lineCount - visibleLines <= line: the last line.
    e.on_key_down(vk::NEXT, 0);
    assert_eq!(e.get_insertion_line_and_column().0, 7);
    assert_eq!(e.get_first_visible_line(), 5);
    // Page Up moves up by a page but never below line 0.
    e.on_key_down(vk::PRIOR, 0);
    assert_eq!(e.get_insertion_line_and_column().0, 4);
    e.on_key_down(vk::PRIOR, 0);
    e.on_key_down(vk::PRIOR, 0);
    assert_eq!(e.get_insertion_line_and_column().0, 0);
    assert_eq!(e.get_first_visible_line(), 0);
}

#[test]
fn mouse_drag_selects_and_double_click_selects_a_word() {
    let (wm, main) = setup();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE, 10, 20, 210, 120);
    e.set_text_string("hello world", false);
    // Down at window x 21: past the middle of 'e', column 2.
    let mut m = Message::mouse(msg::MOUSE_DOWN_L, 10 + 21, 25, 0, 0);
    wm.process_mouse_message(&mut m);
    assert!(wm.get_capture().is_some_and(|c| c.win().handle() == e.win.handle()));
    assert_eq!(e.get_selection(), (2, 2));
    // Move to window x 64: column 7; the drag-scroll timer runs.
    let mut m = Message::mouse(msg::MOUSE_MOVE, 10 + 64, 25, 0, 0);
    wm.process_mouse_message(&mut m);
    assert_eq!(e.get_selection(), (2, 7));
    assert!(e.edit.scroll_timer().is_running());
    let mut m = Message::mouse(msg::MOUSE_UP_L, 10 + 64, 25, 0, 0);
    wm.process_mouse_message(&mut m);
    assert!(wm.get_capture().is_none());
    assert!(!e.edit.scroll_timer().is_running());
    // A second click at the same tick would be a double click (Timer
    // elapsed 0 < 500); later, a Shift-click extends from the anchor.
    set_now(2000);
    e.on_mouse_down_l(5 + 80, 5, av_win::message::key_flags::SHIFT);
    e.on_mouse_up_l(5 + 80, 5, 0);
    assert_eq!(e.get_selection(), (2, 10));
    // Two clicks 200 ms apart (Timer below 500): SelectCurrentWord.
    set_now(5000);
    e.on_mouse_down_l(5 + 60, 5, 0);
    e.on_mouse_up_l(5 + 60, 5, 0);
    set_now(5200);
    e.on_mouse_down_l(5 + 60, 5, 0);
    e.on_mouse_up_l(5 + 60, 5, 0);
    assert_eq!(e.get_selection(), (6, 11));
    // Mouse down on a read-only edit only notifies.
    let s = sink(&main);
    e.set_notification_target(Some(&as_ref(&s)));
    e.set_edit_flags(0);
    e.on_mouse_down_l(7, 8, 0);
    e.on_mouse_down_r(9, 10, 0);
    let h = e.win.handle();
    assert_eq!(s.got.borrow().as_slice(), [(notify::MOUSE_DOWN_L, h, 7, 8), (notify::MOUSE_DOWN_R, h, 9, 10)]);
}

#[test]
fn drag_outside_scrolls_with_the_timer() {
    let (wm, main) = setup();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE, 0, 0, 200, 48);
    e.set_text_string("a0\na1\na2\na3\na4\na5", false);
    let mut m = Message::mouse(msg::MOUSE_DOWN_L, 10, 5, 0, 0);
    wm.process_mouse_message(&mut m);
    let mut m = Message::mouse(msg::MOUSE_MOVE, 10, 47, 0, 0);
    wm.process_mouse_message(&mut m);
    assert!(e.edit.scroll_timer().is_running());
    // When the cursor is dragged below the window, the view scrolls down one line on each tick of the 100 ms timer.
    wm.set_cursor_position(10, 60);
    set_now(1100);
    rz::poll_timers();
    wm.process_posted_messages();
    assert_eq!(e.get_first_visible_line(), 1);
    set_now(1200);
    rz::poll_timers();
    wm.process_posted_messages();
    assert_eq!(e.get_first_visible_line(), 2);
    // OnMouseMove(x, h - lh/2) put the selection end on the last visible
    // line.
    assert_eq!(e.get_insertion_line_and_column().0, 4);
}

// ---------------------------------------------------------------------------
// Scrolling
// ---------------------------------------------------------------------------

#[test]
fn line_and_page_scrolling() {
    let (_wm, main) = setup();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE, 0, 0, 200, 48);
    e.set_text_string("0\n1\n2\n3\n4\n5\n6", false);
    assert_eq!(e.get_line_count(), 7);
    assert!(!e.scroll_line_up());
    assert!(e.scroll_line_down());
    assert_eq!(e.get_first_visible_line(), 1);
    assert!(e.scroll_page_down());
    assert_eq!(e.get_first_visible_line(), 4);
    // lineCount - first <= visible lines: false.
    assert!(!e.scroll_line_down());
    assert!(!e.scroll_to_end());
    assert!(e.scroll_page_up());
    assert_eq!(e.get_first_visible_line(), 1);
    assert!(e.scroll_to_start());
    assert_eq!(e.get_first_visible_line(), 0);
    assert!(!e.scroll_to_start());
    assert!(e.scroll_to_end());
    assert_eq!(e.get_first_visible_line(), 4);
    // The mouse wheel scrolls one line per 100 units.
    e.on_mouse_wheel(0, 0, 0, 250);
    assert_eq!(e.get_first_visible_line(), 2);
    e.on_mouse_wheel(0, 0, 0, 99);
    assert_eq!(e.get_first_visible_line(), 2);
    e.on_mouse_wheel(0, 0, 0, -100);
    assert_eq!(e.get_first_visible_line(), 3);
}

#[test]
fn single_line_scrolls_by_characters() {
    let (_wm, main) = setup();
    let font = RecFont::new(10, 16);
    let e = add_edit(&main, font.clone(), flag::EDITABLE | flag::SINGLE_LINE | flag::OPAQUE, 0, 0, 60, 16);
    assert_eq!(e.edit.visible_size().0, 50);
    let mut fvc = Vec::new();
    for c in "abcdefgh".bytes() {
        e.on_character(c.cast_signed());
        fvc.push(e.edit.first_visible_char());
    }
    // When the caret goes past the width, characters scroll off until it is within 3/4 of the width.
    assert_eq!(fvc, vec![0, 0, 0, 0, 0, 3, 3, 3]);
    assert_eq!(e.edit.get_horizontal_scroll_pixels(), 30);
    // Paint draws what GetHorizontalLineMetrics leaves visible.
    font.take();
    e.on_paint();
    assert_eq!(font.draws(), vec!["DrawTextLine(5,0,\"defgh\",0x0,0x0,true)"]);
    // ScrollLeft / ScrollRight step one character.
    assert!(e.scroll_left());
    assert_eq!(e.edit.first_visible_char(), 2);
    assert!(e.scroll_right());
    assert_eq!(e.edit.first_visible_char(), 3);
    // Home brings the caret back into view.
    e.on_key_down(vk::HOME, 0);
    assert_eq!(e.edit.first_visible_char(), 0);
}

#[test]
fn horizontal_pixel_scroll_without_wrap() {
    let (_wm, main) = setup();
    let e = add_edit(&main, mono(10, 16), flag::EDITABLE, 0, 0, 60, 48);
    e.set_text_string("abcdefghij", false);
    // Not wrapped: the pixel offset moves by exactly what the caret needs.
    e.on_key_down(vk::END, 0);
    assert_eq!(e.edit.h_scroll_pixels(), 50);
    e.on_key_down(vk::HOME, 0);
    assert_eq!(e.edit.h_scroll_pixels(), 0);
    // ScrollRight adds a line height up to the visible width.
    for _ in 0..5 {
        e.scroll_right();
    }
    assert_eq!(e.edit.h_scroll_pixels(), 50);
    e.scroll_left();
    assert_eq!(e.edit.h_scroll_pixels(), 34);
    // Wrapped without a horizontal bar: ScrollLeft returns at once.
    e.set_edit_flags(flag::EDITABLE | flag::WRAPPED);
    assert!(e.scroll_left());
    assert_eq!(e.edit.h_scroll_pixels(), 34);
}

#[test]
fn resize_for_exact_line_heights_and_set_area() {
    let (_wm, main) = setup();
    let e = add_edit(&main, mono(8, 10), flag::EDITABLE, 0, 0, 100, 45);
    assert!(e.resize_window_for_exact_line_heights());
    assert_eq!(e.get_area(), Rect::new(0, 0, 100, 40));
    assert_eq!(e.edit.visible_lines(), 4);
    e.set_text_gutter_y(2);
    e.resize_window_for_exact_line_heights();
    assert_eq!(e.get_h(), 34);
    // SetTextGutterX recalculates the width; SetArea too.
    e.set_text_gutter_x(10);
    assert_eq!(e.edit.visible_size().0, 80);
    e.set_area(0, 0, 50, 34);
    assert_eq!(e.edit.visible_size().0, 30);
}

// ---------------------------------------------------------------------------
// Scrollbars
// ---------------------------------------------------------------------------

/// A stand-in WinScrollbar: logs the WinScrollbarInterface slots it gets.
struct FakeBar {
    win: Window,
    log: Rc<RefCell<Vec<String>>>,
    value: Cell<i32>,
}

impl WinInterface for FakeBar {
    fn scrollbar_ops_face(&self) -> Option<&dyn WinScrollbarOps> {
        Some(self)
    }
    av_win::impl_win_plumbing!(win);
    // the WinScrollbarInterface IID a scroll bar answers (the fake has no face for it)
    av_win::win_interface_ids! { FakeBar { iid text_edit::IID_IGZWINSCROLLBAR } }
}

impl WinScrollbarOps for FakeBar {
    fn set_value(&self, value: i32) {
        self.log.borrow_mut().push(format!("SetValue({value})"));
    }
    fn get_value(&self) -> i32 {
        self.value.get()
    }
    fn set_min_max(&self, min: i32, max: i32) {
        self.log.borrow_mut().push(format!("SetMinMax({min},{max})"));
    }
    fn set_line_and_page_count(&self, lines: u32, pages: u32) {
        self.log.borrow_mut().push(format!("SetLineAndPageCount({lines},{pages})"));
    }
    fn image_setup(&self, rect: &Rect, _image: Option<Rc<dyn BufferInterface>>, flags: i32) {
        self.log
            .borrow_mut()
            .push(format!("ImageSetup({},{},{},{},{flags})", rect.left, rect.top, rect.right, rect.bottom));
    }
}

struct BarFactory {
    log: Rc<RefCell<Vec<String>>>,
    made: RefCell<Vec<Rc<FakeBar>>>,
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
        self.log.borrow_mut().push(format!("CreateScrollbar({id},{orientation},{min},{max},{page})"));
        let b = finish_new(FakeBar { win: Window::new(), log: self.log.clone(), value: Cell::new(0) });
        b.set_area(0, 0, 12, 12);
        self.made.borrow_mut().push(b.clone());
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

#[test]
fn vertical_scrollbar_comes_and_goes_with_the_line_count() {
    let (_wm, main) = setup();
    let cm = av_win::ctrl_mgr::install();
    let log = Rc::new(RefCell::new(Vec::new()));
    let factory = Rc::new(BarFactory { log: log.clone(), made: RefCell::new(Vec::new()) });
    cm.set_factory(Some(factory.clone()));
    let e = add_edit(&main, mono(8, 10), flag::EDITABLE | flag::VSCROLLBAR, 0, 0, 100, 30);
    assert_eq!(e.edit.visible_lines(), 3);
    assert!(log.borrow().is_empty());
    e.set_text_string("a\nb\nc\nd\ne", false);
    // SetText -> TestForPossibleScrollBarAdditionOrRemoval -> AddScrollBar:
    // CreateScrollbar(0, 2, 0, 100, 0), then RecalculateAll,
    // SetScrollBarSizes, SetScrollBarValues(true): range 0..5-3, 5/3+1 pages.
    assert_eq!(
        log.borrow().as_slice(),
        [
            "CreateScrollbar(0,2,0,100,0)",
            "SetMinMax(0,2)",
            "SetLineAndPageCount(2,2)",
            "SetValue(0)",
            "SetMinMax(0,2)",
            "SetLineAndPageCount(2,2)",
            "SetValue(0)",
        ]
    );
    let bar = factory.made.borrow()[0].clone();
    // The bar is a child along the right edge (W + 1 - barW).
    assert!(e.win.children().iter().any(|c| c.win().handle() == bar.win.handle()));
    assert_eq!(bar.get_area(), Rect::new(89, 0, 100, 30));
    assert_eq!(e.edit.visible_size().0, 100 - 12 - 10);
    // The bar's notification (type 3, 0x887113A3, id 0) moves the view.
    bar.value.set(2);
    let mut m = Message::new(msg::COMMAND, 0x8871_13A3, 0, 0);
    assert!(e.do_message(&mut m));
    assert_eq!(e.get_first_visible_line(), 2);
    // Back to one line: RemoveScrollBar.
    e.set_text_string("a", false);
    assert!(e.edit.scrollbars().0.is_none());
    assert_eq!(e.edit.visible_size().0, 90);
    // Scroll image: kept, and given to a new bar with ImageSetup.
    let img: Rc<dyn BufferInterface> = MemBuffer::new(24, 48);
    assert!(e.set_scroll_bar_image_vertical(Some(img), &Rect::new(0, 0, 0, 0)));
    log.borrow_mut().clear();
    e.set_text_string("a\nb\nc\nd\ne", false);
    assert_eq!(log.borrow()[1], "ImageSetup(0,0,24,48,0)");
    assert!(e.get_scroll_bar_image_vertical().0.is_some());
}

#[test]
fn a_missing_scrollbar_clears_its_flag() {
    let (_wm, main) = setup();
    // A control manager whose CreateScrollbar returns null.
    let cm = av_win::ctrl_mgr::install();
    cm.set_factory(Some(Rc::new(NullFactory) as Rc<dyn CtrlFactory>));
    let e = add_edit(&main, mono(8, 10), flag::EDITABLE | flag::VSCROLLBAR, 0, 0, 100, 30);
    e.set_text_string("a\nb\nc\nd\ne", false);
    assert!(e.edit.scrollbars().0.is_none());
    assert!(!e.is_edit_flag_set(flag::VSCROLLBAR));
}

// ---------------------------------------------------------------------------
// Notifications, focus, caret timer
// ---------------------------------------------------------------------------

#[test]
fn notifications_on_change_return_keys_and_focus() {
    let (wm, main) = setup();
    let s = sink(&main);
    let flags = flag::EDITABLE
        | flag::NOTIFY_ON_CHANGE
        | flag::NOTIFY_ON_RETURN
        | flag::NOTIFY_ON_SET_FOCUS
        | flag::NOTIFY_ON_LOST_FOCUS;
    let e = add_edit(&main, mono(8, 16), flags | flag::SINGLE_LINE, 0, 0, 200, 100);
    e.set_notification_target(Some(&as_ref(&s)));
    let h = e.win.handle();
    typed(&e, "a");
    e.on_key_down(vk::BACK, 0);
    e.on_key_down(vk::RETURN, 0);
    // Up / Down on a single-line edit: KEY with the VK.
    e.on_key_down(vk::UP, 0);
    e.on_key_down(vk::DOWN, 0);
    e.set_text_string("x", true);
    e.set_text_string("y", false);
    let other = Rec::new("o", &log());
    assert!(main.child_add(&as_ref(&other)));
    wm.set_focus(Some(&as_ref(&e)));
    wm.set_focus(Some(&as_ref(&other)));
    let got: Vec<(u32, u64, u64, u64)> = s.got.borrow().clone();
    assert_eq!(
        got,
        vec![
            (notify::CHANGED, h, 0, 0),
            (notify::CHANGED, h, 0, 0),
            (notify::KEY, h, 13, 0),
            (notify::KEY, h, 38, 0),
            (notify::KEY, h, 40, 0),
            (notify::CHANGED, h, 0, 0),
            (notify::SET_FOCUS, h, 0, 0),
            (notify::KILL_FOCUS, h, 0, 0),
        ]
    );
    // Codes from the binary.
    assert_eq!(notify::KEY, 0x9B15_52D5);
    assert_eq!(notify::CHANGED.cast_signed(), -1693101352);
    assert_eq!(text_edit::MSG_CARET_BLINK, 1662736076);
    assert_eq!(text_edit::MSG_CURSOR_SCROLL, 1662736077);
}

#[test]
fn caret_blinks_with_the_callback_timer() {
    let (wm, main) = setup();
    set_now(1000);
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE | flag::CARET_VISIBLE, 0, 0, 200, 100);
    // Init: StartPeriodic(caretPeriod >> 1) when visible with 0x41.
    assert!(e.edit.caret_timer().is_running());
    assert_eq!(e.edit.caret_timer().get_period(), 500);
    let step = |t: u32| {
        set_now(t);
        rz::poll_timers();
        wm.process_posted_messages();
    };
    // Without the focus the caret message changes nothing.
    step(1500);
    assert!(!e.edit.caret_on());
    wm.set_focus(Some(&as_ref(&e)));
    step(2000);
    assert!(e.edit.caret_on());
    step(2500);
    assert!(!e.edit.caret_on());
    // Hiding stops the timer (SetFlag(1, false) override), showing restarts it.
    e.hide_window();
    assert!(!e.edit.caret_timer().is_running());
    e.show_window();
    assert!(e.edit.caret_timer().is_running());
    // SetCaretPeriod clamps and restarts through ClearFlag/SetFlag(0x40).
    e.set_caret_period(100);
    assert_eq!(e.get_caret_period(), 250);
    assert_eq!(e.edit.caret_timer().get_period(), 125);
    e.set_caret_period(50000);
    assert_eq!(e.get_caret_period(), 10000);
    // Clearing CARET_VISIBLE stops it.
    e.clear_edit_flag(flag::CARET_VISIBLE);
    assert!(!e.edit.caret_timer().is_running());
    // A key that moves the caret makes it visible at once. Hiding passed the focus on, so focus is taken back here.
    wm.set_focus(Some(&as_ref(&e)));
    e.set_edit_flag(flag::CARET_VISIBLE);
    e.set_text_string("ab", false);
    e.on_key_down(vk::RIGHT, 0);
    assert!(e.edit.caret_on());
    // Shutdown stops the timer.
    e.shutdown();
    assert!(!e.edit.caret_timer().is_running());
}

// ---------------------------------------------------------------------------
// Clipboard
// ---------------------------------------------------------------------------

#[test]
fn copy_cut_and_paste_through_the_clipboard_manager() {
    let (_wm, main) = setup();
    let mut m = framework::clipboard::ClipboardManager::new();
    m.init();
    let cb = Rc::new(text_edit::FrameworkClipboardManager(RefCell::new(m)));
    text_edit::set_clipboard_manager_service(Some(cb.clone()));
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE | flag::ENABLE_CLIPBOARD, 0, 0, 200, 100);
    assert!(e.edit.clipboard().is_some());
    e.set_text_string("hello world", false);
    e.set_selection(0, 5);
    // Without Ctrl nothing happens.
    e.on_key_down(0x43, 0);
    let mut out = Vec::new();
    assert!(!text_edit::ClipboardManagerInterface::get_clipboard_text(&*cb, &mut out, 0));
    ctrl(true);
    e.on_key_down(0x43, 0);
    assert!(text_edit::ClipboardManagerInterface::get_clipboard_text(&*cb, &mut out, 0));
    assert_eq!(out, b"hello".to_vec());
    // Ctrl+X: copy, then OnKeyDown(VK_DELETE, 0).
    e.set_selection(11, 6);
    e.on_key_down(0x58, 0);
    assert_eq!(text(&e), "hello ");
    text_edit::ClipboardManagerInterface::get_clipboard_text(&*cb, &mut out, 0);
    assert_eq!(out, b"world".to_vec());
    // Ctrl+V inserts it.
    e.on_key_down(0x56, 0);
    assert_eq!(text(&e), "hello world");
    // Password mode disables copy.
    e.set_edit_flags(flag::EDITABLE | flag::ENABLE_CLIPBOARD | flag::PASSWORD_MODE);
    e.set_selection(0, 2);
    e.on_key_down(0x43, 0);
    text_edit::ClipboardManagerInterface::get_clipboard_text(&*cb, &mut out, 0);
    assert_eq!(out, b"world".to_vec());
}

// ---------------------------------------------------------------------------
// Paint
// ---------------------------------------------------------------------------

#[test]
fn paint_sequence_text_and_background() {
    let (_wm, main) = setup();
    let font = RecFont::new(8, 16);
    let e = add_edit(&main, font.clone(), flag::EDITABLE | flag::OPAQUE, 10, 20, 210, 120);
    e.set_text_string("ab\ncd", false);
    let _ = take_dc_log(e.as_win());
    font.take();
    assert!(e.on_paint());
    // Opaque drawing sets the colour to the fill colour and fills the area. It then draws one text line per line, with colours 0 and 1 converted from packed RGB to native form. The '\n' is drawn: the test reads `s[end]`.
    assert_eq!(take_dc_log(e.as_win()), vec!["SetColor(0xffffff)", "Fill(0,0,200,100)"]);
    assert_eq!(
        font.draws(),
        vec!["DrawTextLine(5,0,\"ab\\n\",0x0,0x0,true)", "DrawTextLine(5,16,\"cd\",0x0,0x0,true)"]
    );
    // A background image: tiled without edge mode.
    let img: Rc<dyn BufferInterface> = MemBuffer::new(30, 30);
    e.set_background_image(Some(img), false);
    let _ = take_dc_log(e.as_win());
    e.on_paint();
    assert_eq!(take_dc_log(e.as_win())[0], "BltTiled(0,0,30,30 -> 0,0,200,100)");
    // Transparent: no background calls.
    e.set_edit_flags(flag::EDITABLE);
    let _ = take_dc_log(e.as_win());
    e.on_paint();
    assert!(take_dc_log(e.as_win()).is_empty());
}

#[test]
fn paint_sequence_selection_caret_and_outline() {
    let (wm, main) = setup();
    let font = RecFont::new(8, 16);
    let e = add_edit(&main, font.clone(), flag::EDITABLE | flag::OUTLINE, 10, 20, 210, 120);
    e.set_text_string("ab\ncd", false);
    e.set_selection(1, 4);
    // Not focused (and no SHOW_SELECTION_UNFOCUSED): no highlight, no
    // outline.
    let _ = take_dc_log(e.as_win());
    font.take();
    e.on_paint();
    assert!(take_dc_log(e.as_win()).is_empty());
    assert_eq!(font.draws().len(), 2);
    wm.set_focus(Some(&as_ref(&e)));
    let _ = take_dc_log(e.as_win());
    font.take();
    e.on_paint();
    // Partial selections: the line, a highlight rect in colour 7, the
    // selected part in colours 4 and 5.
    assert_eq!(
        font.draws(),
        vec![
            "DrawTextLine(5,0,\"ab\\n\",0x0,0x0,true)",
            "DrawTextLine(13,0,\"b\\n\",0xffffff,0x0,true)",
            "DrawTextLine(5,16,\"cd\",0x0,0x0,true)",
            "DrawTextLine(5,16,\"c\",0xffffff,0x0,true)",
        ]
    );
    assert_eq!(
        take_dc_log(e.as_win()),
        vec![
            "SetColor(0xff000000)",
            "Fill(13,0,29,16)",
            "SetColor(0xff000000)",
            "Fill(5,16,13,32)",
            "PushState",
            "SetLineThickness(1)",
            "SetColor(0xff000000)",
            "Fill(0,0,200,1)",
            "Fill(0,1,1,100)",
            "Fill(200,1,201,100)",
            "Fill(0,100,201,101)",
            "PopState",
        ]
    );
    // The caret (after the blink message turns it on): a line of colour 6
    // at the caret (index 4: line 1, column 1).
    e.set_selection(4, 4);
    let mut m = Message::new(text_edit::MSG_CARET_BLINK, 0, 0, 0);
    e.do_message(&mut m);
    assert!(e.edit.caret_on());
    e.set_caret_color(0x00AB_CDEF);
    e.set_outline_use(false, 0);
    let _ = take_dc_log(e.as_win());
    e.on_paint();
    assert_eq!(
        take_dc_log(e.as_win()),
        vec!["SetColor(0xffabcdef)", "SetLineThickness(1)", "Line(13,16,13,32)", "SetLineThickness(1)"]
    );
    // A whole selected line: the fill spans the line.
    e.set_selection(3, 5);
    e.set_highlight_fill_color(0x12_3456);
    let _ = take_dc_log(e.as_win());
    font.take();
    e.on_paint();
    let dc = take_dc_log(e.as_win());
    assert_eq!(&dc[..2], ["SetColor(0x123456)", "Fill(5,16,21,32)"]);
    assert_eq!(font.draws()[1], "DrawTextLine(5,16,\"cd\",0xffffff,0x0,true)");
}

#[test]
fn password_mode_paints_password_characters() {
    let (_wm, main) = setup();
    let font = RecFont::new(8, 16);
    let e = add_edit(&main, font.clone(), flag::EDITABLE | flag::PASSWORD_MODE, 0, 0, 200, 16);
    assert!(e.is_edit_flag_set(flag::SINGLE_LINE));
    typed(&e, "secret");
    assert_eq!(e.get_caption(), "secret");
    font.take();
    e.on_paint();
    assert_eq!(font.draws(), vec!["DrawTextLine(5,0,\"******\",0x0,0x0,true)"]);
    assert_eq!(e.edit.password_text(), b"******".to_vec());
    // Clicks are measured on the password string (the middle of a
    // character stays before it).
    assert_eq!(e.get_line_and_column_from_position(5 + 20, 4), (0, 2));
    assert_eq!(e.get_line_and_column_from_position(5 + 21, 4), (0, 3));
}

// ---------------------------------------------------------------------------
// InterpretPropertiesWinTextEdit
// ---------------------------------------------------------------------------

fn p_u32(id: u32, v: u32) -> ScriptParam {
    (id, Some(VariantValue::Uint32(v)))
}

fn p_str(id: u32, v: &str) -> ScriptParam {
    (id, Some(VariantValue::String(v.to_string())))
}

#[test]
fn interpret_properties_from_a_script_parameter_list() {
    let (_wm, main) = setup();
    let e = add_edit(&main, mono(8, 10), text_edit::DEFAULT_FLAGS, 0, 0, 200, 45);
    let w = as_ref(&e);
    script_props::set_buffer_loader(Some(Rc::new(|_t, g, i| {
        assert_eq!((g, i), (0x1a, 0x2b));
        let b: Rc<dyn BufferInterface> = MemBuffer::new(16, 64);
        Some(b)
    })));
    let params = vec![
        p_u32(prop::EDITABLE, 1),
        p_u32(prop::WRAPPED, 0),
        p_u32(prop::VSCROLLBAR, 0),
        p_u32(prop::NOTIFY_ON_RETURN, 1),
        p_u32(prop::OUTLINE, 2),
        p_u32(prop::FONT, 0x1234),
        p_str(prop::FORE_COLOR, "(255,0,0)"),
        p_str(prop::BKG_COLOR_HIGHLIGHT, "(0,0,255)"),
        p_str(prop::CARET_COLOR, "(0,255,0)"),
        p_str(prop::OUTLINE_COLOR, "(1,2,3)"),
        p_u32(prop::MAX_TEXT, 20),
        p_str(prop::GUTTERS, "(3,4)"),
        p_u32(prop::OVERWRITE, 1),
        p_u32(prop::CARET_PERIOD, 100),
        p_u32(prop::MAX_UNDO, 7),
        p_str(prop::HSCROLL_IMAGE, "{1a,2b}"),
        p_str(prop::HSCROLL_IMAGE_RECT, "(1,2,3,4)"),
        (prop::AUTOFIT, None),
    ];
    assert!(script_props::interpret(text_edit::IID_IGZWINTEXTEDIT, &w, &params, true));
    // The flag table: `v != 1` clears (outline 2 clears 0x10), `1` sets.
    let f = e.get_edit_flags();
    assert_eq!(f & (flag::EDITABLE | flag::NOTIFY_ON_RETURN), flag::EDITABLE | flag::NOTIFY_ON_RETURN);
    assert_eq!(f & (flag::WRAPPED | flag::VSCROLLBAR), 0);
    assert_eq!(e.edit.font_style_raw(), 0x1234);
    let font_param = e.get_param(script_props::PARAM_GZWIN_FONT).unwrap();
    assert_eq!(*font_param.borrow(), VariantValue::Uint32(0x1234));
    let c = e.edit.colors();
    assert_eq!(c[color_idx::TEXT as usize], 0xFFFF_0000);
    assert_eq!(c[color_idx::HIGHLIGHT_BACKGROUND as usize], 0xFF00_00FF);
    assert_eq!(c[color_idx::CARET as usize], 0xFF00_FF00);
    // outlinecolor: SetOutlineUse(outline != 0, colour) sets the bit again.
    assert_eq!(c[color_idx::OUTLINE as usize], 0xFF01_0203);
    assert!(e.is_edit_flag_set(flag::OUTLINE));
    assert_eq!(e.get_maximum_text_to_allow(), 20);
    assert_eq!((e.get_text_gutter_x(), e.get_text_gutter_y()), (3, 4));
    assert!(!e.get_insert_mode());
    assert_eq!(e.get_caret_period(), 250);
    assert_eq!(e.get_max_undo_level_count(), 7);
    let (img, rect) = e.get_scroll_bar_image_horizontal();
    assert!(img.is_some());
    assert_eq!(rect, Rect::new(1, 2, 3, 4));
    let key = e.get_param(text_edit::props::PARAM_HSCROLL_IMAGE_KEY).unwrap();
    assert_eq!(
        *key.borrow(),
        script_props::void_bytes_raw(&script_props::ResKey::new(0x856D_DBAC, 0x1a, 0x2b).to_bytes())
    );
    let image = e.get_param(script_props::PARAM_GZWIN_IMAGE).unwrap();
    assert_eq!(*image.borrow(), script_props::void_bytes(&[0x1a, 0x2b]));
    assert!(e.get_param(script_props::PARAM_GZWIN_IMAGE + 1).is_none());
    // The other pass: autofit -> SetParam(-623931492, true) and
    // ResizeWindowForExactLineHeights (45 - 2*4 = 37 -> 3 lines + 8 = 38).
    script_props::interpret(text_edit::IID_IGZWINTEXTEDIT, &w, &params, false);
    let fit = e.get_param(text_edit::props::PARAM_SCRIPT_AUTOFIT).unwrap();
    assert_eq!(*fit.borrow(), VariantValue::Bool(true));
    assert_eq!(e.get_h(), 38);
    script_props::interpret(text_edit::IID_IGZWINTEXTEDIT, &w, &[], false);
    let fit = e.get_param(text_edit::props::PARAM_SCRIPT_AUTOFIT).unwrap();
    assert_eq!(*fit.borrow(), VariantValue::Bool(false));
    script_props::set_buffer_loader(None);
}

#[test]
fn interpret_properties_font_by_name_and_bad_image_keys() {
    let (_wm, main) = setup();
    let e = add_edit(&main, mono(8, 10), flag::EDITABLE, 0, 0, 200, 40);
    let w = as_ref(&e);
    let params =
        vec![p_str(prop::FONT, "Arial"), p_str(prop::VSCROLL_IMAGE, "{12}"), p_str(prop::HSCROLL_IMAGE, "{5,6}")];
    text_edit::interpret_properties(&w, &params, true);
    let font_param = e.get_param(script_props::PARAM_GZWIN_FONT).unwrap();
    assert_eq!(*font_param.borrow(), VariantValue::String("Arial".into()));
    // "{12}" fails sscanf("{%x,%x}") == 2; "{5,6}" without a buffer still
    // records the key and the Window image (slot 0).
    assert!(e.get_param(text_edit::props::PARAM_VSCROLL_IMAGE_KEY).is_none());
    assert!(e.get_param(text_edit::props::PARAM_HSCROLL_IMAGE_KEY).is_some());
    assert!(e.get_scroll_bar_image_horizontal().0.is_none());
    // A window that is not a text edit is left alone.
    let other = Rec::new("o", &log());
    let ow = as_ref(&other);
    text_edit::interpret_properties(&ow, &params, true);
    assert!(other.get_param(script_props::PARAM_GZWIN_FONT).is_none());
}

#[test]
fn key_messages_route_through_the_window_manager() {
    let (wm, main) = setup();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE, 0, 0, 200, 100);
    wm.set_focus(Some(&as_ref(&e)));
    let mut c = Message::new(msg::CHARACTER, u64::from(b'q'), 0, 0);
    wm.process_keyboard_message(&mut c);
    let mut c = Message::new(msg::CHARACTER, u64::from(b'r'), 0, 0);
    wm.process_keyboard_message(&mut c);
    let mut k = Message::key(msg::KEY_DOWN, vk::LEFT, 0, 1);
    wm.process_keyboard_message(&mut k);
    let mut k = Message::key(msg::KEY_UP, vk::LEFT, 0, 1);
    wm.process_keyboard_message(&mut k);
    assert_eq!(text(&e), "qr");
    assert_eq!(e.get_insertion_index(), 1);
    // Insert toggles overwrite only with ALLOW_INSERT; overwrite replaces.
    e.on_key_down(vk::INSERT, 0);
    assert!(e.get_insert_mode());
    e.set_edit_flags(flag::EDITABLE | flag::ALLOW_INSERT);
    e.on_key_down(vk::INSERT, 0);
    assert!(!e.get_insert_mode());
    typed(&e, "z");
    assert_eq!(text(&e), "qz");
}

#[test]
fn colour_accessors_convert_between_native_and_packed() {
    let (_wm, main) = setup();
    let e = add_edit(&main, mono(8, 16), flag::EDITABLE, 0, 0, 200, 100);
    // SetFontColor(native): NativeToPacked (alpha 0xFF).
    assert!(e.set_font_color(0x11_2233));
    assert_eq!(e.get_color(color_idx::TEXT), Some(0xFF11_2233));
    assert_eq!(e.get_font_color(color_idx::TEXT), Some(0x11_2233));
    assert!(e.set_font_color_idx(color_idx::DISABLED_TEXT, 0x44_5566));
    assert_eq!(e.get_color(color_idx::DISABLED_TEXT), Some(0xFF44_5566));
    assert!(e.clear_font_color(color_idx::DISABLED_TEXT));
    assert_eq!(e.get_color(color_idx::DISABLED_TEXT), Some(0xFF00_0000));
    assert!(e.clear_font_color(color_idx::OUTLINE));
    assert_eq!(e.get_color(color_idx::OUTLINE), Some(0x4000_0000));
    e.set_caret_color(0x0A0B0C);
    assert_eq!(e.get_caret_color(), Some(0x0A0B0C));
    e.set_outline_use(true, 0x010101);
    assert_eq!(e.get_outline_use(), (true, 0x010101));
    e.set_highlight_fill_color(0xFF12_3456);
    assert_eq!(e.get_color(color_idx::HIGHLIGHT_FILL), Some(0x12_3456));
    assert_eq!(e.get_highlight_fill_color(), 0x12_3456);
    // SetFillColor(Color) invalidates when opaque and returns Window's.
    assert!(e.set_fill_color(0x00_FF00));
    assert_eq!(e.get_fill_color_rgb(), 0x00_FF00);
    // Fonts.
    assert!(e.set_font_style(0));
    assert_eq!(e.get_font_style(), None);
    let f2 = mono(9, 20);
    e.set_font(Some(f2));
    assert_eq!(e.get_line_height(), 20);
    // Sounds: slots above 3 are refused.
    assert!(!e.set_sound_id(4, 1));
    assert!(e.set_sound_id(3, 1));
}

/// A control manager factory that creates nothing.
struct NullFactory;

impl CtrlFactory for NullFactory {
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
    fn create_scrollbar(&self, _: &WinCtrlMgr, _: u32, _: i32, _: i32, _: i32, _: i32) -> Option<WinRef> {
        None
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

/// The shared adapter (the service the framework hosts) and the owning one
/// run the same `GetClipboardText` / `SetClipboardText`.
#[test]
fn shared_clipboard_manager_sees_the_hosted_manager() {
    let mut m = framework::clipboard::ClipboardManager::new();
    m.init();
    let hosted = Rc::new(RefCell::new(m));
    let cb = text_edit::SharedClipboardManager(hosted.clone());
    let mut out = Vec::new();
    assert!(!text_edit::ClipboardManagerInterface::get_clipboard_text(&cb, &mut out, 0));
    assert!(text_edit::ClipboardManagerInterface::set_clipboard_text(&cb, b"abc", 1, 0));
    assert!(text_edit::ClipboardManagerInterface::get_clipboard_text(&cb, &mut out, 0));
    assert_eq!(out, b"abc".to_vec());
    // Visible through the hosted manager itself, and by the "first with text" id.
    use framework::clipboard::CLIPBOARD_TEXT_TYPE;
    assert_eq!(hosted.borrow().get_clipboard(0).unwrap().get_data(CLIPBOARD_TEXT_TYPE).unwrap().data(), b"abc");
    out.clear();
    assert!(text_edit::ClipboardManagerInterface::get_clipboard_text(&cb, &mut out, u32::MAX - 1));
    assert_eq!(out, b"abc".to_vec());
    // 0xFFFFFFFF sets every clipboard and answers false (as the original).
    assert!(!text_edit::ClipboardManagerInterface::set_clipboard_text(&cb, b"zz", 0, u32::MAX));
    assert!(text_edit::ClipboardManagerInterface::get_clipboard_text(&cb, &mut out, 0));
    assert_eq!(out, b"zz".to_vec());
}

/// The SDL hooks drive `GetKeyState`: modifier keys and mouse buttons.
#[test]
fn get_key_state_reads_the_sdl_hooks() {
    text_edit::set_sdl_mod_state_hook(Some(Rc::new(|| kmod::LSHIFT | kmod::CAPS)));
    text_edit::set_sdl_mouse_state_hook(Some(Rc::new(|| 1)));
    assert_eq!(text_edit::get_key_state(16), 0x8000u16.cast_signed());
    assert_eq!(text_edit::get_key_state(17), 0);
    assert_eq!(text_edit::get_key_state(20), 1);
    assert_eq!(text_edit::get_key_state(1), 0x8000u16.cast_signed());
    assert_eq!(text_edit::get_key_state(2), 0);
    text_edit::set_sdl_mod_state_hook(None);
    text_edit::set_sdl_mouse_state_hook(None);
    assert_eq!(text_edit::get_key_state(16), 0);
    assert_eq!(text_edit::get_key_state(1), 0);
}
