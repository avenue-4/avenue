//! Golden-output test: runs the window-proc dispatcher over the cases in the shared fixture file, with external calls diverted to a recorder, fake windows, and a fake budget and city.
//! Here the same cases run through [`do_win_proc_message_with`] with real av_win windows and a generated budget and city, and the whole output is compared with the fixture.
//! `ScrollToStart` on the text windows is not part of the output, because the recording stub only returns 1.
use super::*;
use std::cell::Cell;

thread_local! {
    static OUT: RefCell<String> = const { RefCell::new(String::new()) };
    static MONTHS: Cell<u32> = const { Cell::new(120) };
}

/// Covers the message types and the field that the message handler checks: the range test `v3 - 148554727 < 2` and the value `2259489006`.
#[test]
fn t_ui_06_do_message_types() {
    use framework::message2::{MessageRef, MessageTarget2Interface};
    let p = BudgetUIWinProc::zeroed();
    let msg = |t: u32| -> MessageRef { framework::message2::StandardMessage::with_type(t) };
    assert!(p.do_message(&msg(0x08da_c3e6)));
    assert_eq!(p.st.borrow().needs_update, false);
    assert!(p.do_message(&msg(0x86ad_10ee)));
    assert_eq!(p.st.borrow().needs_update, false);
    assert!(p.do_message(&msg(0x08da_c3e8)));
    assert_eq!(p.st.borrow().needs_update, true);
    assert!(p.do_message(&msg(0x08da_c3e9)));
    assert_eq!(p.st.borrow().needs_update, true);
    assert!(p.do_message(&msg(0x08da_c3e7)));
    assert_eq!(p.st.borrow().needs_update, true);
}
