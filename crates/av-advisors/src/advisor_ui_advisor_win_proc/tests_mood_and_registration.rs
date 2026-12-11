use super::*;

/// `ShowWindow` and `HideWindow` read the selected-advisor index as unsigned, so the panel's -1 (no individual advisor selected) takes the all-heads branch. Opening the Advisors panel therefore enables all seven heads, and they load their models. A signed comparison would enable none.
#[test]
fn enable_heads_without_individual_advisor_reaches_every_head() {
    use av_iface::AdvisorUIImageWinProcInterface;
    let w = AdvisorUIAdvisorWinProc::new();
    assert_eq!(w.advisor_index.get(), -1);
    // The bound is the fixed head count; both tables are sliced to it first.
    for (head, id) in w.head_procs[..7].iter().zip(&K_ADVISOR_INDEX_TO_ID_TABLE[..7]) {
        *head.borrow_mut() = Some(AdvisorUIImageWinProc::new(*id));
    }
    w.enable_heads(true);
    for (i, head) in w.head_procs[..7].iter().enumerate() {
        let p = head.borrow().clone().expect("head");
        assert!(AdvisorUIImageWinProcInterface::enabled(&*p), "head {i} not enabled");
    }
}

/// `SetLarge` and `SetSmallIndividualAdvisorWindow` return immediately unless the index, read as unsigned, is at most 6. With -1 they touch no window, and there is none here, so continuing would panic in `GetParentWin`.
#[test]
fn individual_size_without_individual_advisor_does_nothing() {
    let w = AdvisorUIAdvisorWinProc::new();
    w.set_small_individual_advisor_window();
    w.set_large_individual_advisor_window();
    assert_eq!((w.advisor_index.get(), w.window_mode.get()), (-1, 0));
}

/// The constructor sets both index fields to -1 and leaves the rest empty.
#[test]
fn ctor_fields() {
    let w = AdvisorUIAdvisorWinProc::new();
    assert_eq!((w.advisor_id.get(), w.advisor_index.get(), w.window_mode.get()), (-1, -1, 0));
    assert!(!w.registered.get() && !w.is_large_window.get() && !w.is_visible.get());
    assert!(w.query_interface(IID_IGZWINPROC) && !w.query_interface(0x1234));
    assert_eq!(w.ref_count.get(), 1);
    assert_eq!(w.release(), 0);
}
