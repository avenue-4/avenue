use super::*;
use framework::cast::*;

const SAMPLE: &[u8] = b"TKDT,2,,0x8a726b20,0x09400fc5,,,,,,100,174302531,,,,,,,,,,,,,,443,,,,,ETKD";

#[test]
fn plain_record() {
    let s = PropertySet::new();
    assert!(read_legacy_format(&s, 0xEA76_214F, SAMPLE));
    assert_eq!(any::value_u32(&s, 0xFFAE_C905), Some(0x8a72_6b20));
    assert_eq!(any::value_u32(&s, 0xFF5F_15E1), Some(0x0940_0fc5));
    assert_eq!(any::value_u32(&s, 0xFFCC_3B29), Some(100));
    assert_eq!(any::value_u32(&s, 0xFF89_1EAA), Some(174_302_531));
    assert_eq!(any::value_u32(&s, 0xFF53_DBF3), Some(443));
    assert_eq!(s.num_values(), 5);
}

#[test]
fn headers() {
    let mut with = b"2DKT".to_vec();
    with.extend_from_slice(&(SAMPLE.len().trunc::<u32>()).to_le_bytes());
    with.extend_from_slice(SAMPLE);
    assert_eq!(legacy_text(&with), &SAMPLE[4..]);
    let mut len = (SAMPLE.len().trunc::<u32>()).to_le_bytes().to_vec();
    len.extend_from_slice(SAMPLE);
    assert_eq!(legacy_text(&len), &SAMPLE[4..]);
    assert_eq!(legacy_text(SAMPLE), &SAMPLE[4..]);
    assert_eq!(legacy_text(b"ab"), b"");
}

#[test]
fn own_instance_fails_and_defaults() {
    let s = PropertySet::new();
    assert!(!read_legacy_format(&s, 0x8a72_6b20, SAMPLE));
    assert_eq!(s.num_values(), 0);
    // version 0: field 5 is not consumed; empty field 6 -> 0x7DCDED2D
    let s = PropertySet::new();
    assert!(read_legacy_format(&s, 1, b"TKDT,0,,,,,,,7,,,ETKD"));
    assert_eq!(any::value_u32(&s, PROP_DEFAULT_SELECTOR), Some(7));
    assert_eq!(any::value_u32(&s, PROP_ALWAYS), Some(DEFAULT_WITH_SELECTOR));
    let s = PropertySet::new();
    assert!(read_legacy_format(&s, 1, b"TKDT,2,,,,,,,,,,0,"));
    assert_eq!(any::value_u32(&s, PROP_ALWAYS), Some(DEFAULT_WITHOUT_SELECTOR));
    assert_eq!(s.num_values(), 1);
}

#[test]
fn write_format() {
    let s = PropertySet::new();
    read_legacy_format(&s, 1, SAMPLE);
    let out = write_old_format(&s);
    assert_eq!(out, b"TKDT,2,,0x8a726b20,0x09400fc5,,,,,,100,0x0a63a543,,,,,,,,,,,,,,443,,,,,ETKD".as_slice());
    let t = PropertySet::new();
    assert!(read_legacy_format(&t, 1, &out));
    assert_eq!(s.entries(), t.entries());
}
