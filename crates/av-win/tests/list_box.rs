mod common;
mod value_common;

use std::rc::Rc;

use av_win::com;
use av_win::controls::list_box::{self, ListEntry, WinListBox, WinListBoxInterface, as_list_box, font_color, props};
use av_win::controls::scrollbar::{self, WinScrollbarInterface};
use av_win::flags::ENABLED;
use av_win::ids;
use av_win::message::{Message, msg, vk};
use av_win::platform::{CanvasEvent, WinEventQueue};
use av_win::script_props::{self, ScriptParam};
use av_win::services;
use av_win::testing::MemBuffer;
use av_win::win::{WinInterface, WinRef};
use framework::math::Rect;
use framework::variant::VariantValue;

use common::RecFont;
use framework::cast::*;
use value_common::*;

const SEL: u32 = list_box::NOTIFY_SELECTION_CHANGED;
const DBL: u32 = list_box::NOTIFY_DOUBLE_CLICK;

/// The environment with an 8 x 12 recording font as system font 1754676300
/// (Init takes it).
fn font_env() -> (Env, Rc<RecFont>) {
    let e = env();
    let font = RecFont::new(8, 12);
    services::wcm().expect("wcm").set_system_font(list_box::SYS_FONT_DEFAULT, Some(font.clone()));
    (e, font)
}

/// A list box at (10, 20) .. (110, 82) of the recording parent, ID 77: line
/// height 12, text gutters (3, 1), so (62 - 2) / 12 = 5 visible lines.
fn list(e: &Env) -> Rc<WinListBox> {
    let lb = WinListBox::new(false);
    let w: WinRef = lb.clone();
    e.add(&w, 10, 20, 110, 82);
    lb.set_id(77);
    lb
}

fn fill(lb: &WinListBox, items: &[&str]) {
    for (i, s) in items.iter().enumerate() {
        lb.insert_string(s, -2, 100 + i.trunc::<u32>());
    }
}

fn texts(lb: &WinListBox) -> Vec<String> {
    lb.entries().into_iter().map(|e| e.text).collect()
}

/// The recorded selection / double-click notifications as (code, id, p3).
fn notes(e: &Env) -> Vec<(u32, u64, u64)> {
    e.parent.of_type(msg::COMMAND).into_iter().map(|(c, id, p)| (c.trunc::<u32>(), id, p)).collect()
}

/// A screen point on line `k` (from the top line) of the list box from [`list`].
fn line_point(k: i32) -> (i32, i32) {
    (40, 20 + 1 + 12 * k + 5)
}

#[test]
fn constants_match_the_decompile() {
    // WinCOMDirector ctor: AddCls(1432, CreateWinListBox).
    assert_eq!(list_box::CLSID_GZWIN_LIST_BOX, 1432);
    // The interface lookup: `a2 != 1093805099`.
    assert_eq!(list_box::IID_IGZWINLISTBOX, 1093805099);
    // emit_selection_changed_msg / emit_dblclick_msg: `movl $0x8710e0f, %ecx` / `$0x8710e10`.
    assert_eq!(SEL, 141626895);
    assert_eq!(DBL, 141626896);
    // GetChildAs(0x4377ea2c, 0x61325a2d) everywhere; SetFlag also asks for 0x4377ea2d.
    assert_eq!(list_box::SCROLLBAR_VERTICAL_ID, 1131932204);
    assert_eq!(list_box::SCROLLBAR_HORIZONTAL_ID, 1131932205);
    assert_eq!(list_box::IID_IGZWINSCROLLBAR, 0x6132_5A2D);
    // The constructor sets alpha to 1.0 and the colour to unset (`COLOR_UNSET`).
    assert_eq!(list_box::COLOR_UNSET, 0xDEAD_BEEF);
    // Paint: `movl $0x8000000, 0x8(%rsp)` (DrawTextLine flags).
    assert_eq!(list_box::TEXT_DRAW_FLAGS, 134217728);
    // Init: SystemFont(0x68963c4c), SystemBMP(0xe8963ee5), DefaultColor
    // 0xa8963fad / 0x8963faf / 0x8963fb9 / 0x28963fbc / 0x88963fb4; ctor
    // DefaultColor(0x28963fa8).
    assert_eq!(list_box::SYS_FONT_DEFAULT, 0x6896_3C4C);
    assert_eq!(list_box::SYS_BMP_POPUP_BACKGROUND.cast_unsigned(), 0xE896_3EE5);
    assert_eq!(list_box::COLOR_OUTLINE_1.cast_unsigned(), 0xA896_3FAD);
    assert_eq!(list_box::COLOR_OUTLINE_2, 0x0896_3FAF);
    assert_eq!(list_box::COLOR_FONT_DISABLED, 0x0896_3FB9);
    assert_eq!(list_box::COLOR_FONT_HIGHLIGHT, 0x2896_3FBC);
    assert_eq!(list_box::COLOR_HIGHLIGHT.cast_unsigned(), 0x8896_3FB4);
    assert_eq!(list_box::COLOR_FILL, 0x2896_3FA8);
    // AddScrollBar: CreateScrollbar(…, 2, 0, 0, 0), SetW(16).
    assert_eq!(list_box::SCROLLBAR_DIRECTION, 2);
    assert_eq!(list_box::SCROLLBAR_WIDTH, 16);
    // InterpretPropertiesWinListBox: SetParam(-623931492, …).
    assert_eq!(props::PARAM_AUTO_SIZE, 0xDACF_8F9C);
}

#[test]
fn ctor_defaults_and_interfaces() {
    let _e = env();
    let lb = WinListBox::new(false);
    // The 16 bytes of stored state hold -1, 0, 0, 10.
    assert_eq!(lb.get_selection(), -1);
    assert_eq!(lb.get_visible_lines(), 0);
    assert_eq!(lb.get_index_of_top_line(), 0);
    assert_eq!(lb.get_line_height(), 10);
    assert_eq!(lb.get_line_count(), 0);
    // Not dropped: the sunken rectangle drawing is turned on (`get_draw_sunken_rect`).
    assert!(lb.get_draw_sunken_rect());
    assert!(!lb.get_outline_drawing());
    assert!(!lb.get_drop());
    // The values in these fields, in order, are 3, 0, 3, 1, 1, 0, 1.
    assert_eq!(lb.get_scrollbar_gutters(), (3, 0));
    assert_eq!(lb.get_text_gutters(), (3, 1));
    assert_eq!(lb.are_scroll_bars_enabled(), (true, false));
    assert!(lb.get_highlight_draw_flag());
    assert_eq!(lb.highlight_fill_alpha(), 1.0);
    // 0xdeadbeef everywhere: the getters say "unset".
    assert_eq!(lb.get_highlight_color(), None);
    assert_eq!(lb.get_outline_colors(), None);
    for i in 0..3 {
        assert_eq!(lb.get_font_color(i), None);
    }
    assert_eq!(lb.font_colors_raw(), [0xDEAD_BEEF; 3]);
    assert!(!lb.get_use_post_msg());
    assert!(!lb.get_should_sort());
    assert_eq!(lb.resize_to_contents_flags(), (true, false));
    assert_eq!(lb.last_click_index(), -1);
    // SetFillColor(DefaultColor(680935336)): white.
    assert_eq!(lb.get_fill_color_rgb(), 0x00FF_FFFF);
    // Dropped: outline drawing is turned on (`get_outline_drawing`).
    let dropped = WinListBox::new(true);
    assert!(dropped.get_outline_drawing());
    assert!(!dropped.get_draw_sunken_rect());
    assert!(dropped.get_drop());
    // The interface lookup: the list box interface and Window's.
    assert!(lb.query_interface(list_box::IID_IGZWINLISTBOX));
    assert!(lb.query_interface(ids::IID_IGZWIN));
    assert!(!lb.query_interface(ids::IID_IGZWINCOMBO));
    let w: WinRef = lb.clone();
    assert!(as_list_box(&*w).is_some());
    // The registered factory makes `new WinListBox(0)`.
    let made = com::create_window(list_box::CLSID_GZWIN_LIST_BOX).expect("factory");
    let made = as_list_box(&*made).expect("a list box");
    assert!(!made.get_drop());
    // The interpreter is registered under the control IID.
    assert!(script_props::interpreters().contains(&list_box::IID_IGZWINLISTBOX));
}

#[test]
fn init_takes_the_control_manager_defaults() {
    let (e, font) = font_env();
    let lb = list(&e);
    // SetFont(SystemFont(1754676300)) and the metrics.
    let f = lb.font().expect("system font");
    assert!(Rc::ptr_eq(&(f as Rc<dyn std::any::Any>), &(font.clone() as Rc<dyn std::any::Any>)));
    assert_eq!(lb.get_line_height(), 12);
    assert_eq!(lb.get_visible_lines(), 5);
    // Outline colours: ConvertNativeToPackedRGB(DefaultColor(…)) = 0xFF000000 | rgb.
    assert_eq!(lb.outline_colors_raw(), (0xFF40_4040, 0xFFC0_C0C0));
    assert_eq!(lb.get_outline_colors(), Some((0x40_4040, 0xC0_C0C0)));
    // Font colours 1 and 2 (natives), 0 stays unset.
    assert_eq!(lb.get_font_color(font_color::NORMAL), None);
    assert_eq!(lb.get_font_color(font_color::DISABLED), Some(0xA0_A0A0));
    assert_eq!(lb.get_font_color(font_color::HIGHLIGHT), Some(0xFF_FFFF));
    // The highlight colour is kept packed and read back native.
    assert_eq!(lb.highlight_color_raw(), 0xFFC0_C0C0);
    assert_eq!(lb.get_highlight_color(), Some(0xC0_C0C0));
    // Not dropped: no capture, no popup background.
    assert!(e.wm.get_capture().is_none());
    assert!(lb.popup_background().is_none());
}

#[test]
fn insert_remove_and_modify() {
    let (e, _font) = font_env();
    let lb = list(&e);
    lb.insert_string("b", -2, 2);
    lb.insert_string("d", -2, 4);
    // Index 0 prepends, an index past the end appends, a negative one is 0.
    lb.insert_string("a", 0, 1);
    lb.insert_string("e", 99, 5);
    lb.insert_string("_", -5, 0);
    // Inside: before the node at the index.
    lb.insert_string("c", 3, 3);
    assert_eq!(texts(&lb), ["_", "a", "b", "c", "d", "e"]);
    assert_eq!(lb.get_line_count(), 6);
    assert_eq!(lb.get_string_from_index(3).as_deref(), Some("c"));
    assert_eq!(lb.get_string_from_index(6), None);
    assert_eq!(lb.get_string_from_index(-1), None);
    assert_eq!(lb.get_index_from_string("d"), Some(4));
    assert_eq!(lb.get_index_from_string("D"), None);
    assert_eq!(lb.get_index_from_string_rz("e"), Some(5));
    // RemoveString(int): past the end fails; the text overloads find it first.
    assert!(!lb.remove_string_index(6));
    assert!(lb.remove_string("_"));
    assert!(!lb.remove_string("missing"));
    assert!(lb.remove_string_rz("e"));
    assert_eq!(texts(&lb), ["a", "b", "c", "d"]);
    // ModifyString: the index is clamped, -2 is the last; the data stays.
    assert!(lb.modify_string("B", 1));
    assert!(lb.modify_string("D", 50));
    assert!(lb.modify_string("A", -7));
    assert!(lb.modify_string("last", -2));
    assert_eq!(texts(&lb), ["A", "B", "c", "last"]);
    assert_eq!(lb.entries()[1], ListEntry { text: "B".into(), data: 2 });
    // RemoveAllStrings.
    lb.set_selection(2, false);
    lb.remove_all_strings();
    assert_eq!(lb.get_line_count(), 0);
    assert_eq!(lb.get_selection(), -1);
    assert!(lb.entries().is_empty());
    assert!(!lb.modify_string("x", 0));
}

#[test]
fn negative_index_bugs_of_the_original() {
    let (e, _font) = font_env();
    let lb = list(&e);
    fill(&lb, &["a", "b", "c"]);
    // Removing index -1 finds no node, yet the line count still drops.
    assert!(lb.remove_string_index(-1));
    assert_eq!(lb.get_line_count(), 2);
    assert_eq!(texts(&lb), ["a", "b", "c"]);
    // RemoveString(-2) pops the last item.
    assert!(lb.remove_string_index(-2));
    assert_eq!(texts(&lb), ["a", "b"]);
    assert_eq!(lb.get_line_count(), 1);
    // InsertEntryAtIndex(-1): nothing inserted, lineCount grows.
    assert!(lb.insert_entry_at_index(-1, &ListEntry { text: "x".into(), data: 0 }));
    assert_eq!(texts(&lb), ["a", "b"]);
    assert_eq!(lb.get_line_count(), 2);
}

#[test]
fn selection_rules_and_notifications() {
    let (e, _font) = font_env();
    let lb = list(&e);
    // An empty list: any index becomes -1.
    lb.set_selection(3, true);
    assert_eq!(lb.get_selection(), -1);
    fill(&lb, &["a", "b", "c"]);
    e.parent.clear();
    // Out of range is clamped to the last, negative to 0, -1 stays.
    lb.set_selection(10, true);
    assert_eq!(lb.get_selection(), 2);
    lb.set_selection(-4, false);
    assert_eq!(lb.get_selection(), 0);
    lb.set_selection(-1, true);
    assert_eq!(lb.get_selection(), -1);
    // The notification is sent even when the selection did not change, with
    // the selection sign-extended (`movslq %eax, %r9`).
    lb.set_selection(-1, true);
    lb.set_selection(1, true);
    assert_eq!(notes(&e), [(SEL, 77, 2), (SEL, 77, u64::MAX), (SEL, 77, u64::MAX), (SEL, 77, 1)]);
    // By ID: the first item with the data word; an unknown ID fails.
    e.parent.clear();
    assert!(lb.set_selection_by_id(102, true));
    assert_eq!(lb.get_selection(), 2);
    assert_eq!(lb.get_selection_id(), 102);
    assert!(!lb.set_selection_by_id(999, true));
    assert_eq!(lb.get_selection(), 2);
    assert_eq!(notes(&e), [(SEL, 77, 2)]);
    // Inserting above the selection moves it (notifying); removing below it too.
    e.parent.clear();
    lb.insert_string("top", 0, 9);
    assert_eq!(lb.get_selection(), 3);
    lb.remove_string_index(0);
    assert_eq!(lb.get_selection(), 2);
    assert_eq!(notes(&e), [(SEL, 77, 3), (SEL, 77, 2)]);
    // Removing the selected last item selects the previous one.
    e.parent.clear();
    lb.remove_string_index(2);
    assert_eq!(lb.get_selection(), 1);
    assert_eq!(notes(&e), [(SEL, 77, 1)]);
    // Removing the selected item that is not the last keeps the index.
    lb.set_selection(0, false);
    e.parent.clear();
    lb.remove_string_index(0);
    assert_eq!(lb.get_selection(), 0);
    assert_eq!(texts(&lb), ["b"]);
    assert!(notes(&e).is_empty());
    // A dropped box never notifies.
    let d = WinListBox::new(true);
    d.set_drop(true);
    let dw: WinRef = d.clone();
    let p: WinRef = e.parent.clone();
    dw.set_parent_win(Some(&p));
    d.insert_string("x", -2, 0);
    e.parent.clear();
    d.set_selection(0, true);
    assert!(notes(&e).is_empty());
}

#[test]
fn notifications_can_be_posted() {
    let (e, _font) = font_env();
    let lb = list(&e);
    fill(&lb, &["a", "b"]);
    assert!(lb.set_use_post_msg(true));
    assert!(lb.get_use_post_msg());
    e.parent.clear();
    lb.set_selection(1, true);
    // Posting the message queues it: nothing happens yet, and it is delivered on the next tick.
    assert!(notes(&e).is_empty());
    e.tick();
    assert_eq!(notes(&e), [(SEL, 77, 1)]);
    lb.emit_dblclick_msg();
    e.tick();
    assert_eq!(notes(&e)[1], (DBL, 77, 1));
}

#[test]
fn keyboard_navigation() {
    let (e, _font) = font_env();
    let lb = list(&e);
    let items: Vec<String> = (0..12).map(|i| format!("item{i}")).collect();
    let refs: Vec<&str> = items.iter().map(std::string::String::as_str).collect();
    fill(&lb, &refs);
    let w: WinRef = lb.clone();
    e.wm.set_focus(Some(&w));
    let key = |k: u32| {
        let mut m = Message::key(msg::KEY_DOWN, k, 0, 1);
        e.wm.process_keyboard_message(&mut m);
    };
    lb.set_selection(0, false);
    e.parent.clear();
    // Down / Up move one line and notify once.
    key(vk::DOWN);
    key(vk::DOWN);
    key(vk::UP);
    assert_eq!(lb.get_selection(), 1);
    assert_eq!(notes(&e), [(SEL, 77, 1), (SEL, 77, 2), (SEL, 77, 1)]);
    // Up on the first line: nothing changes, no notification.
    lb.set_selection(0, false);
    e.parent.clear();
    key(vk::UP);
    assert!(notes(&e).is_empty());
    // Page Down: top + visible - 1 becomes the top line, and the selection moves one page below it.
    // Line 9 is not in view, so selecting it makes it the bottom line.
    key(vk::NEXT);
    assert_eq!(lb.get_index_of_top_line(), 5);
    assert_eq!(lb.get_selection(), 9);
    // A second page: the top is clamped to count - visible, the selection to the last line.
    key(vk::NEXT);
    assert_eq!(lb.get_index_of_top_line(), 7);
    assert_eq!(lb.get_selection(), 11);
    // On the last page Page Down does nothing.
    e.parent.clear();
    key(vk::NEXT);
    assert!(notes(&e).is_empty());
    // Page Up: max(top + 1 - visible, 0) is the top and the selection.
    key(vk::PRIOR);
    assert_eq!(lb.get_index_of_top_line(), 3);
    assert_eq!(lb.get_selection(), 3);
    // Return: SetSelection(selection, true) and a double click.
    e.parent.clear();
    key(vk::RETURN);
    assert_eq!(notes(&e), [(SEL, 77, 3), (DBL, 77, 3)]);
    // Other keys (Escape too) go to the notification target: `{5, key, flags, 0}`.
    e.parent.clear();
    let mut m = Message::key(msg::KEY_DOWN, vk::ESCAPE, 2, 1);
    e.wm.process_keyboard_message(&mut m);
    let mut m = Message::key(msg::KEY_DOWN, 'A' as u32, 0, 1);
    e.wm.process_keyboard_message(&mut m);
    let mut m = Message::key(msg::KEY_UP, 'A' as u32, 1, 1);
    e.wm.process_keyboard_message(&mut m);
    assert_eq!(e.parent.of_type(msg::KEY_DOWN), [(27, 2, 0), ('A' as u64, 0, 0)]);
    assert_eq!(e.parent.of_type(msg::KEY_UP), [('A' as u64, 1, 0)]);
    assert_eq!(lb.get_selection(), 3);
}

#[test]
fn type_ahead_is_gz_character_only() {
    let (e, _font) = font_env();
    let lb = list(&e);
    fill(&lb, &["apple", "Banana", "berry", "cherry"]);
    e.parent.clear();
    // The first item beginning with the byte, case-sensitive, notifying.
    assert!(!lb.character('b' as u32));
    assert_eq!(lb.get_selection(), 2);
    lb.character('B' as u32);
    assert_eq!(lb.get_selection(), 1);
    assert!(!lb.scroll_to_first_letter('z' as i8));
    assert_eq!(lb.get_selection(), 1);
    assert_eq!(notes(&e), [(SEL, 77, 2), (SEL, 77, 1)]);
    // A character message reaches the base window's character handler, which the class does not
    // override: nothing happens.
    let mut m = Message::new(msg::CHARACTER, 'c' as u64, 0, 0);
    assert!(!lb.do_message(&mut m));
    assert_eq!(lb.get_selection(), 1);
    // While capturing, Character does nothing.
    let w: WinRef = lb.clone();
    e.wm.set_capture(Some(&w));
    lb.character('c' as u32);
    assert_eq!(lb.get_selection(), 1);
}

#[test]
fn the_scrollbar_follows_the_lines() {
    let (e, _font) = font_env();
    let lb = list(&e);
    fill(&lb, &["0", "1", "2", "3", "4"]);
    // Five lines fit: no scrollbar.
    assert!(lb.vertical_scrollbar().is_none());
    // The sixth adds it through WCM()->CreateScrollbar: ID 0x4377EA2C, 16
    // wide on the right edge, in front.
    lb.insert_string("5", -2, 0);
    let w = lb.vertical_scrollbar().expect("scrollbar");
    assert_eq!(w.get_id(), list_box::SCROLLBAR_VERTICAL_ID);
    assert_eq!(w.get_area(), Rect::new(84, 0, 100, 62));
    assert!(std::rc::Rc::ptr_eq(&lb.win.children()[0], &w));
    let sb = scrollbar::as_scrollbar(&*w).expect("cIGZWinScrollbar");
    assert_eq!(sb.get_orientation(), 2);
    // SetScrollBarValue: SetMinMax(0, count - visible), SetLineAndPageCount(that, count / visible + 1).
    assert_eq!(sb.get_min_max(), (0, 1));
    assert_eq!(sb.get_line_and_page_count(), (1, 2));
    fill(&lb, &["6", "7", "8", "9"]);
    assert_eq!(sb.get_min_max(), (0, 5));
    assert_eq!(sb.get_line_and_page_count(), (5, 3));
    // SetIndexOfTopLine is clamped to the last page and mirrored in the scrollbar.
    lb.set_index_of_top_line(3);
    assert_eq!(WinScrollbarInterface::get_value(sb), 3);
    lb.set_index_of_top_line(40);
    assert_eq!(lb.get_index_of_top_line(), 5);
    assert_eq!(WinScrollbarInterface::get_value(sb), 5);
    lb.set_index_of_top_line(-3);
    assert_eq!(lb.get_index_of_top_line(), 0);
    // ScrollToEnd / ScrollToStart.
    assert!(lb.scroll_to_end());
    assert_eq!(lb.get_index_of_top_line(), 5);
    assert!(lb.scroll_to_start());
    assert_eq!(lb.get_index_of_top_line(), 0);
    // PutIndexInView: below the view the index becomes the bottom line.
    lb.put_index_in_view(7);
    assert_eq!(lb.get_index_of_top_line(), 3);
    assert!(lb.is_index_in_view(7));
    assert!(!lb.is_index_in_view(2));
    lb.put_index_in_view(1);
    assert_eq!(lb.get_index_of_top_line(), 1);
    // The text area leaves the scrollbar and its gutter out.
    let mut r = Rect::new(0, 0, 0, 0);
    lb.get_text_area(&mut r);
    assert_eq!(r, Rect::new(3, 1, 100 - 3 - 16 - 3, 61));
    // Clicking the scrollbar's next button moves its value; Paint reads
    // the top line back from it.
    let (sx, sy) = (10 + 84 + 8, 20 + 62 - 5);
    e.mouse(msg::MOUSE_DOWN_L, sx, sy, 0);
    e.mouse(msg::MOUSE_UP_L, sx, sy, 0);
    assert_eq!(WinScrollbarInterface::get_value(sb), 2);
    assert_eq!(lb.get_index_of_top_line(), 1);
    lb.on_paint();
    assert_eq!(lb.get_index_of_top_line(), 2);
    // Disabling the box disables the scrollbar (SetFlag(2) on both IDs).
    lb.set_flag(ENABLED, false);
    assert!(!w.is_enabled());
    lb.set_flag(ENABLED, true);
    assert!(w.is_enabled());
    // When the lines fit again RemoveString deletes the scrollbar, top line 0.
    for _ in 0..5 {
        lb.remove_string_index(0);
    }
    assert!(lb.vertical_scrollbar().is_none());
    assert_eq!(lb.get_index_of_top_line(), 0);
    // EnableScrollBar(false, …) keeps it from being added.
    lb.enable_scroll_bar(false, false);
    fill(&lb, &["a", "b", "c"]);
    assert!(lb.vertical_scrollbar().is_none());
}

#[test]
fn scrollbar_image_setup() {
    let (e, _font) = font_env();
    let lb = list(&e);
    let img: Rc<dyn av_win::draw::BufferInterface> = MemBuffer::new(192, 32);
    // Stored even without a scrollbar; an empty rect means the image's area.
    assert!(lb.set_scroll_bar_image_vertical(Some(img.clone()), &Rect::new(0, 0, 0, 0)));
    assert!(!lb.set_scroll_bar_image_horizontal(Some(img.clone()), &Rect::new(0, 0, 1, 1)));
    fill(&lb, &["0", "1", "2", "3", "4", "5"]);
    let w = lb.vertical_scrollbar().expect("scrollbar");
    let sb = scrollbar::as_scrollbar(&*w).expect("scrollbar");
    // ImageSetup(image area, image, 0): a twelfth of 192, the vertical half of the strip.
    let mut r = Rect::new(0, 0, 0, 0);
    let mut im = None;
    let mut extra = 0;
    assert!(WinScrollbarInterface::get_image(sb, &mut r, &mut im, &mut extra));
    assert_eq!(r, Rect::new(96, 0, 112, 32));
    // With a rect, that rect is used.
    lb.set_scroll_bar_image_vertical(Some(img.clone()), &Rect::new(0, 0, 120, 20));
    WinScrollbarInterface::get_image(sb, &mut r, &mut im, &mut extra);
    assert_eq!(r, Rect::new(60, 0, 70, 20));
}

#[test]
fn mouse_selects_and_double_clicks() {
    let (e, _font) = font_env();
    let lb = list(&e);
    fill(&lb, &["a", "b", "c", "d"]);
    e.parent.clear();
    let (x, y) = line_point(1);
    // Down: capture, select (notifying), remember the line, start the timer.
    e.mouse(msg::MOUSE_DOWN_L, x, y, 0);
    let w: WinRef = lb.clone();
    assert!(e.wm.get_capture().is_some_and(|c| std::rc::Rc::ptr_eq(&c, &w)));
    assert_eq!(lb.get_selection(), 1);
    assert_eq!(lb.last_click_index(), 1);
    // Moving does nothing when not dropped.
    e.mouse(msg::MOUSE_MOVE, line_point(3).0, line_point(3).1, 0);
    assert_eq!(lb.get_selection(), 1);
    // Up: the capture is released, no double click yet.
    e.mouse(msg::MOUSE_UP_L, x, y, 0);
    assert!(e.wm.get_capture().is_none());
    assert_eq!(notes(&e), [(SEL, 77, 1)]);
    // A second down on the same line within 750 ms (WCM default) arms the
    // double click; the up reports it and resets the click state.
    e.advance(300);
    e.mouse(msg::MOUSE_DOWN_L, x, y, 0);
    assert!(lb.double_click_pending());
    e.mouse(msg::MOUSE_UP_L, x, y, 0);
    assert_eq!(notes(&e), [(SEL, 77, 1), (DBL, 77, 1)]);
    assert!(!lb.double_click_pending());
    assert_eq!(lb.last_click_index(), -1);
    // A third click right after only remembers the line.
    e.advance(100);
    e.mouse(msg::MOUSE_DOWN_L, x, y, 0);
    e.mouse(msg::MOUSE_UP_L, x, y, 0);
    assert_eq!(notes(&e).len(), 2);
    // Too slow (`jae`: elapsed must be below the time).
    e.advance(750);
    e.mouse(msg::MOUSE_DOWN_L, x, y, 0);
    e.mouse(msg::MOUSE_UP_L, x, y, 0);
    assert_eq!(notes(&e).len(), 2);
    // Within the time but another line: a selection change, no double click.
    e.advance(100);
    let (x2, y2) = line_point(2);
    e.mouse(msg::MOUSE_DOWN_L, x2, y2, 0);
    e.mouse(msg::MOUSE_UP_L, x2, y2, 0);
    assert_eq!(notes(&e), [(SEL, 77, 1), (DBL, 77, 1), (SEL, 77, 2)]);
    // The control manager's double-click time is read on every down.
    services::wcm().unwrap().set_double_click_time_milliseconds(50);
    e.advance(100);
    e.mouse(msg::MOUSE_DOWN_L, x2, y2, 0);
    e.mouse(msg::MOUSE_UP_L, x2, y2, 0);
    assert_eq!(notes(&e).len(), 3);
    // Below the last line the click is clamped to it.
    e.advance(1000);
    e.mouse(msg::MOUSE_DOWN_L, 40, 80, 0);
    e.mouse(msg::MOUSE_UP_L, 40, 80, 0);
    assert_eq!(lb.get_selection(), 3);
}

#[test]
fn item_index_from_cursor_position() {
    let (e, _font) = font_env();
    let lb = list(&e);
    assert_eq!(lb.get_item_index_from_cursor_position(5, 5, true), -1);
    fill(&lb, &["a", "b", "c"]);
    // (y - textGutterV) / lineHeight + top.
    assert_eq!(lb.get_item_index_from_cursor_position(5, 1, false), 0);
    assert_eq!(lb.get_item_index_from_cursor_position(5, 13, false), 1);
    // Past the last line: the last (clamped) or -1.
    assert_eq!(lb.get_item_index_from_cursor_position(5, 40, true), 2);
    assert_eq!(lb.get_item_index_from_cursor_position(5, 40, false), -1);
    // Above the box: 0 when clamping; without, the division truncates toward zero.
    assert_eq!(lb.get_item_index_from_cursor_position(5, -30, true), 0);
    assert_eq!(lb.get_item_index_from_cursor_position(5, -5, false), 0);
    assert_eq!(lb.get_item_index_from_cursor_position(5, -30, false), -2);
}

#[test]
fn paint_sequence() {
    let (e, font) = font_env();
    let lb = list(&e);
    fill(&lb, &["One", "Two", "Three"]);
    lb.set_selection(1, false);
    lb.set_font_color(font_color::NORMAL, 0x11_1111);
    e.take_log();
    font.take();
    lb.on_paint();
    let r = Rect::new(0, 0, 100, 62);
    let outline1 = 0xFF40_4040u32;
    let outline2 = 0xFFC0_C0C0u32;
    let want: Vec<String> = vec![
        // The fill colour (GetFillColorRGB) over the text area.
        "SetColor(0xffffff)".into(),
        format!("Fill({},{},{},{})", r.left, r.top, r.right, r.bottom),
        // The highlight bar of line 1: (l + 1, 1 * 12 + t + 1, r - 1, min(+12, b)).
        "SetColor(0xffc0c0c0)".into(),
        "Fill(1,13,99,25)".into(),
        // Draw3DRectangleOutline(dc, r, outline 1, outline 2).
        format!("SetColor({outline1:#x})"),
        "Fill(0,0,100,1)".into(),
        "Fill(0,0,1,62)".into(),
        format!("SetColor({outline2:#x})"),
        "Fill(1,61,100,62)".into(),
        "Fill(99,1,100,62)".into(),
    ];
    assert_eq!(e.take_log(), want);
    // The lines: x = l + gutterH, y = t + gutterV + (12 - 12) / 2, one line
    // height apart; the selected line in font colour 2 (white), the others
    // in colour 0; flags 0x8000000, no clip.
    assert_eq!(
        font.draws(),
        [
            "DrawTextLine(3,1,\"One\",0x111111,0x8000000,false)",
            "DrawTextLine(3,13,\"Two\",0xffffff,0x8000000,false)",
            "DrawTextLine(3,25,\"Three\",0x111111,0x8000000,false)",
        ]
    );
}

#[test]
fn paint_variants() {
    let (e, font) = font_env();
    let lb = list(&e);
    fill(&lb, &["#FF8000Orange", "##Hash", "#12", "Plain"]);
    // No highlight unless the alpha is exactly 1.0.
    lb.set_selection(3, false);
    lb.set_highlight_fill_alpha(0.5);
    assert_eq!(lb.highlight_fill_alpha(), 0.5);
    lb.set_highlight_fill_alpha(7.0);
    assert_eq!(lb.highlight_fill_alpha(), 1.0);
    lb.set_highlight_fill_alpha(-1.0);
    assert_eq!(lb.highlight_fill_alpha(), 0.0);
    lb.set_highlight_fill_alpha(f32::NAN);
    assert!(lb.highlight_fill_alpha().is_nan());
    lb.set_highlight_fill_alpha(0.5);
    // The plain outline (SetOutlineDrawing) instead of the sunken rect.
    lb.set_outline_drawing(true);
    assert!(!lb.get_draw_sunken_rect());
    e.take_log();
    font.take();
    lb.on_paint();
    let log = e.take_log();
    assert_eq!(log[0..2], ["SetColor(0xffffff)", "Fill(0,0,100,62)"]);
    // DrawRectangleOutline(dc, r, outline 1, 1).
    assert_eq!(
        log[2..],
        [
            "PushState",
            "SetLineThickness(1)",
            "SetColor(0xff404040)",
            "Fill(0,0,100,1)",
            "Fill(0,1,1,62)",
            "Fill(100,1,101,62)",
            "Fill(0,62,101,63)",
            "PopState",
        ]
    );
    // `#RRGGBB` is a colour, built from its red, green and blue components. The text keeps the trailing NUL that is appended before parsing.
    // `##` is a literal `#`; a shorter `#` text is not drawn. No font colour is set: colour 0.
    assert_eq!(
        font.draws(),
        [
            "DrawTextLine(3,1,\"Orange\\0\",0xff8000,0x8000000,false)",
            "DrawTextLine(3,13,\"#Hash\",0x0,0x8000000,false)",
            // The selected line (3) uses font colour 2 even without a highlight bar.
            "DrawTextLine(3,37,\"Plain\",0xffffff,0x8000000,false)",
        ]
    );
    // Disabled: colour 1 for every line, `#RRGGBB` only cut off.
    lb.set_flag(ENABLED, false);
    font.take();
    lb.on_paint();
    assert_eq!(
        font.draws(),
        [
            "DrawTextLine(3,1,\"Orange\",0xa0a0a0,0x8000000,false)",
            "DrawTextLine(3,13,\"#Hash\",0xa0a0a0,0x8000000,false)",
            "DrawTextLine(3,37,\"Plain\",0xa0a0a0,0x8000000,false)",
        ]
    );
    // A line background is tiled instead of the fill colour, and the line
    // height grows to its height.
    lb.set_flag(ENABLED, true);
    let bg: Rc<dyn av_win::draw::BufferInterface> = MemBuffer::new(8, 20);
    lb.set_line_item_background_buffer(Some(bg));
    assert_eq!(lb.get_line_height(), 12);
    lb.set_minimum_line_height(4);
    assert_eq!(lb.get_line_height(), 20);
    assert_eq!(lb.get_visible_lines(), 3);
    e.take_log();
    font.take();
    lb.on_paint();
    assert_eq!(e.take_log()[0], "BltTiled(0,0,8,20 -> 0,0,100,62)");
    // y = t + 1 + (20 - 12) / 2 = 5, 20 apart, at most 3 lines (the third,
    // "#12", draws nothing).
    assert_eq!(font.draws().len(), 2);
    assert!(font.draws()[1].starts_with("DrawTextLine(3,25,"));
    // Text is cut to what fits: (100 - 3 - 3) / 8 = 11 characters.
    lb.modify_string("abcdefghijklmnopq", 0);
    font.take();
    lb.on_paint();
    assert!(font.draws()[0].contains("\"abcdefghijk\""));
    // Without a font only the background (and highlight) are drawn.
    lb.set_font(None);
    e.take_log();
    lb.on_paint();
    assert_eq!(e.take_log(), ["BltTiled(0,0,8,20 -> 0,0,100,62)"]);
}

#[test]
fn font_colour_setter_repaints_only_on_no_change() {
    let (e, _font) = font_env();
    let lb = list(&e);
    lb.win.set_invalid_raw(false);
    // The colour is stored. The control only invalidates itself and its parents when the colour was already set to that value.
    assert!(lb.set_font_color(font_color::NORMAL, 0x12_3456));
    assert!(!lb.win.is_invalid());
    assert!(lb.set_font_color(font_color::NORMAL, 0x12_3456));
    assert!(lb.win.is_invalid());
    assert!(!lb.set_font_color(3, 1));
    assert_eq!(lb.get_font_color(3), None);
    // ClearFontColor: SetFontColor(index, 0xDEADBEEF).
    assert!(lb.clear_font_color(font_color::NORMAL));
    assert_eq!(lb.get_font_color(font_color::NORMAL), None);
}

#[test]
fn sort_is_libcxx_std_sort() {
    let (e, _font) = font_env();
    let lb = list(&e);
    for (i, s) in ["pear", "Apple", "fig", "apple", "banana"].iter().enumerate() {
        lb.insert_string(s, -2, i.trunc::<u32>());
    }
    lb.set_selection(2, false);
    e.parent.clear();
    // strcmp order (case-sensitive bytes); the selected text is selected
    // again (notifying).
    lb.set_should_sort();
    assert!(lb.get_should_sort());
    assert_eq!(texts(&lb), ["Apple", "apple", "banana", "fig", "pear"]);
    assert_eq!(lb.get_selection(), 3);
    assert_eq!(notes(&e), [(SEL, 77, 3)]);
    // SetShouldSort only sorts once; later inserts stay where they go.
    lb.insert_string("aaa", 0, 9);
    lb.set_should_sort();
    assert_eq!(lb.get_string_from_index(0).as_deref(), Some("aaa"));
    // std::sort is not stable. With seven items it takes the partition path: the median of elements 0, 3 and 6 is chosen, then an unguarded partition and two three-element sorts leave equal texts in this order.
    lb.remove_all_strings();
    for (i, s) in ["b", "a", "b", "a", "b", "a", "b"].iter().enumerate() {
        lb.insert_string(s, -2, i.trunc::<u32>());
    }
    lb.sort();
    let data: Vec<u32> = lb.entries().iter().map(|e| e.data).collect();
    assert_eq!(data, [3, 1, 5, 0, 4, 2, 6]);
}

#[test]
fn resize_window_for_exact_line_heights() {
    let (e, _font) = font_env();
    let lb = list(&e);
    lb.set_h(70);
    // (70 - 2) / 12 = 5 lines: 5 * 12 + 2.
    assert!(lb.resize_window_for_exact_line_heights());
    assert_eq!(lb.get_h(), 62);
    assert_eq!(lb.get_visible_lines(), 5);
    // A zero line height: false.
    lb.set_font(None);
    assert_eq!(lb.get_line_height(), 0);
    assert!(!lb.resize_window_for_exact_line_heights());
    // The resizes to the contents only apply to a dropped box.
    assert!(!lb.resize_box_to_fit_contents());
    assert!(!lb.resize_box_to_fit_contents_horizontal());
}

/// A dropped box (WinCombo's popup) inside a 300 x 100 container at
/// (0, 0) of the parent; the canvas queue records `end_dialog`'s posts.
struct Popup {
    e: Env,
    container: Rc<Recorder>,
    lb: Rc<WinListBox>,
    canvas: Rc<WinEventQueue>,
}

fn popup(items: usize) -> Popup {
    let (e, _font) = font_env();
    let (canvas, _sender) = WinEventQueue::new();
    e.wm.set_canvas(Some(canvas.clone()));
    let container = Recorder::new();
    let cw: WinRef = container.clone();
    e.add(&cw, 0, 0, 300, 100);
    let lb = WinListBox::new(true);
    lb.set_id(55);
    let w: WinRef = lb.clone();
    assert!(cw.child_add(&w));
    w.set_area(10, 10, 110, 72);
    for i in 0..items {
        lb.insert_string(&format!("item{i}"), -2, i.trunc::<u32>());
    }
    container.clear();
    Popup { e, container, lb, canvas }
}

impl Popup {
    fn ended(&self) -> Vec<u64> {
        let mut out = Vec::new();
        while let Some(ev) = self.canvas.pop() {
            if let CanvasEvent::Private { code, data1, data2 } = ev {
                assert_eq!(code, av_win::mgr::WIN32_END_MODAL);
                assert_eq!(data1, self.lb.win.handle());
                out.push(data2);
            }
        }
        out
    }
}

#[test]
fn dropped_box_follows_and_ends() {
    let p = popup(4);
    let lb = &p.lb;
    // Init captured the mouse. Four lines are fewer than the five visible
    // ones: ResizeBoxToFitContents leaves the box as it is.
    let w: WinRef = lb.clone();
    assert!(p.e.wm.get_capture().is_some_and(|c| std::rc::Rc::ptr_eq(&c, &w)));
    assert_eq!(lb.get_h(), 62);
    // Hovering selects without a notification.
    p.e.mouse(msg::MOUSE_MOVE, 40, 10 + 1 + 12 * 2 + 3, 0);
    assert_eq!(lb.get_selection(), 2);
    assert!(p.container.of_type(msg::COMMAND).is_empty());
    // A click on a line ends the dialog with that line.
    p.e.mouse(msg::MOUSE_DOWN_L, 40, 10 + 1 + 12 + 3, 0);
    assert_eq!(p.ended(), [1]);
    // A click outside ends it with -1 (zero-extended).
    p.e.mouse(msg::MOUSE_DOWN_L, 250, 90, 0);
    assert_eq!(p.ended(), [0xFFFF_FFFF]);
    // Keys: Return ends with the selection, Escape with -1, others are swallowed.
    let mut m = Message::key(msg::KEY_DOWN, vk::RETURN, 0, 1);
    assert!(lb.do_message(&mut m));
    let mut m = Message::key(msg::KEY_DOWN, vk::ESCAPE, 0, 1);
    assert!(lb.do_message(&mut m));
    let mut m = Message::key(msg::KEY_DOWN, 'A' as u32, 0, 1);
    assert!(lb.do_message(&mut m));
    let mut m = Message::key(msg::KEY_UP, 'A' as u32, 0, 1);
    assert!(lb.do_message(&mut m));
    assert_eq!(p.ended(), [2, 0xFFFF_FFFF]);
    assert!(p.container.of_type(msg::KEY_DOWN).is_empty());
    // Down moves the selection, without a notification.
    let mut m = Message::key(msg::KEY_DOWN, vk::DOWN, 0, 1);
    lb.do_message(&mut m);
    assert_eq!(lb.get_selection(), 3);
    assert!(p.container.of_type(msg::COMMAND).is_empty());
    // end_dialog of a box that is not dropped does nothing.
    lb.set_drop(false);
    assert!(!lb.end_dialog(1));
    assert!(p.ended().is_empty());
}

#[test]
fn dropped_box_takes_the_popup_background() {
    let (e, _font) = font_env();
    let bmp: Rc<dyn av_win::draw::BufferInterface> = MemBuffer::new(30, 30);
    services::wcm().unwrap().set_system_bmp(list_box::SYS_BMP_POPUP_BACKGROUND, Some(bmp.clone()));
    let lb = WinListBox::new(true);
    lb.insert_string("x", -2, 0);
    let w: WinRef = lb.clone();
    e.add(&w, 10, 10, 60, 40);
    assert!(lb.popup_background().is_some());
    // Paint draws it with DrawBltEdge, a third of the image as the tile.
    e.take_log();
    lb.on_paint();
    let log = e.take_log();
    assert_eq!(log[2], "PushState");
    assert_eq!(log[3], "SetColor(0xffffffff)");
    assert_eq!(log[4], "Blt(0,0,10,10 -> 0,0,10,10)");
}

#[test]
fn dropped_box_forwards_to_its_scrollbar() {
    // 12 items in a 100 high container: the box stops at 100 - 10 - 2 =
    // 88, takes a scrollbar and a whole number of lines (7 * 12 + 2).
    let p = popup(12);
    let lb = &p.lb;
    assert_eq!(lb.get_h(), 86);
    assert_eq!(lb.get_visible_lines(), 7);
    let w = lb.vertical_scrollbar().expect("scrollbar");
    let sb = scrollbar::as_scrollbar(&*w).expect("scrollbar");
    assert_eq!(w.get_area(), Rect::new(84, 0, 100, 86));
    let lbw: WinRef = lb.clone();
    let capture_is_box = |e: &Env| e.wm.get_capture().is_some_and(|c| std::rc::Rc::ptr_eq(&c, &lbw));
    // A down on the next button goes to the scrollbar, which captures; the box records that the
    // capture is the scrollbar and captures again.
    let (bx, by) = (10 + 84 + 8, 10 + 86 - 5);
    p.e.mouse(msg::MOUSE_DOWN_L, bx, by, 0);
    assert_eq!(WinScrollbarInterface::get_value(sb), 1);
    assert!(lb.scrollbar_has_mouse());
    assert!(capture_is_box(&p.e));
    assert!(p.ended().is_empty());
    // The up goes to the scrollbar too (handed the capture first); it releases it, and the capture
    // is not the scrollbar, so the flag is still set.
    p.e.mouse(msg::MOUSE_UP_L, bx, by, 0);
    assert_eq!(sb.pressed_part(), scrollbar::hit::NONE);
    assert!(lb.scrollbar_has_mouse());
    assert!(capture_is_box(&p.e));
    // So the following moves keep going to the scrollbar and hovering no
    // longer changes the selection (original behaviour).
    lb.set_selection(0, false);
    p.e.mouse(msg::MOUSE_MOVE, 40, 10 + 1 + 12 * 3 + 3, 0);
    assert_eq!(lb.get_selection(), 0);
    assert!(lb.scrollbar_has_mouse());
    // A down on a line still ends the dialog (the top line is still 0: it
    // is read back from the scrollbar only by Paint).
    p.e.mouse(msg::MOUSE_DOWN_L, 40, 10 + 1 + 12 * 3 + 3, 0);
    assert_eq!(p.ended(), [3]);
}

#[test]
fn dropped_box_resizes_horizontally() {
    let (e, _font) = font_env();
    let lb = WinListBox::new(true);
    let w: WinRef = lb.clone();
    e.add(&w, 0, 0, 50, 50);
    fill(&lb, &["ab", "abcdef", "abc"]);
    // The widest GetStringVisibleWidth (6 * 8) plus both horizontal gutters.
    assert!(lb.resize_box_to_fit_contents_horizontal());
    assert_eq!(lb.get_w(), 48 + 6);
    assert_eq!(lb.resize_to_contents_flags(), (true, true));
    // From now on inserts resize horizontally too.
    lb.insert_string("abcdefghij", -2, 0);
    assert_eq!(lb.get_w(), 80 + 6);
    // An empty list: 1 + gutters.
    lb.remove_all_strings();
    lb.resize_box_to_fit_contents_horizontal();
    assert_eq!(lb.get_w(), 1 + 6);
}

fn uint(id: u32, v: u32) -> ScriptParam {
    (id, Some(VariantValue::Uint32(v)))
}

fn string(id: u32, v: &str) -> ScriptParam {
    (id, Some(VariantValue::String(v.to_string())))
}

#[test]
fn interpret_properties_like_a_ui_script() {
    let (e, _font) = font_env();
    let other = RecFont::new(6, 10);
    services::wcm().unwrap().set_system_font(0x1234, Some(other.clone()));
    let lb = list(&e);
    let w: WinRef = lb.clone();
    // The pre pass: scrollbars, font, colours, outline, gutters, drop.
    let pre: Vec<ScriptParam> = vec![
        uint(props::VERTICAL_SCROLLBAR, 0),
        uint(props::HORIZONTAL_SCROLLBAR, 1),
        uint(props::FONT, 0x1234),
        string(props::COLOR_NORMAL, "(1,2,3)"),
        string(props::COLOR_DISABLED, "(4,5,6)"),
        string(props::COLOR_HIGHLIGHT, "(7,8,9)"),
        string(props::HIGHLIGHT_COLOR, "(10,20,30)"),
        uint(props::SUNKEN, 0),
        uint(props::OUTLINE, 1),
        string(props::OUTLINE_COLORS, "(255,0,0)(0,255,0)"),
        string(props::SCROLLBAR_GUTTERS, "(5,6)"),
        string(props::TEXT_GUTTERS, "(2,0)"),
    ];
    assert!(script_props::interpret(list_box::IID_IGZWINLISTBOX, &w, &pre, true));
    assert_eq!(lb.are_scroll_bars_enabled(), (false, true));
    assert_eq!(lb.get_line_height(), 10);
    // SetWinFont(win, id, 0): param -89932155 = uint32 id.
    let fp = w.get_param(script_props::PARAM_GZWIN_FONT).expect("font param");
    assert_eq!(*fp.borrow(), VariantValue::Uint32(0x1234));
    assert_eq!(lb.get_font_color(0), Some(0x01_0203));
    assert_eq!(lb.get_font_color(1), Some(0x04_0506));
    assert_eq!(lb.get_font_color(2), Some(0x07_0809));
    assert_eq!(lb.get_highlight_color(), Some(0x0A_141E));
    // 61451 is read after 61465: SetDrawSunkenRect(false) clears the outline again.
    assert!(!lb.get_outline_drawing());
    assert!(!lb.get_draw_sunken_rect());
    assert_eq!(lb.get_outline_colors(), Some((0xFF_0000, 0x00_FF00)));
    assert_eq!(lb.get_scrollbar_gutters(), (5, 6));
    assert_eq!(lb.get_text_gutters(), (2, 0));
    // Absent 1026 enables the vertical scrollbar; a font name is only recorded.
    let pre2: Vec<ScriptParam> = vec![string(props::FONT, "main9"), uint(props::DROP, 1)];
    script_props::interpret(list_box::IID_IGZWINLISTBOX, &w, &pre2, true);
    assert_eq!(lb.are_scroll_bars_enabled(), (true, false));
    let fp = w.get_param(script_props::PARAM_GZWIN_FONT).expect("font param");
    assert_eq!(*fp.borrow(), VariantValue::String("main9".into()));
    assert!(lb.get_drop());
    lb.set_drop(false);
    // The post pass: items (string values of 1282, appended), sort, selection.
    let post: Vec<ScriptParam> = vec![
        string(props::ITEM, "zeta"),
        uint(props::ITEM, 5),
        string(props::ITEM, "alpha"),
        string(props::ITEM, "mid"),
        uint(props::SORT, 1),
        uint(props::SELECTION, 1),
        uint(props::TOP_LINE, 0),
    ];
    script_props::interpret(list_box::IID_IGZWINLISTBOX, &w, &post, false);
    assert_eq!(texts(&lb), ["alpha", "mid", "zeta"]);
    assert!(lb.get_should_sort());
    assert_eq!(lb.get_selection(), 1);
    let ap = w.get_param(props::PARAM_AUTO_SIZE).expect("auto size param");
    assert_eq!(*ap.borrow(), VariantValue::Bool(false));
    // 772 records true and runs the resizes.
    let post2: Vec<ScriptParam> = vec![(props::AUTO_SIZE, None)];
    script_props::interpret(list_box::IID_IGZWINLISTBOX, &w, &post2, false);
    let ap = w.get_param(props::PARAM_AUTO_SIZE).expect("auto size param");
    assert_eq!(*ap.borrow(), VariantValue::Bool(true));
    // A window that is not a list box is left alone.
    let other_w: WinRef = e.parent.clone();
    script_props::interpret(list_box::IID_IGZWINLISTBOX, &other_w, &post, false);
    assert!(other_w.get_param(props::PARAM_AUTO_SIZE).is_none());
}

#[test]
fn destroying_the_box_shuts_it_down() {
    let (e, _font) = font_env();
    let lb = list(&e);
    fill(&lb, &["a", "b", "c", "d", "e", "f"]);
    let sb = lb.vertical_scrollbar().expect("scrollbar");
    let w: WinRef = lb.clone();
    // ChildDelete → DestroyWindow → Shutdown (HideWindow, releases), the
    // scrollbar goes with it.
    e.parent.child_delete(&w);
    assert!(!lb.is_visible());
    assert!(lb.font().is_none());
    assert!(!e.wm.is_window_valid(Some(&sb)) || sb.get_parent_win().is_none());
}
