#[allow(clippy::duplicate_mod, reason = "each test binary compiles its own copy of the shared support module")]
mod common;
#[allow(clippy::duplicate_mod, reason = "each test binary compiles its own copy of the shared support module")]
mod value_common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::com;
use av_win::controls::combo::{self, WinCombo, WinComboInterface, as_combo, flag, font_color, props};
use av_win::controls::gen_dlg::{WinGenDlg, WinGenDlgInterface};
use av_win::controls::line_input::{WinLineInput, WinLineInputInterface};
use av_win::controls::list_box::{self, WinListBox, WinListBoxInterface};
use av_win::controls::text_edit;
use av_win::flags::{ENABLED, PRIVATE_BUFFER};
use av_win::ids;
use av_win::message::{Message, key_flags, msg, vk};
use av_win::platform::{CanvasEvent, WinEventQueue};
use av_win::script_props::ScriptParam;
use av_win::services;
use av_win::testing::MemBuffer;
use av_win::win::{WinInterface, WinRef};
use framework::math::Rect;
use framework::variant::VariantValue;

use common::RecFont;
use value_common::*;

const CHANGED: u32 = combo::NOTIFY_COMBO_CHANGED;

/// The environment with an 8 x 12 recording font as system font
/// 0x68963C4C (Init takes it; without a font Init fails).
fn font_env() -> (Env, Rc<RecFont>) {
    let e = env();
    let font = RecFont::new(8, 12);
    services::wcm().expect("wcm").set_system_font(combo::SYS_FONT_DEFAULT, Some(font.clone()));
    (e, font)
}

/// A combo (not editable unless asked) at (10, 20) .. (130, 40) of the
/// recording parent, ID 55.
fn combo_at(e: &Env, editable: bool) -> Rc<WinCombo> {
    let c = WinCombo::new(editable);
    c.set_id(55);
    let w: WinRef = c.clone();
    e.add(&w, 10, 20, 130, 40);
    c
}

fn field(c: &WinCombo) -> WinRef {
    c.get_text_edit_child().expect("text edit")
}

fn field_text(c: &WinCombo) -> String {
    let f = field(c);
    text_edit::query_text_edit(&*f).expect("cIGZWinTextEdit").get_text_string()
}

fn changed(e: &Env) -> Vec<(u64, u64, u64)> {
    e.parent.of_type(msg::COMMAND).into_iter().filter(|m| m.0 == u64::from(CHANGED)).collect()
}

/// Runs `trigger` with a canvas whose idle hook processes the posted
/// messages and, while a modal window is up, feeds `events(step, modal)`.
/// Returns what the hook saw of the modal windows (their IDs).
/// (The hook also runs once after the pump that reads the `EndModal` event:
/// the modal loop calls `OnIdle` after every pump, and `DoModalWin` restores
/// the previous modal window only after the loop.)
fn with_modal(
    e: &Env,
    events: impl Fn(u32, &WinRef) -> Vec<CanvasEvent> + 'static,
    trigger: impl FnOnce(),
) -> Rc<RefCell<Vec<u32>>> {
    let (canvas, _sender) = WinEventQueue::new();
    e.wm.set_canvas(Some(canvas.clone()));
    let step = Rc::new(Cell::new(0u32));
    let seen = Rc::new(RefCell::new(Vec::new()));
    {
        let (wm2, c2, step, seen) = (e.wm.clone(), canvas.clone(), step.clone(), seen.clone());
        av_win::testing::framework_with_idle(&wm2.clone(), &c2.clone(), move || {
            step.set(step.get() + 1);
            wm2.process_posted_messages();
            if let Some(m) = wm2.get_modal_win() {
                seen.borrow_mut().push(m.get_id());
                for ev in events(step.get(), &m) {
                    c2.push(ev);
                }
            }
            if step.get() > 50
                && let Some(m) = wm2.get_modal_win()
            {
                wm2.end_modal(&m, 0xDEAD);
            }
        });
    }
    trigger();
    seen
}

fn down_up(x: i32, y: i32) -> Vec<CanvasEvent> {
    vec![
        CanvasEvent::Mouse { kind: msg::MOUSE_DOWN_L, x, y, key_flags: 0, wheel: 0 },
        CanvasEvent::Mouse { kind: msg::MOUSE_UP_L, x, y, key_flags: 0, wheel: 0 },
    ]
}

#[test]
fn constants_match_the_decompile() {
    // WinCOMDirector ctor: AddCls(1435, CreateWinCombo).
    assert_eq!(combo::CLSID_GZWIN_COMBO, 1435);
    // Interface-ID check: the requested IID must equal `0x412ce496` (1093461142).
    assert_eq!(combo::IID_IGZWINCOMBO, 1093461142);
    // The "combo changed" message ID is `0xe8711255`, which is -395242923 as an i32.
    assert_eq!(CHANGED.cast_signed(), -395242923);
    // get_text_edit / create_text_edit: `$0x53430d98`; do_drop_down `$0x53430d99`.
    assert_eq!(combo::TEXT_EDIT_ID, 1396903320);
    assert_eq!(combo::LIST_BOX_ID, 1396903321);
    // create_text_edit: `movl $0x11ff, %esi` (= the director's 4607).
    assert_eq!(combo::TEXT_EDIT_STYLE, 4607);
    // ctor DefaultColor(0xa8963fb2); Init SystemBMP(0x68963ed8),
    // DefaultColor(0x28963f93 / 0x8963fb9 / 0x28963fbc / 0x88963fb4),
    // SystemFont(0x68963c4c); create_text_edit DefaultColor(0xa8963fad).
    assert_eq!(combo::COLOR_FILL, -1466548302);
    assert_eq!(combo::SYS_BMP_DOWN_ARROW, 1754676952);
    assert_eq!(combo::COLOR_DOWN, 680935315);
    assert_eq!(combo::SYS_FONT_DEFAULT, 1754676300);
    assert_eq!(combo::COLOR_FONT_DISABLED, 144064441);
    assert_eq!(combo::COLOR_FONT_HIGHLIGHT, 680935356);
    assert_eq!(combo::COLOR_HIGHLIGHT, -2003419212);
    assert_eq!(combo::COLOR_TEXT_EDIT_OUTLINE, -1466548307);
    assert_eq!((combo::DEFAULT_BUTTON_WIDTH, combo::DEFAULT_BUTTON_HEIGHT), (16, 8));
    assert_eq!(combo::MAX_SIZE, i32::MAX);
    // do_drop_down: `addl $0x8`, `addl $-0x10`, `movl $0x400`.
    assert_eq!((combo::DROP_WIDTH_PADDING, combo::DROP_WIDTH_MAIN_MARGIN, combo::DROP_WIDTH_NO_MAIN), (8, 16, 1024));
    assert_eq!(combo::COLOR_UNSET, 0xDEAD_BEEF);
}

#[test]
fn ctor_defaults_and_interfaces() {
    let _e = env();
    let c = WinCombo::new(false);
    // The interface lookup: the combo IID and Window's.
    assert!(c.query_interface(combo::IID_IGZWINCOMBO));
    assert!(c.query_interface(ids::IID_IGZWIN));
    assert!(!c.query_interface(ids::IID_IGZWINLISTBOX));
    let w: WinRef = c.clone();
    assert!(as_combo(&*w).is_some());
    // Initial state: fields are zeroed except a signed field set to -1, a float set to 1.0, two fields set to 16 and 8, a trailing field set to 1, and the caller's argument stored as given. Several pointer-like slots hold the 0xdeadbeef placeholder.
    assert_eq!(c.get_combo_flags(), 0);
    assert_eq!(c.get_selection(), -1);
    assert!(!c.is_dropped());
    assert_eq!(c.string_count(), 0);
    assert!(c.font().is_none());
    assert_eq!(c.font_colors_raw(), [0xDEAD_BEEF; 3]);
    assert_eq!(c.get_font_color(font_color::NORMAL), None);
    assert_eq!(c.get_highlight_color(), None);
    assert_eq!(c.get_highlight_fill_alpha(), 1.0);
    assert_eq!(c.get_drop_down_outline_color(), 0);
    assert!(!c.get_editable());
    assert!(WinCombo::new(true).get_editable());
    assert_eq!(c.button_metrics(), (0, 0, 16, 8));
    assert_eq!(c.button_position(), (0, 0));
    assert_eq!(c.arrow_frame_x(), 0);
    assert_eq!(c.get_combo_down_color(), 0xDEAD_BEEF);
    assert_eq!(c.get_btn_gutter(), 1);
    assert_eq!(c.get_text_gutters(), (3, 0));
    assert_eq!(c.width_cache(), (false, 0));
    // The fill colour: DefaultColor(0xa8963fb2) = white.
    assert_eq!(c.get_fill_color_rgb(), 0xFF_FFFF);
    // No field yet; AsWin is the combo.
    assert!(c.get_text_edit_child().is_none());
    assert!(Rc::ptr_eq(&c.as_igzwin().unwrap(), &w));
    // The director's factory makes an editable combo.
    let made = com::create_window(combo::CLSID_GZWIN_COMBO).unwrap();
    assert!(as_combo(&*made).unwrap().get_editable());
}

#[test]
fn init_fails_without_a_font() {
    let e = env();
    // Init returns 0 early when that pointer field is null.
    let c = WinCombo::new(false);
    let w: WinRef = c.clone();
    let p: WinRef = e.parent.clone();
    assert!(!p.child_add(&w));
    assert!(c.get_text_edit_child().is_none());
}

#[test]
fn init_takes_the_defaults_and_makes_the_field() {
    let (e, font) = font_env();
    let c = combo_at(&e, false);
    // Init: font SystemFont(0x68963c4c), font colours 1 / 2, highlight,
    // down colour from the control manager defaults (white, (160,160,160),
    // (192,192,192)); colour 0 stays unset.
    assert!(Rc::ptr_eq(&(c.font().unwrap() as Rc<dyn std::any::Any>), &(font.clone() as Rc<dyn std::any::Any>)));
    assert_eq!(c.font_colors_raw(), [0xDEAD_BEEF, 0xA0_A0A0, 0xFF_FFFF]);
    assert_eq!(c.get_highlight_color(), Some(0xC0_C0C0));
    assert_eq!(c.get_combo_down_color(), 0xC0_C0C0);
    // No SystemBMP(0x68963ed8): no image, the button is 16 wide and as high
    // as the combo after layout.
    assert!(c.get_combo_down_arrow().0.is_none());
    // The field: ID 0x53430d98, at (0, 0), the combo's fill, single line,
    // editable flag cleared again by SetEditable(false), notify on return,
    // the font, gutters (3, 0) and the outline in DefaultColor(0xa8963fad).
    let f = field(&c);
    assert_eq!(f.get_id(), combo::TEXT_EDIT_ID);
    assert_eq!((f.get_l(), f.get_t()), (0, 0));
    let te = text_edit::query_text_edit(&*f).unwrap();
    let ef = te.get_edit_flags();
    assert_ne!(ef & text_edit::flag::SINGLE_LINE, 0);
    assert_eq!(ef & text_edit::flag::EDITABLE, 0);
    assert_ne!(ef & text_edit::flag::NOTIFY_ON_RETURN, 0);
    assert_eq!(te.get_text_gutter_x(), 3);
    assert_eq!(te.get_text_gutter_y(), 0);
    assert_eq!(te.get_outline_use(), (true, 0x40_4040));
    assert!(te.get_font().is_some());
    // Font colours 1 / 2 went to the field as its colours 2 / 4, the
    // highlight as colour 5 (both set before the field existed: only Init's
    // calls after create_text_edit reach it, so none here).
    // layout(120, 20): no image, the button is 20 high at x = 120 - 16 = 104,
    // y = (20 - 20) / 2; the field is (104 - 1) x 20.
    assert_eq!(c.button_metrics(), (0, 0, 16, 20));
    assert_eq!(c.button_position(), (104, 0));
    assert_eq!((f.get_w(), f.get_h()), (103, 20));
    // SetFlag(2, GetFlag(2)): enabled → frame 1.
    assert_eq!(c.arrow_frame_x(), 16);
    // An editable combo keeps the field editable.
    let c2 = combo_at(&e, true);
    let te2f = field(&c2);
    let te2 = text_edit::query_text_edit(&*te2f).unwrap();
    assert_ne!(te2.get_edit_flags() & text_edit::flag::EDITABLE, 0);
}

#[test]
fn down_arrow_image_and_min_max() {
    let (e, _font) = font_env();
    // A 64 x 12 system arrow: four 16-pixel frames, 12 high.
    let img = MemBuffer::new(64, 12);
    services::wcm().unwrap().set_system_bmp(combo::SYS_BMP_DOWN_ARROW, Some(img.clone()));
    let c = combo_at(&e, false);
    assert_eq!(c.button_metrics(), (0, 0, 16, 12));
    let (b, r) = c.get_combo_down_arrow();
    assert!(b.is_some());
    assert_eq!(r, Rect::new(0, 0, 64, 12));
    // layout(120, 20): x = 104, y = (20 - 12) / 2 = 4.
    assert_eq!(c.button_position(), (104, 4));
    // GetMinMaxInfo: (16 + gutter 1 + 1, 12) .. (MAX, MAX).
    assert_eq!(c.get_min_max_info(), Rect::new(18, 12, i32::MAX, i32::MAX));
    // A rect: its top-left, a quarter of its width (rounded toward zero),
    // its height; SetSize keeps the larger size.
    assert!(c.set_combo_down_arrow(Some(img.clone()), Some(&Rect::new(2, 3, 41, 9))));
    assert_eq!(c.button_metrics(), (2, 3, 9, 6));
    assert_eq!(c.get_combo_down_arrow().1, Rect::new(2, 3, 2 + 36, 9));
    assert_eq!((c.get_w(), c.get_h()), (120, 20));
    // No image: (0, 0), 16 wide, GetH() high.
    assert!(c.set_combo_down_arrow(None, None));
    assert_eq!(c.button_metrics(), (0, 0, 16, 20));
    assert!(c.get_combo_down_arrow().0.is_none());
    // Without an image and without a field: 16 x 8.
    let bare = WinCombo::new(false);
    assert_eq!(bare.get_min_max_info(), Rect::new(16, 8, i32::MAX, i32::MAX));
    // A big image grows a small combo (SetSize(max(w, bw), max(h, bh))).
    let big = MemBuffer::new(200, 30);
    bare.set_combo_down_arrow(Some(big), None);
    assert_eq!((bare.get_w(), bare.get_h()), (50, 30));
}

#[test]
fn set_area_raises_to_the_minimum_and_lays_out() {
    let (e, _font) = font_env();
    let c = combo_at(&e, false);
    // Smaller than the minimum: without an image GetMinMaxInfo starts from
    // 16 x 8 (not the button size), plus gutter 1 + 1 with the field, so the
    // size is raised to 18 x 8 and layout makes the button 8 high.
    c.set_area(10, 20, 12, 21);
    assert_eq!((c.get_w(), c.get_h()), (18, 8));
    assert_eq!(c.button_position(), (2, 0));
    assert_eq!(c.button_metrics(), (0, 0, 16, 8));
    // A size equal to the current one after raising skips layout and keeps the requested right/bottom.
    c.set_area(10, 20, 11, 21);
    assert_eq!((c.get_w(), c.get_h()), (1, 1));
    // A new size: layout(w, h) first.
    c.set_area(0, 0, 200, 30);
    assert_eq!((c.get_w(), c.get_h()), (200, 30));
    assert_eq!(c.button_position(), (184, 0));
    let f = field(&c);
    assert_eq!((f.get_w(), f.get_h()), (183, 30));
}

#[test]
fn strings_insert_remove_and_lookup() {
    let _e = env();
    let c = WinCombo::new(false);
    assert!(c.insert_string("b", -2));
    assert!(c.insert_string("a", 0));
    assert!(c.insert_string("d", 2));
    // 1 is below the counter (3): before string 1.
    assert!(c.insert_string("c", 2));
    assert_eq!(c.strings(), ["a", "b", "c", "d"]);
    // An index past the counter goes to the back; other negatives fail.
    assert!(c.insert_string("e", 99));
    assert!(!c.insert_string("x", -1));
    assert!(!c.insert_string("x", -5));
    assert_eq!(c.string_count(), 5);
    assert_eq!(c.width_cache(), (true, 0));
    assert_eq!(c.get_index_from_string("c"), Some(2));
    // IsEqual(…, true): case-sensitive.
    assert_eq!(c.get_index_from_string("C"), None);
    assert_eq!(c.get_string_from_index(4).as_deref(), Some("e"));
    assert_eq!(c.get_string_from_index(5), None);
    assert_eq!(c.get_string_from_index(-1), None);
    // Removing: by index, by string; out of range fails.
    assert!(c.remove_string_index(0));
    assert!(!c.remove_string_index(4));
    assert!(!c.remove_string_index(-1));
    assert!(c.remove_string("d"));
    assert!(!c.remove_string("zz"));
    assert_eq!(c.strings(), ["b", "c", "e"]);
    assert_eq!(c.string_count(), 3);
    // The selection is not adjusted by removals.
    c.set_selection(2, false);
    c.remove_string_index(0);
    assert_eq!(c.get_selection(), 2);
    assert_eq!(c.get_selection_and_string(), (2, None));
    c.remove_all_strings();
    assert_eq!(c.strings(), Vec::<String>::new());
    assert_eq!((c.string_count(), c.get_selection()), (0, -1));
}

#[test]
fn selection_sets_the_trimmed_text_and_notifies() {
    let (e, _font) = font_env();
    let c = combo_at(&e, false);
    for s in ["  Alpha\t", "Beta", " Gamma "] {
        c.insert_string(s, -2);
    }
    e.parent.clear();
    // Out of range: false, nothing changes.
    assert!(!c.set_selection(3, true));
    assert!(!c.set_selection(-1, true));
    assert_eq!(c.get_selection(), -1);
    assert!(c.set_selection(0, false));
    assert_eq!(field_text(&c), "Alpha");
    assert!(changed(&e).is_empty());
    assert!(c.set_selection(2, true));
    assert_eq!(field_text(&c), "Gamma");
    // {3, 0xe8711255, GetID(), 0}.
    assert_eq!(changed(&e), vec![(u64::from(CHANGED), 55, 0)]);
    // GetSelection(int&, StringInterface&) copies the untrimmed string.
    assert_eq!(c.get_selection_and_string(), (2, Some(" Gamma ".to_string())));
}

#[test]
fn keys_move_the_selection_and_forward_the_rest() {
    let (e, _font) = font_env();
    let c = combo_at(&e, false);
    for s in ["a", "b", "c"] {
        c.insert_string(s, -2);
    }
    c.set_selection(1, false);
    e.parent.clear();
    // Down / Up: SetSelection(±1, true); out of range still returns true.
    assert!(c.on_key_down(vk::DOWN, 0));
    assert_eq!(c.get_selection(), 2);
    assert!(c.on_key_down(vk::DOWN, 0));
    assert_eq!(c.get_selection(), 2);
    assert!(c.on_key_down(vk::UP, 0));
    assert!(c.on_key_down(vk::UP, 0));
    assert!(c.on_key_down(vk::UP, 0));
    assert_eq!(c.get_selection(), 0);
    assert_eq!(changed(&e).len(), 3);
    // Other keys: {5, key, flags, 0} and {6, key, flags, 0} to the target.
    e.parent.clear();
    c.on_key_down(vk::RETURN, 3);
    c.on_key_up(vk::RETURN, 3);
    assert_eq!(e.parent.of_type(msg::KEY_DOWN), vec![(u64::from(vk::RETURN), 3, 0)]);
    assert_eq!(e.parent.of_type(msg::KEY_UP), vec![(u64::from(vk::RETURN), 3, 0)]);
    // The result of the forward is the target's DoMessage result (a
    // recorder without key handling: false).
    assert!(!c.on_key_down(vk::LEFT, 0));
    // Without a target the forward is dropped (false).
    let lone = WinCombo::new(false);
    assert!(!lone.on_key_down(vk::LEFT, 0));
    // Up / Down through the keyboard path of the window manager.
    let w: WinRef = c.clone();
    e.wm.set_focus(Some(&w));
    let mut m = Message::key(msg::KEY_DOWN, vk::DOWN, 0, 1);
    e.wm.process_keyboard_message(&mut m);
    assert_eq!(c.get_selection(), 1);
}

#[test]
fn drop_down_selects_the_clicked_line() {
    let (e, _font) = font_env();
    let c = combo_at(&e, false);
    for s in ["Alpha", "Beta", "Gamma"] {
        c.insert_string(s, -2);
    }
    c.set_font_color(font_color::NORMAL, 0x12_3456);
    c.set_drop_down_outline_color(0x00_FF00);
    c.set_selection(0, false);
    e.parent.clear();
    let probe = Rc::new(RefCell::new(
        None::<(Rect, Vec<String>, i32, bool, i32, [u32; 3], Option<(u32, u32)>, (i8, i8), (i8, i8), bool)>,
    ));
    let comb = c.clone();
    let p2 = probe.clone();
    let seen = with_modal(
        &e,
        move |step, m| {
            if step != 1 {
                return vec![];
            }
            let lb = list_box::as_list_box(&**m).expect("the drop-down list box");
            let lbi: &dyn WinListBoxInterface = lb;
            *p2.borrow_mut() = Some((
                m.get_area(),
                lb.entries().into_iter().map(|x| x.text).collect(),
                lbi.get_selection(),
                lbi.get_drop(),
                comb.arrow_frame_x(),
                lb.font_colors_raw(),
                lbi.get_outline_colors(),
                lbi.get_scrollbar_gutters(),
                lbi.get_text_gutters(),
                m.get_flag(PRIVATE_BUFFER),
            ));
            // Line 1 ("Beta"): text gutter 0, 12-pixel lines.
            let a = m.get_area_absolute();
            down_up(a.left + 20, a.top + 12 + 5)
        },
        || {
            // A click on the button (screen 125, 30) reaches OnMouseDownL.
            e.mouse(msg::MOUSE_DOWN_L, 125, 30, 0);
        },
    );
    assert_eq!(seen.borrow()[0], combo::LIST_BOX_ID);
    let (area, items, sel, drop, frame, colors, outline, sgut, tgut, pbuf) = probe.borrow().clone().unwrap();
    // Under the combo in screen coordinates, as wide as the combo, 3 lines
    // high after the dropped box's ResizeBoxToFitContents.
    assert_eq!((area.left, area.top, area.right), (10, 40, 130));
    assert_eq!(items, ["Alpha", "Beta", "Gamma"]);
    assert_eq!(sel, 0);
    assert!(drop);
    // Frame 2 while down.
    assert_eq!(frame, 32);
    // The set font colour 0 went over; 1 / 2 are the combo's (Init defaults).
    assert_eq!(colors, [0x12_3456, 0xA0_A0A0, 0xFF_FFFF]);
    assert_eq!(outline, Some((0x00_FF00, 0x00_FF00)));
    assert_eq!(sgut, (0, 0));
    assert_eq!(tgut, (3, 0));
    // The private buffer flag was switched back on after the inserts.
    assert!(pbuf);
    // DoModalWin's result (the line) became the selection, notifying.
    assert_eq!(c.get_selection(), 1);
    assert_eq!(field_text(&c), "Beta");
    assert_eq!(changed(&e), vec![(u64::from(CHANGED), 55, 0)]);
    assert!(!c.is_dropped());
    assert_eq!(c.arrow_frame_x(), 16);
    // The list box left the main window (DoModalWin removes what it added).
    let main = e.wm.get_main_window().unwrap();
    assert!(main.get_child_window_from_id(combo::LIST_BOX_ID).is_none());
}

#[test]
fn escape_or_a_click_outside_keeps_the_selection() {
    let (e, _font) = font_env();
    let c = combo_at(&e, false);
    for s in ["a", "b"] {
        c.insert_string(s, -2);
    }
    c.set_selection(1, false);
    e.parent.clear();
    // Escape: end_dialog(-1) → SetSelection(-1, true) fails, no message.
    with_modal(
        &e,
        |step, _| {
            if step == 1 {
                vec![CanvasEvent::Key { kind: msg::KEY_DOWN, key: vk::ESCAPE, key_flags: 0, repeat: 1 }]
            } else {
                vec![]
            }
        },
        || {
            c.do_drop_down();
        },
    );
    assert_eq!(c.get_selection(), 1);
    assert!(changed(&e).is_empty());
    // A click outside the list.
    with_modal(
        &e,
        |step, _| if step == 1 { down_up(600, 400) } else { vec![] },
        || {
            c.do_drop_down();
        },
    );
    assert_eq!(c.get_selection(), 1);
    assert!(changed(&e).is_empty());
}

#[test]
fn drop_down_is_refused_while_down_and_enable_is_refused_too() {
    let (e, _font) = font_env();
    let c = combo_at(&e, false);
    c.insert_string("a", -2);
    let comb = c.clone();
    let results = Rc::new(RefCell::new(Vec::new()));
    let r2 = results.clone();
    with_modal(
        &e,
        move |step, m| {
            if step != 1 {
                return vec![];
            }
            // do_drop_down while down: false; SetFlag with the enabled bit: 0.
            r2.borrow_mut().push(u32::from(comb.do_drop_down()));
            r2.borrow_mut().push(comb.set_flag(ENABLED, false));
            r2.borrow_mut().push(comb.set_flag(ENABLED | 1, true));
            r2.borrow_mut().push(u32::from(comb.get_flag(ENABLED)));
            let a = m.get_area_absolute();
            down_up(a.left + 5, a.top + 5)
        },
        || {
            c.do_drop_down();
        },
    );
    assert_eq!(*results.borrow(), vec![0, 0, 0, 1]);
    assert_eq!(c.get_selection(), 0);
}

#[test]
fn fit_list_width_measures_the_strings() {
    let (e, font) = font_env();
    let c = combo_at(&e, false);
    for s in ["short", "a much longer entry"] {
        c.insert_string(s, -2);
    }
    // SetFlag(1) through SetFlags: the bit changes, the cache is stale.
    c.set_combo_flag(flag::FIT_LIST_WIDTH);
    assert!(c.is_combo_flag_set(flag::FIT_LIST_WIDTH));
    assert!(c.width_cache().0);
    let widths = Rc::new(RefCell::new(Vec::new()));
    let w2 = widths.clone();
    font.take();
    with_modal(
        &e,
        move |step, m| {
            if step == 1 {
                w2.borrow_mut().push(m.get_w());
                return vec![CanvasEvent::Key { kind: msg::KEY_DOWN, key: vk::ESCAPE, key_flags: 0, repeat: 1 }];
            }
            vec![]
        },
        || {
            c.do_drop_down();
        },
    );
    // 19 bytes * 8 + 8 = 160 > the combo's 120.
    assert_eq!(*widths.borrow(), vec![160]);
    assert_eq!(c.width_cache(), (false, 152));
    // The main window limit: 640 - 16.
    c.insert_string(&"x".repeat(100), -2);
    let widths = Rc::new(RefCell::new(Vec::new()));
    let w3 = widths.clone();
    with_modal(
        &e,
        move |step, m| {
            if step == 1 {
                w3.borrow_mut().push(m.get_w());
                return vec![CanvasEvent::Key { kind: msg::KEY_DOWN, key: vk::ESCAPE, key_flags: 0, repeat: 1 }];
            }
            vec![]
        },
        || {
            c.do_drop_down();
        },
    );
    assert_eq!(*widths.borrow(), vec![624]);
    // Clearing the flag: SetFlags marks the cache stale again.
    c.clear_combo_flag(flag::FIT_LIST_WIDTH);
    assert_eq!(c.get_combo_flags(), 0);
    assert!(c.width_cache().0);
    // SetFlags with the same word does nothing.
    c.set_combo_flags(0);
    // Another bit does not touch the cache.
    let c2 = WinCombo::new(false);
    c2.set_combo_flags(4);
    assert!(!c2.width_cache().0);
}

#[test]
fn a_click_on_a_read_only_field_opens_the_list() {
    let (e, _font) = font_env();
    let c = combo_at(&e, false);
    c.insert_string("a", -2);
    c.insert_string("b", -2);
    e.parent.clear();
    // The read-only field sends 0x9b1552d6 to the combo, which drops down.
    let seen = with_modal(
        &e,
        |step, m| {
            if step != 1 {
                return vec![];
            }
            let a = m.get_area_absolute();
            down_up(a.left + 5, a.top + 12 + 5)
        },
        || {
            e.mouse(msg::MOUSE_DOWN_L, 20, 30, 0);
        },
    );
    assert_eq!(*seen.borrow(), vec![combo::LIST_BOX_ID; 2]);
    assert_eq!(c.get_selection(), 1);
    // The right button (0x9b1552d7) too.
    let seen = with_modal(
        &e,
        |step, _| {
            if step == 1 {
                vec![CanvasEvent::Key { kind: msg::KEY_DOWN, key: vk::ESCAPE, key_flags: 0, repeat: 1 }]
            } else {
                vec![]
            }
        },
        || {
            e.mouse(msg::MOUSE_DOWN_R, 20, 30, 0);
        },
    );
    assert_eq!(*seen.borrow(), vec![combo::LIST_BOX_ID; 2]);
    // An editable combo consumes the notification without opening.
    let c2 = WinCombo::new(true);
    let w2: WinRef = c2.clone();
    e.add(&w2, 10, 100, 130, 120);
    let mut m = Message::new(text_edit::notify::MOUSE_DOWN_L, 0, 0, 0);
    assert!(c2.do_message(&mut m));
    assert!(e.wm.get_modal_win().is_none());
}

#[test]
fn the_text_edit_key_notification_sends_the_changed_message() {
    let (e, _font) = font_env();
    let c = combo_at(&e, true);
    e.parent.clear();
    // Return in the field (NOTIFY_ON_RETURN) sends 0x9b1552d5 to the combo.
    let f = field(&c);
    e.wm.set_focus(Some(&f));
    let mut m = Message::key(msg::KEY_DOWN, vk::RETURN, 0, 1);
    e.wm.process_keyboard_message(&mut m);
    assert_eq!(changed(&e), vec![(u64::from(CHANGED), 55, 0)]);
    // The same message sent directly.
    let mut m = Message::new(text_edit::notify::KEY, 0, 13, 0);
    assert!(c.do_message(&mut m));
    assert_eq!(changed(&e).len(), 2);
}

#[test]
fn a_read_only_line_input_child_forwards_its_mouse_down() {
    let (e, _font) = font_env();
    let c = combo_at(&e, false);
    c.insert_string("one", -2);
    c.insert_string("two", -2);
    // A non-editable line input forwards mouse-down to its parent by sending message 7 with the coordinates and flags, but only when the parent answers the combo interface ID (1093461142). The combo's mouse-down handling then drops the list down.
    let li = WinLineInput::new_with(false);
    let lw: WinRef = li.clone();
    let cw: WinRef = c.clone();
    assert!(cw.child_add(&lw));
    lw.set_area(0, 0, 100, 20);
    let seen = with_modal(
        &e,
        |step, m| {
            if step != 1 {
                return vec![];
            }
            let a = m.get_area_absolute();
            down_up(a.left + 5, a.top + 12 + 5)
        },
        || {
            e.mouse(msg::MOUSE_DOWN_L, 15, 25, 0);
        },
    );
    assert_eq!(*seen.borrow(), vec![combo::LIST_BOX_ID; 2]);
    assert_eq!(c.get_selection(), 1);
    // An editable line input does not forward.
    li.set_editable(true);
    let seen = with_modal(
        &e,
        |_, _| vec![],
        || {
            e.mouse(msg::MOUSE_DOWN_L, 15, 25, 0);
        },
    );
    assert!(seen.borrow().is_empty());
}

#[test]
fn enable_follows_into_the_field_and_the_arrow_frame() {
    let (e, _font) = font_env();
    let c = combo_at(&e, false);
    let f = field(&c);
    assert!(f.is_enabled());
    c.set_flag(ENABLED, false);
    assert!(!f.is_enabled());
    assert_eq!(c.arrow_frame_x(), 0);
    c.set_flag(ENABLED, true);
    assert!(f.is_enabled());
    assert_eq!(c.arrow_frame_x(), 16);
    // Another flag leaves the frame alone.
    c.set_combo_down_arrow(Some(MemBuffer::new(40, 8)), Some(&Rect::new(4, 0, 44, 8)));
    c.set_flag(0x100, false);
    assert_eq!(c.arrow_frame_x(), 16);
    c.set_flag(ENABLED, false);
    assert_eq!(c.arrow_frame_x(), 4);
}

#[test]
fn paint_draws_the_button() {
    let (e, _font) = font_env();
    let c = combo_at(&e, false);
    // Without an image: DrawRaisedRect(dc, button, down colour, raised = !down, 1).
    e.take_log();
    c.on_paint();
    let a = c.win().area_to_draw_to();
    let (l, t) = (a.left + 104, a.top);
    let log = e.take_log();
    assert_eq!(log[0], "SetColor(0xffc0c0c0)");
    assert_eq!(log[1], format!("Fill({},{},{},{})", l, t, l + 16, t + 20));
    assert!(log.len() > 2);
    // With an image: Blt(image, {frame x, top, +w, +h}, button).
    c.set_combo_down_arrow(Some(MemBuffer::new(64, 12)), None);
    e.take_log();
    c.on_paint();
    let log = e.take_log();
    let (bx, by) = c.button_position();
    assert_eq!(
        log,
        vec![format!("Blt(16,0,32,12 -> {},{},{},{})", a.left + bx, a.top + by, a.left + bx + 16, a.top + by + 12)]
    );
}

#[test]
fn font_colours_gutters_and_highlight_reach_the_field() {
    let (e, font2) = font_env();
    let c = combo_at(&e, false);
    let f = field(&c);
    let te = text_edit::query_text_edit(&*f).unwrap();
    // SetFontColor: above 2 fails; a change goes to the field as idx * 2.
    assert!(!c.set_font_color(3, 1));
    assert!(c.set_font_color(font_color::NORMAL, 0x11_2233));
    assert_eq!(te.get_font_color(text_edit::color_idx::TEXT), Some(0x11_2233));
    assert!(c.set_font_color(font_color::DISABLED, 0x44_5566));
    assert_eq!(te.get_font_color(text_edit::color_idx::DISABLED_TEXT), Some(0x44_5566));
    assert!(c.set_font_color(font_color::HIGHLIGHT, 0x77_8899));
    assert_eq!(te.get_font_color(text_edit::color_idx::HIGHLIGHT_TEXT), Some(0x77_8899));
    // An unchanged value is not forwarded again (change it in the field first).
    te.set_font_color_idx(text_edit::color_idx::TEXT, 0x99);
    assert!(c.set_font_color(font_color::NORMAL, 0x11_2233));
    assert_eq!(te.get_font_color(text_edit::color_idx::TEXT), Some(0x99));
    // ClearFontColor = SetFontColor(idx, 0xdeadbeef).
    assert!(c.clear_font_color(font_color::NORMAL));
    assert_eq!(c.get_font_color(font_color::NORMAL), None);
    assert_eq!(c.get_font_color_value(font_color::NORMAL), 0xDEAD_BEEF);
    // GetFontColor(idx) has no bound check: 3, 4, 5 read the next fields.
    c.set_highlight_color(0xAB_CDEF);
    c.set_highlight_fill_alpha(0.5);
    c.set_drop_down_outline_color(0x13);
    assert_eq!(c.get_font_color_value(3), 0xAB_CDEF);
    assert_eq!(c.get_font_color_value(4), 0.5f32.to_bits());
    assert_eq!(c.get_font_color_value(5), 0x13);
    // SetHighlightColor → the field's colour 5.
    assert_eq!(te.get_font_color(text_edit::color_idx::HIGHLIGHT_BACKGROUND), Some(0xAB_CDEF));
    // SetHighlightFillAlpha clamps to 0..1.
    c.set_highlight_fill_alpha(-2.0);
    assert_eq!(c.get_highlight_fill_alpha(), 0.0);
    c.set_highlight_fill_alpha(7.0);
    assert_eq!(c.get_highlight_fill_alpha(), 1.0);
    // SetTextGutters → the field's gutters (sign-extended) and SetSize.
    c.set_text_gutters(-2, 4);
    assert_eq!(te.get_text_gutter_x(), (-2i32).cast_unsigned());
    assert_eq!(te.get_text_gutter_y(), 4);
    assert_eq!(c.get_text_gutters(), (-2, 4));
    // SetBtnGutter → layout: the field is button x - gutter wide.
    c.set_btn_gutter(5);
    assert_eq!(f.get_w(), 104 - 5);
    // SetFont → the field's font.
    let other = RecFont::new(6, 10);
    c.set_font(Some(other.clone()));
    assert!(Rc::ptr_eq(&(te.get_font().unwrap() as Rc<dyn std::any::Any>), &(other as Rc<dyn std::any::Any>)));
    drop(font2);
    // SetEditable → the field's EDITABLE edit flag.
    c.set_editable(true);
    assert_ne!(te.get_edit_flags() & text_edit::flag::EDITABLE, 0);
    c.set_editable(false);
    assert_eq!(te.get_edit_flags() & text_edit::flag::EDITABLE, 0);
    // SetFillColor → the field's fill too.
    c.set_fill_color_native(0x10_2030);
    assert_eq!(f.get_fill_color_rgb(), 0x10_2030);
}

#[test]
fn get_text_edit_creates_the_field_on_demand() {
    let _e = env();
    let c = WinCombo::new(false);
    assert!(c.get_text_edit_child().is_none());
    // GetTextEdit / GetLineInput: create_text_edit when missing.
    let f = c.get_line_input().expect("field");
    assert_eq!(f.get_id(), combo::TEXT_EDIT_ID);
    assert!(Rc::ptr_eq(&f, &c.get_text_edit().unwrap()));
    assert_eq!(c.get_child_count(), 1);
    assert!(c.create_text_edit());
    assert_eq!(c.get_child_count(), 1);
}

#[test]
fn gen_dlg_add_combo_uses_the_link() {
    let (e, _font) = font_env();
    // Style 2 (fill) needs no background to initialise.
    let dlg = WinGenDlg::new(av_win::controls::gen_dlg::style::FILL);
    let dw: WinRef = dlg.clone();
    let p: WinRef = e.parent.clone();
    assert!(p.child_add(&dw));
    let w = dlg.add_combo(&Rect::new(5, 5, 105, 25), false).expect("combo");
    let c = as_combo(&*w).expect("a cGZWinCombo");
    // A new combo box is created with `editable`; the font was set to the dialog's font.
    assert!(!c.get_editable());
    match (c.font(), dlg.font()) {
        (Some(a), Some(b)) => assert!(Rc::ptr_eq(&(a as Rc<dyn std::any::Any>), &(b as Rc<dyn std::any::Any>))),
        (None, None) => {}
        _ => panic!("the combo's font is the dialog's"),
    }
    let w2 = dlg.add_combo(&Rect::new(5, 30, 105, 50), true).unwrap();
    assert!(as_combo(&*w2).unwrap().get_editable());
}

fn color(id: u32, s: &str) -> ScriptParam {
    (id, Some(VariantValue::String(s.to_string())))
}

fn uint(id: u32, v: u32) -> ScriptParam {
    (id, Some(VariantValue::Uint32(v)))
}

#[test]
fn interpret_properties_post_pass() {
    let (e, _font) = font_env();
    let c = combo_at(&e, false);
    let w: WinRef = c.clone();
    e.parent.clear();
    let params = vec![
        color(props::COLOR_NORMAL, "(1,2,3)"),
        color(props::COLOR_DISABLED, "(4,5,6)"),
        color(props::COLOR_HIGHLIGHT, "(7,8,9)"),
        color(props::HIGHLIGHT_COLOR, "(10,11,12)"),
        color(props::OUTLINE_COLOR, "(13,14,15)"),
        color(props::DOWN_COLOR, "(16,17,18)"),
        uint(props::EDITABLE, 1),
        (props::ITEM, Some(VariantValue::String("first".into()))),
        (props::ITEM, Some(VariantValue::Uint32(5))),
        (props::ITEM, Some(VariantValue::String("second".into()))),
        uint(props::SELECTION, 1),
        // Pre-pass properties are ignored here.
        uint(props::BTN_GUTTER, 9),
    ];
    combo::interpret_properties(&w, &params, false);
    assert_eq!(c.font_colors_raw(), [0x01_0203, 0x04_0506, 0x07_0809]);
    assert_eq!(c.get_highlight_color(), Some(0x0A_0B0C));
    assert_eq!(c.get_drop_down_outline_color(), 0x0D_0E0F);
    assert_eq!(c.get_combo_down_color(), 0x10_1112);
    assert!(c.get_editable());
    // Only string variants (type 0x800e) are items.
    assert_eq!(c.strings(), ["first", "second"]);
    assert_eq!(c.get_selection(), 1);
    assert_eq!(field_text(&c), "second");
    assert_eq!(changed(&e), vec![(u64::from(CHANGED), 55, 0)]);
    assert_eq!(c.get_btn_gutter(), 1);
    // EDITABLE other than 1 clears it.
    combo::interpret_properties(&w, &[uint(props::EDITABLE, 2)], false);
    assert!(!c.get_editable());
    // The registered interpreter is this one.
    assert!(av_win::script_props::interpret(combo::IID_IGZWINCOMBO, &w, &[uint(props::EDITABLE, 1)], false));
    assert!(c.get_editable());
}

#[test]
fn interpret_properties_pre_pass() {
    let (e, _font) = font_env();
    let c = WinCombo::new(false);
    let w: WinRef = c.clone();
    let p: WinRef = e.parent.clone();
    // A system font by ID, the arrow image with a rect, the gutters.
    let f9 = RecFont::new(9, 9);
    services::wcm().unwrap().set_system_font(0x1234, Some(f9.clone()));
    let img = MemBuffer::new(80, 10);
    let img2 = img.clone();
    av_win::controls::value_support::set_buffer_loader(Some(Rc::new(move |g, i| {
        if (g, i) == (0xAB, 0xCD) { Some(img2.clone() as Rc<dyn av_win::draw::BufferInterface>) } else { None }
    })));
    let params = vec![
        uint(props::FONT, 0x1234),
        (props::ARROW_IMAGE, Some(VariantValue::String("{ab,cd}".into()))),
        color(props::ARROW_RECT, "(0,0,40,10)"),
        uint(props::BTN_GUTTER, 0xFE),
        color(props::TEXT_GUTTERS, "(255,6)"),
        // Post-pass properties are ignored here.
        uint(props::EDITABLE, 1),
    ];
    combo::interpret_properties(&w, &params, true);
    assert!(Rc::ptr_eq(&(c.font().unwrap() as Rc<dyn std::any::Any>), &(f9 as Rc<dyn std::any::Any>)));
    // SetWinFont(id, 0) / SetWinImage(group, instance, 0).
    assert!(w.get_param(0xFAA3_BE85).is_some());
    assert!(w.get_param(0xDAA3_B860).is_some());
    assert_eq!(c.button_metrics(), (0, 0, 10, 10));
    assert_eq!(c.get_btn_gutter(), -2);
    assert_eq!(c.get_text_gutters(), (-1, 6));
    assert!(!c.get_editable());
    // A name only records the font; an image key that does not load still
    // records the image key.
    let c2 = WinCombo::new(false);
    let w2: WinRef = c2.clone();
    combo::interpret_properties(
        &w2,
        &[
            (props::FONT, Some(VariantValue::String("main9".into()))),
            (props::ARROW_IMAGE, Some(VariantValue::String("{1,2}".into()))),
        ],
        true,
    );
    assert!(c2.font().is_none());
    assert!(w2.get_param(0xFAA3_BE85).is_some());
    assert!(w2.get_param(0xDAA3_B860).is_some());
    assert!(c2.get_combo_down_arrow().0.is_none());
    // The combo still initialises afterwards.
    assert!(p.child_add(&w));
    // A window that is not a combo is left alone.
    let lb: WinRef = WinListBox::new(false);
    combo::interpret_properties(&lb, &params, true);
    let _ = key_flags::ALT;
}

#[test]
fn alt_down_opens_the_list() {
    let (e, _font) = font_env();
    let c = combo_at(&e, false);
    c.insert_string("a", -2);
    let seen = with_modal(
        &e,
        |step, _| {
            if step == 1 {
                vec![CanvasEvent::Key { kind: msg::KEY_DOWN, key: vk::RETURN, key_flags: 0, repeat: 1 }]
            } else {
                vec![]
            }
        },
        || {
            assert!(c.on_key_down(vk::DOWN, key_flags::ALT));
        },
    );
    assert_eq!(*seen.borrow(), vec![combo::LIST_BOX_ID; 2]);
    // Return in the list ends it with its selection (none: -1).
    assert_eq!(c.get_selection(), -1);
}
