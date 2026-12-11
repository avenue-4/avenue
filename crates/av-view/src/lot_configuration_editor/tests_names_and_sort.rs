use super::*;

/// The picker filter's dispatch and the grid sort table: sort buttons appear only for type 3 and code 0x287259f6, and the 'A'..'Z' letter filter applies to the field at offset 0x8 when the type is 3 or 5.
#[test]
fn filter_dispatch_follows_disassembly() {
    assert_eq!(filter_action(3, u64::from(LCE_NOTIFY_BUTTON), 0x097c_efb2), FilterAction::Sort(0x097c_efb2));
    assert_eq!(filter_action(5, u64::from(LCE_NOTIFY_BUTTON), 0x097c_efb2), FilterAction::Pass);
    assert_eq!(filter_action(3, u64::from(LCE_NOTIFY_BUTTON), 0x1234), FilterAction::Pass);
    assert_eq!(filter_action(5, u64::from(b'Q'), 0), FilterAction::Letter((b'Q').cast_signed()));
    assert_eq!(filter_action(3, u64::from(b'A'), 0x097c_efb2), FilterAction::Letter((b'A').cast_signed()));
    assert_eq!(filter_action(5, u64::from(b'a'), 0), FilterAction::Pass);
    assert_eq!(filter_action(4, u64::from(b'Q'), 0), FilterAction::Pass);
    assert_eq!(grid_sort_target(0xe943_2dd8), Some((0xe926_4e71, 1)));
}
