use super::*;
use av_iface::prelude::ctx;

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

struct FakeMs2;
impl MessageServer2Interface for FakeMs2 {
    fn message_send(&self, _m: &MessageRef) -> bool {
        unreachable!()
    }
    fn message_post(&self, _m: &MessageRef, _f: bool) -> bool {
        unreachable!()
    }
    fn add_notification(&self, _t: &TargetRef, id: u32) -> bool {
        LOG.with(|l| l.borrow_mut().push(format!("add {id:08x}")));
        true
    }
    fn remove_notification(&self, _t: &TargetRef, id: u32) -> bool {
        LOG.with(|l| l.borrow_mut().push(format!("remove {id:08x}")));
        true
    }
    fn general_message_post_to_target(&self, m: &MessageRef, _t: &TargetRef) -> bool {
        LOG.with(|l| l.borrow_mut().push(format!("post {:08x}", m.get_type())));
        true
    }
    fn cancel_general_message_posts_to_target(&self, _t: &TargetRef) -> bool {
        unreachable!()
    }
    fn on_tick(&self, _n: u32) -> bool {
        unreachable!()
    }
    fn get_message_queue_size(&self) -> u32 {
        unreachable!()
    }
    fn set_always_clear_queue_on_tick(&self, _b: bool) {
        unreachable!()
    }
}

/// Init and Shutdown are guarded so that a second call does nothing: each checks a state field at its start and returns early if it has already run.
/// The magic constants -1979057564, -360488837 and 651370178 are literal values embedded directly in the code.
#[test]
fn r7_o0_31_init_shutdown_notifications() {
    let ms2: Rc<dyn MessageServer2Interface> = Rc::new(FakeMs2);
    ctx().set_ms2(Some(ms2));
    let t = AdvisorPopupTracker::new();
    assert!(t.init());
    assert!(t.init());
    assert!(t.shutdown());
    assert!(t.shutdown());
    ctx().set_ms2(None);
    let log = LOG.with(|l| l.borrow().clone());
    assert_eq!(
        log,
        [
            "add 8a09fa64",
            "add ea83607b",
            "add 26d31ec2",
            "post ea83607b",
            "remove 8a09fa64",
            "remove ea83607b",
            "remove 26d31ec2"
        ]
    );
    assert!(!t.is_initialized());
}

/// A second close (a repeated Close button, link or invalid-advice message reaching the window proc after the
/// dialog was already ended), or a close while no dialog is stored, leaves the tracker untouched instead of
/// panicking: there is no dialog to disable and no window to tear down again.
#[test]
fn end_dialog_without_a_stored_dialog_returns_cleanly() {
    let t = AdvisorPopupTracker::new();
    let w: WinRef = av_win::controls::r#gen::WinGen::new();
    t.end_dialog(&*w);
    t.end_dialog(&*w);
    assert!(t.dialog.borrow().is_none());
}
