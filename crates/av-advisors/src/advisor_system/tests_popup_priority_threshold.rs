use super::*;

/// Parses the link as two 8-digit hex fields using `sscanf` with `%08x%08x`; the width of 8 stops the first field at eight characters.
#[test]
fn scan_hex8_width() {
    let s = b"0000001d00000005rest";
    let mut p = 0;
    assert_eq!(scan_hex8(s, &mut p), Some(0x1d));
    assert_eq!(scan_hex8(s, &mut p), Some(5));
    assert_eq!(p, 16);
    let mut p = 0;
    assert_eq!(scan_hex8(b"zz", &mut p), None);
}
