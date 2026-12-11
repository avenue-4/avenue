use super::*;
use av_win::win::{WinRef, new_gzwin};

/// Receiving message ID 0xa2bf8acd (-1564505395) brings the window to the front,
/// while the mistyped ID 0xa2bf2bcd is ignored.
#[test]
fn do_win_proc_message_handles_original_tick_id() {
    let (_wm, _gs) = av_win::testing::setup(800, 600);
    let parent: WinRef = new_gzwin();
    let w1: WinRef = new_gzwin();
    let w2: WinRef = new_gzwin();
    parent.child_add(&w1);
    parent.child_add(&w2);
    // w2 is now at the front (index 0); w1 is behind it at index 1.
    let proc = TimeDisplayMiniWindowWinProc::new();
    let mut bad = Message::new(0xa2bf_2bcd, 0, 0, 0);
    assert!(!proc.do_win_proc_message(&*w1, &mut bad));
    assert!(Rc::ptr_eq(&parent.win().children()[1], &w1));
    let mut tick = Message::new(0xa2bf_8acd, 0, 0, 0);
    assert!(!proc.do_win_proc_message(&*w1, &mut tick));
    // PullToFront moved w1 to the front (index 0) of parent's child list.
    assert!(Rc::ptr_eq(&parent.win().children()[0], &w1));
    av_win::services::clear_all();
}
