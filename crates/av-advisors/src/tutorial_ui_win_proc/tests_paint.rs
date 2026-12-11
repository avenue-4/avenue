//! The tutorial panel's procedure and the redraw skip (live play only).

use std::hash::{DefaultHasher, Hasher};

use av_win::controls::r#gen::msg_type::{PAINT, PAINT_BEGIN, PAINT_END};
use av_win::win::WinProcInterface;

use super::*;

/// Behaviour: the tutorial procedure answers none of the generic window's paint messages (`PAINT_BEGIN`, `PAINT`,
/// `PAINT_END`) through either message method, for its panel (0x4a35b0f2) or another window, even with the exit
/// button's click in the message; it declares its paint pure without hashing anything. Why: the tutorial panel
/// carries this procedure only for its links and buttons, so its pixels are the generic window's default paint and
/// the redraw skip may skip it when clean.
#[test]
fn the_tutorial_procedure_leaves_the_paint_messages_alone_and_declares_a_pure_paint() {
    let proc = TutorialUIWinProc::new();
    let panel = av_win::win::new_gzwin();
    let other = av_win::win::new_gzwin();
    *proc.panel.borrow_mut() = Some(panel.clone());
    for w in [&panel, &other] {
        for t in [PAINT_BEGIN, PAINT, PAINT_END] {
            let mut m = av_win::Message::new(t, COMMAND_BUTTON_CLICK, u64::from(EXIT_BUTTON_ID), 0);
            assert!(!WinProcInterface::do_win_proc_message(&*proc, &**w, &mut m), "{t:#x} not answered");
            let p2 = u64::from(EXIT_BUTTON_ID);
            assert!(!proc.do_win_msg(&**w, t, COMMAND_BUTTON_CLICK, p2, 0, None), "{t:#x} not answered");
        }
    }
    let mut h = DefaultHasher::new();
    let before = h.finish();
    assert!(proc.paint_state(&mut h), "a pure paint");
    assert_eq!(h.finish(), before, "nothing of its own to hash");
}
