use super::*;

/// `QUERY_NOTIFICATIONS`: the six immediate Init notifications: 172322197, 172322198, 651370178, -1497917950, 1721067540, 1763999175.
#[test]
fn query_notifications_match_decomp() {
    let d: [i32; 6] = [172322197, 172322198, 651370178, -1497917950, 1721067540, 1763999175];
    assert_eq!(QUERY_NOTIFICATIONS.ids(), &d.map(i32::cast_unsigned)[..]);
}
