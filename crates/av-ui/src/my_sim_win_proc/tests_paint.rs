//! The My Sim panel's procedure and the redraw skip (live play only).

use std::hash::{DefaultHasher, Hasher};

use av_win::controls::r#gen::msg_type::{PAINT, PAINT_BEGIN, PAINT_END};
use av_win::win::WinProcInterface;

use super::*;

/// Behaviour: the My Sim procedure answers none of the generic window's paint messages (`PAINT_BEGIN`, `PAINT`,
/// `PAINT_END`) through either message method, for its panel or for another window it serves (the transport
/// dialog), even with a button click in `p1`; it declares its paint pure without hashing anything. Why: the My Sim
/// side panel carries this procedure only for its buttons and its advice list, so its pixels are the generic
/// window's default paint and the redraw skip may skip it when clean.
#[test]
fn the_my_sim_procedure_leaves_the_paint_messages_alone_and_declares_a_pure_paint() {
    let panel = av_win::win::new_gzwin();
    let other = av_win::win::new_gzwin();
    let proc = MySimWinProc::new(Some(panel.clone()));
    for w in [&panel, &other] {
        for t in [PAINT_BEGIN, PAINT, PAINT_END] {
            let mut m = Message::new(t, CMD_BUTTON_CLICK, 0, 0);
            assert!(!WinProcInterface::do_win_proc_message(&*proc, &**w, &mut m), "{t:#x} not answered");
            assert!(!proc.do_win_msg(&**w, t, CMD_BUTTON_CLICK, 0, 0, None), "{t:#x} not answered");
        }
    }
    let mut h = DefaultHasher::new();
    let before = h.finish();
    assert!(proc.paint_state(&mut h), "a pure paint");
    assert_eq!(h.finish(), before, "nothing of its own to hash");
}
