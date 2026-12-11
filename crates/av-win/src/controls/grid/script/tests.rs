use super::*;

fn toks(s: &str, d: u8, max: u32) -> Vec<String> {
    parse_delimited_text(s.as_bytes(), d, max).into_iter().map(|t| String::from_utf8(t).unwrap()).collect()
}

#[test]
fn parse_delimited_text_like_rizzo() {
    assert_eq!(toks("  1, 2 ,3", b',', 11), vec!["1", "2", "3"]);
    assert_eq!(toks("a,\"b,c\",d", b',', 11), vec!["a", "b,c", "d"]);
    assert_eq!(toks("a,b,c,d", b',', 2), vec!["a", "b"]);
    assert_eq!(toks("x ,y  ", b',', 11), vec!["x", "y  "]);
    assert_eq!(toks("   ", b',', 11), Vec::<String>::new());
    assert_eq!(toks("a b\tc", b' ', 11), vec!["a", "b", "c"]);
    assert_eq!(toks("a,,b", b',', 11), vec!["a", "", "b"]);
}

#[test]
fn convert_and_hex_helpers() {
    assert_eq!(convert_to_uint_ptr_a(b"12"), 12);
    assert_eq!(convert_to_uint_ptr_a(b"0x1F"), 0x1F);
    assert_eq!(convert_to_uint_ptr_a(b"1F"), 0x1F);
    assert_eq!(convert_to_uint_ptr_a(b"-1").trunc::<i32>(), -1);
    assert_eq!(convert_to_uint_ptr_a(b""), 0);
    assert_eq!(ato_uint32_hex_a(b" 0x41000"), 0x41000);
    assert_eq!(ato_uint32_hex_a(b"123456789"), 0x1234_5678);
    assert_eq!(ato_uint32_hex_a(b"zz"), 0);
    let (mut a, mut b) = (7, 9);
    assert_eq!(scan_hex_pair_08(b"6a231eaa,0a6cf0d3", &mut a, &mut b), 2);
    assert_eq!((a, b), (0x6A23_1EAA, 0x0A6C_F0D3));
    let (mut a, mut b) = (7, 9);
    assert_eq!(scan_hex_pair_08(b"zz", &mut a, &mut b), 0);
    assert_eq!((a, b), (7, 9));
    let mut v = [1, 2, 3];
    assert_eq!(scan_three_ints(b"4, 5,-6", &mut v), 3);
    assert_eq!(v, [4, 5, -6]);
    assert_eq!(scan_three_ints(b"4 ,5,6", &mut v), 1);
}
