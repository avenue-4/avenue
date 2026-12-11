//! This test replays a fixed script against the tooltip manager: construction, reference counting, destruction, the static timer callback, Init, Shutdown and message handling.
//! It uses fake message, window manager, callout box and timer services that log the same lines as the recorded reference run, so the output can be compared line for line.
use super::*;

thread_local! {
    static VISIBLE: Cell<bool> = const { Cell::new(false) };
    static BUFS: RefCell<Vec<(Rc<dyn BufferInterface>, &'static str)>> = const { RefCell::new(Vec::new()) };
}

/// Init's `new WinCalloutBox` without a test factory is the av_advisors class.
#[test]
fn new_callout_box_defaults_to_the_advisors_class() {
    NEW_CALLOUT_BOX.with(|f| f.set(None));
    let b = new_callout_box();
    let any: &dyn Any = &*b;
    assert!(any.downcast_ref::<::av_advisors::win_callout_box::WinCalloutBox>().is_some());
}
