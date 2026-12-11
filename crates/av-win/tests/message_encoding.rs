//! `Message`: how mouse and key messages are packed and read back, the typed pointer payloads, and
//! the message type, key flag and virtual-key values the window manager relies on.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::controls::dnd::DragData;
use av_win::controls::file_browser::Selection;
use av_win::controls::file_browser::grid::{CellCoordinates as BrowserCell, GridHit};
use av_win::controls::r#gen::{WinProcHitTest, WinProcRects};
use av_win::controls::grid::{CellCoordinates, HitInfo, OwnerDrawInfo};
use av_win::controls::ime::{IMECandidateListData, IMECompositionStringData};
use av_win::controls::tooltip::TooltipInfo;
use av_win::message::{Message, WinPayload, key_flags, msg, vk};
use framework::Object;
use framework::math::Rect;
use framework::string::EngineString;

/// A mouse message keeps the coordinates as 64-bit signed values in p1 and p2 and packs the key
/// flags above the 16-bit wheel delta in p3; the readers get them back.
#[test]
fn mouse_messages_pack_coordinates_flags_and_wheel() {
    let flags = key_flags::SHIFT | key_flags::LBUTTON;
    let m = Message::mouse(msg::MOUSE_DOWN_L, 10, 20, flags, 0);
    assert_eq!((m.msg_type, m.p1, m.p2, m.p3), (msg::MOUSE_DOWN_L, 10, 20, 0x11 << 16));
    assert_eq!((m.mouse_x(), m.mouse_y(), m.mouse_flags(), m.wheel_delta()), (10, 20, 0x11, 0));
    assert!(m.payload().is_none());
    let w = Message::mouse(msg::MOUSE_WHEEL, 3, 4, key_flags::CONTROL, -120);
    assert_eq!(w.p3, 0x2_FF88);
    assert_eq!((w.mouse_flags(), w.wheel_delta()), (key_flags::CONTROL, -120));
    let all = key_flags::SHIFT
        | key_flags::CONTROL
        | key_flags::ALT
        | key_flags::LBUTTON
        | key_flags::RBUTTON
        | key_flags::MBUTTON;
    assert_eq!(Message::mouse(msg::MOUSE_MOVE, 0, 0, all, 0).mouse_flags(), 0x77);
}

/// Negative coordinates are sign-extended into p1 and p2. Readers take the low 16 bits as a signed
/// short, so a coordinate past the `i16` range wraps around.
#[test]
fn mouse_coordinates_read_back_as_signed_shorts() {
    let m = Message::mouse(msg::MOUSE_MOVE, -5, -32768, 0, 0);
    assert_eq!((m.p1, m.p2), ((-5i64).cast_unsigned(), (-32768i64).cast_unsigned()));
    assert_eq!((m.mouse_x(), m.mouse_y()), (-5, -32768));
    let edge = Message::mouse(msg::MOUSE_MOVE, 32767, -1, 0, 0);
    assert_eq!((edge.mouse_x(), edge.mouse_y()), (32767, -1));
    let past = Message::mouse(msg::MOUSE_MOVE, 40000, 65536, 0, 0);
    assert_eq!((past.mouse_x(), past.mouse_y()), (40000 - 65536, 0));
    let extreme = Message::mouse(msg::MOUSE_MOVE, i32::MIN, i32::MAX, 0, 0);
    assert_eq!((extreme.mouse_x(), extreme.mouse_y()), (0, -1));
    let hand = Message::new(msg::MOUSE_MOVE, 0xFFFF_FFFF_0001_8000, 0x7FFF, 0);
    assert_eq!((hand.mouse_x(), hand.mouse_y()), (-32768, 32767), "only the low 16 bits count");
}

/// The wheel delta keeps its low 16 bits; key flags above 16 bits are shifted out of the packed
/// word, so only the low 16 bits of the flags survive.
#[test]
fn wheel_and_flag_overflow_is_truncated() {
    assert_eq!(Message::mouse(msg::MOUSE_WHEEL, 0, 0, 0, 70_000).wheel_delta(), 70_000 - 65_536);
    assert_eq!(Message::mouse(msg::MOUSE_WHEEL, 0, 0, 0, -32_769).wheel_delta(), 32_767);
    assert_eq!(Message::mouse(msg::MOUSE_WHEEL, 0, 0, 0, i32::MIN).wheel_delta(), 0);
    let m = Message::mouse(msg::MOUSE_WHEEL, 0, 0, 0x1_0001, -1);
    assert_eq!((m.mouse_flags(), m.wheel_delta()), (1, -1), "the negative delta does not leak into the flags");
    assert_eq!(Message::mouse(msg::MOUSE_WHEEL, 0, 0, u32::MAX, 0).mouse_flags(), 0xFFFF);
    let hand = Message::new(msg::MOUSE_WHEEL, 0, 0, 0xDEAD_0001_FFFE);
    assert_eq!((hand.mouse_flags(), hand.wheel_delta()), (1, -2), "bits above 32 are ignored");
}

/// A key message is `{type, key, flags, repeat}` with each value widened as it is.
#[test]
fn key_messages_keep_key_flags_and_repeat() {
    let m = Message::key(msg::KEY_DOWN, vk::ESCAPE, key_flags::ALT | key_flags::SHIFT, 3);
    assert_eq!((m.msg_type, m.p1, m.p2, m.p3), (msg::KEY_DOWN, 27, 5, 3));
    let big = Message::key(msg::KEY_UP, u32::MAX, u32::MAX, u32::MAX);
    assert_eq!((big.p1, big.p2, big.p3), (u64::from(u32::MAX), u64::from(u32::MAX), u64::from(u32::MAX)));
    let ch = Message::key(msg::CHARACTER, u32::from(b'a'), 0, 0);
    assert_eq!(ch, Message::new(msg::CHARACTER, 97, 0, 0));
}

/// Debug prints the type as a signed value and only whether there is a payload.
#[test]
fn debug_output_shows_the_signed_type_and_payload_presence() {
    let m = Message::new(u32::MAX, 1, 2, 3);
    assert_eq!(format!("{m:?}"), "GZMessage { type: -1, p1: 1, p2: 2, p3: 3, obj: false }");
    let with = Message::new(msg::COMMAND, 0, 0, 0).with_payload(WinPayload::DragAnswer(Rc::new(Cell::new(true))));
    assert_eq!(format!("{with:?}"), "GZMessage { type: 3, p1: 0, p2: 0, p3: 0, obj: true }");
}

/// Equality compares the four values and the payload's address; a clone shares the payload, a
/// default message is all zeros, and setting a payload twice keeps the last one.
#[test]
fn equality_clone_and_default() {
    assert_eq!(Message::default(), Message::new(0, 0, 0, 0));
    for other in [Message::new(1, 0, 0, 0), Message::new(0, 1, 0, 0), Message::new(0, 0, 1, 0)] {
        assert_ne!(Message::default(), other);
    }
    assert_ne!(Message::default(), Message::new(0, 0, 0, 1));
    let text = Rc::new(EngineString::from_str("url"));
    let m = Message::new(msg::COMMAND, 1, 2, 3).with_payload(WinPayload::Text(text.clone()));
    let c = m.clone();
    assert_eq!(m, c);
    assert!(Rc::ptr_eq(&c.text().unwrap(), &text));
    assert_eq!(Rc::strong_count(&text), 3, "the clone holds the same payload");
    let same_text =
        Message::new(msg::COMMAND, 1, 2, 3).with_payload(WinPayload::Text(Rc::new(EngineString::from_str("url"))));
    assert_ne!(m, same_text, "equal contents at another address are another payload");
    let hit = Rc::new(WinProcHitTest { hit: Cell::new(false) });
    let twice = m.clone().with_payload(WinPayload::HitTest(hit.clone()));
    assert!(twice.text().is_none());
    assert!(Rc::ptr_eq(&twice.win_proc_hit_test().unwrap(), &hit));
}

/// Every payload kind is read back by its own accessor and by no other one, and `as_ptr` is the
/// address of what it carries.
#[test]
fn each_payload_has_exactly_one_accessor() {
    struct Unknown;
    impl Object for Unknown {}
    let rects = Rc::new(WinProcRects {
        p1: Rc::new(Cell::new(Rect::new(1, 2, 3, 4))),
        p2: Rc::new(Cell::new(Rect::default())),
    });
    let envelope = Rc::new(RefCell::new(Message::new(msg::KEY_DOWN, 65, 0, 1)));
    let payloads: Vec<(&str, WinPayload, *const ())> = {
        let hit_info = Rc::new(RefCell::new(HitInfo::default()));
        let tip = Rc::new(RefCell::new(TooltipInfo::default()));
        let drag = Rc::new(RefCell::new(DragData::default()));
        let answer = Rc::new(Cell::new(false));
        let comp = Rc::new(RefCell::new(IMECompositionStringData::default()));
        let cand = Rc::new(RefCell::new(IMECandidateListData::default()));
        let cell = Rc::new(RefCell::new(CellCoordinates { col: 2, row: 3 }));
        let browser_cell = Rc::new(BrowserCell { column: 4, row: 5 });
        let owner = Rc::new(RefCell::new(OwnerDrawInfo::empty()));
        let grid_hit = Rc::new(GridHit { result: 5, column: 6, row: 7 });
        let hit_test = Rc::new(WinProcHitTest { hit: Cell::new(true) });
        let path = Rc::new(String::from("/saves/"));
        let selection = Rc::new(Selection { kind: 2, ..Default::default() });
        let unknown: Rc<dyn Object> = Rc::new(Unknown);
        let text = Rc::new(EngineString::from_str("t"));
        vec![
            ("hit_info", WinPayload::HitInfo(hit_info.clone()), Rc::as_ptr(&hit_info).cast()),
            ("tip_info", WinPayload::TipInfo(tip.clone()), Rc::as_ptr(&tip).cast()),
            ("drag_data", WinPayload::DragData(drag.clone()), Rc::as_ptr(&drag).cast()),
            ("drag_answer", WinPayload::DragAnswer(answer.clone()), Rc::as_ptr(&answer).cast()),
            ("ime_composition", WinPayload::ImeComposition(comp.clone()), Rc::as_ptr(&comp).cast()),
            ("ime_candidate_list", WinPayload::ImeCandidateList(cand.clone()), Rc::as_ptr(&cand).cast()),
            ("cell_coordinates", WinPayload::CellCoordinates(cell.clone()), Rc::as_ptr(&cell).cast()),
            ("file_browser_cell", WinPayload::FileBrowserCell(browser_cell.clone()), Rc::as_ptr(&browser_cell).cast()),
            ("owner_draw_info", WinPayload::OwnerDrawInfo(owner.clone()), Rc::as_ptr(&owner).cast()),
            ("grid_hit", WinPayload::GridHit(grid_hit.clone()), Rc::as_ptr(&grid_hit).cast()),
            ("win_proc_rects", WinPayload::Rects(rects.clone()), Rc::as_ptr(&rects).cast()),
            ("win_proc_hit_test", WinPayload::HitTest(hit_test.clone()), Rc::as_ptr(&hit_test).cast()),
            ("envelope", WinPayload::Envelope(envelope.clone()), Rc::as_ptr(&envelope).cast()),
            ("file_browser_path", WinPayload::FileBrowserPath(path.clone()), Rc::as_ptr(&path).cast()),
            (
                "file_browser_selection",
                WinPayload::FileBrowserSelection(selection.clone()),
                Rc::as_ptr(&selection).cast(),
            ),
            ("unknown", WinPayload::Unknown(unknown.clone()), Rc::as_ptr(&unknown).cast()),
            ("text", WinPayload::Text(text.clone()), Rc::as_ptr(&text).cast()),
        ]
    };
    for (name, payload, ptr) in payloads {
        assert_eq!(payload.as_ptr(), ptr, "{name}");
        let m = Message::new(msg::COMMAND, 0, 0, 0).with_payload(payload);
        let answered = [
            ("hit_info", m.hit_info().is_some()),
            ("tip_info", m.tip_info().is_some()),
            ("drag_data", m.drag_data().is_some()),
            ("drag_answer", m.drag_answer().is_some()),
            ("ime_composition", m.ime_composition().is_some()),
            ("ime_candidate_list", m.ime_candidate_list().is_some()),
            ("cell_coordinates", m.cell_coordinates().is_some()),
            ("file_browser_cell", m.file_browser_cell().is_some()),
            ("owner_draw_info", m.owner_draw_info().is_some()),
            ("grid_hit", m.grid_hit().is_some()),
            ("win_proc_rects", m.win_proc_rects().is_some()),
            ("win_proc_hit_test", m.win_proc_hit_test().is_some()),
            ("envelope", m.envelope().is_some() && m.envelope_inner().is_some()),
            ("file_browser_path", m.file_browser_path().is_some()),
            ("file_browser_selection", m.file_browser_selection().is_some()),
            ("unknown", m.unknown().is_some()),
            ("text", m.text().is_some()),
        ];
        let hits: Vec<_> = answered.iter().filter(|(_, some)| *some).map(|(n, _)| *n).collect();
        assert_eq!(hits, [name]);
        assert_eq!(m.payload().map(|p| p.as_ptr()), Some(ptr), "{name}");
    }
    let plain = Message::new(msg::COMMAND, 0, 0, 0);
    assert!(plain.envelope_inner().is_none() && plain.text().is_none() && plain.grid_hit().is_none());
    assert_eq!(
        Message::new(0, 0, 0, 0).with_payload(WinPayload::Rects(rects)).win_proc_rects().unwrap().p1.get(),
        Rect::new(1, 2, 3, 4)
    );
    let wrapped =
        Message::new(msg::KEY_FILTER_PRE, 0, u64::from(msg::KEY_DOWN), 0).with_payload(WinPayload::Envelope(envelope));
    wrapped.envelope_inner().unwrap().borrow_mut().p3 = 9;
    assert_eq!(wrapped.envelope().unwrap().borrow().p3, 9, "the envelope shares the wrapped message");
}

/// The values the window manager computes with: the button messages are 7..=14 in the order
/// down L/R/M, up L/R/M, move, wheel (posting remaps `type - 7 <= 7`, cursor processing treats
/// `type - 7 <= 2` as a button down); the key flags are distinct bits; the virtual keys are the
/// Win32 ones.
#[test]
fn message_types_key_flags_and_virtual_keys() {
    let buttons = [
        msg::MOUSE_DOWN_L,
        msg::MOUSE_DOWN_R,
        msg::MOUSE_DOWN_M,
        msg::MOUSE_UP_L,
        msg::MOUSE_UP_R,
        msg::MOUSE_UP_M,
        msg::MOUSE_MOVE,
        msg::MOUSE_WHEEL,
    ];
    assert_eq!(buttons, [7, 8, 9, 10, 11, 12, 13, 14]);
    assert!(buttons.iter().all(|t| t.wrapping_sub(7) <= 7));
    assert_eq!(buttons.iter().filter(|t| t.wrapping_sub(7) <= 2).count(), 3, "the three button downs");
    assert_eq!((msg::KEY_DOWN, msg::KEY_UP, msg::CHARACTER, msg::COMMAND), (5, 6, 4, 3));
    assert_eq!((msg::KEY_FILTER_PRE, msg::KEY_FILTER_POST, msg::END_MODAL), (26, 27, 15));
    let flags = [
        key_flags::SHIFT,
        key_flags::CONTROL,
        key_flags::ALT,
        key_flags::LBUTTON,
        key_flags::RBUTTON,
        key_flags::MBUTTON,
    ];
    assert!(flags.iter().all(|f| f.is_power_of_two()));
    assert_eq!(flags.iter().fold(0, |a, f| a | f), 0x77, "six distinct bits");
    assert_eq!((vk::BACK, vk::TAB, vk::RETURN, vk::ESCAPE, vk::SPACE, vk::DELETE), (8, 9, 13, 27, 32, 46));
    assert_eq!([vk::LEFT, vk::UP, vk::RIGHT, vk::DOWN], [37, 38, 39, 40]);
    assert_eq!([vk::PRIOR, vk::NEXT, vk::END, vk::HOME], [33, 34, 35, 36]);
    assert_eq!((vk::SHIFT, vk::CONTROL, vk::MENU, vk::PAUSE, vk::CAPITAL), (16, 17, 18, 19, 20));
    assert_eq!((vk::INSERT, vk::F1, vk::F4), (45, 112, 115));
}
