//! Replays one recorded balance-sheet scenario: sets taxes, refreshes the balance sheet info (with the value calculation replaced by `show_balance_sheet`), and updates the loan display, using fake windows and budget data. The same cases then run against real text and spinner windows, and the final state of each child is compared with the expected recorded output.
use super::*;

thread_local! {}

/// `sprintf_ints` contra o printf da libc (os mesmos especificadores).
#[test]
fn r8_o0_32_sprintf_ints() {
    assert_eq!(sprintf_ints("%d/%d", &[10, 3]), "10/3");
    assert_eq!(sprintf_ints("%02d-%-3d|%+d %u%%", &[5, 7, 9, -1]), "05-7  |+9 4294967295%");
    assert_eq!(sprintf_ints("%5d", &[-42]), "  -42");
}
