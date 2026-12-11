use super::*;

/// Computes `material_flags`: if bit `0x400` of the flags word is set, bit 3 is cleared;
/// otherwise bit 3 is set. Modes 0, 2, 5 and 6 of the mode value are the cases this covers.
#[test]
fn material_flags_by_mode() {
    assert_eq!(material_flags(0xffff, 0, 0), (0xff7f, false));
    assert_eq!(material_flags(0xffff, 0x400, 2), (0xff75, false));
    assert_eq!(material_flags(0x0000, 0, 5), (0x0018, true));
    assert_eq!(material_flags(0xffff, 0x400, 6), (0xff75, true));
    assert_eq!(material_flags(0x0001, 0, 7), (0x0009, false));
}
