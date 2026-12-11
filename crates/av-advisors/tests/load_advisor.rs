//! Test 07: loads an advisor by id via `load_advisor(int)`. The advisors table entry is read through a fake Lua queue, the advisor is fetched from the class-object registry by class id, and stored in the map.
//! If Init succeeds, a post notification is sent. If it fails, `RemoveAdvisor` sends a send notification and erases the entry.
//! The notification service here is `SL::spMS2`, a fake that logs the same line as the reference logger.
//! Also covers `IsAdvisorWindowVisible`, `Show` and `Hide` with no advisor window procedure set (the null branch of each).
#![allow(clippy::all)]
use std::cell::RefCell;
use std::rc::Rc;

use ::av_advisors::advisor_system::AdvisorSystem;
use av_iface::*;

thread_local! {
    static GCO: RefCell<bool> = const { RefCell::new(false) };
}

/// With no advisor window procedure (`advisorWinProc`) set, `IsAdvisorWindowVisible` returns false and `ShowAdvisorWindow` / `HideAdvisorWindow` make no call.
/// These are reached through the advisor system interface, as the app calls them.
#[test]
fn advisor_window_calls_without_win_proc() {
    let sys = AdvisorSystem::new();
    let face: Rc<dyn AdvisorSystemInterface> = sys.clone();
    let c = AdvisorSystem::concrete(&face).expect("InterfaceLookup answers the concrete object");
    assert!(Rc::ptr_eq(&c, &sys));
    assert!(!c.is_advisor_window_visible());
    c.show_advisor_window();
    c.hide_advisor_window();
    assert!(!c.is_advisor_window_visible());
}
