use super::*;

#[test]
fn scanf_subset() {
    assert_eq!(scan_format_ints("(1,2,3)(4,5,6)", "(%d,%d,%d)(%d,%d,%d)"), vec![1, 2, 3, 4, 5, 6]);
    // A blank between the groups is not in the format: sscanf stops at 3.
    assert_eq!(scan_format_ints("(1, 2, 3) (4,5,6)", "(%d,%d,%d)(%d,%d,%d)"), vec![1, 2, 3]);
    assert_eq!(scan_format_ints("  -7x", "%d"), vec![-7]);
    assert_eq!(scan_format_ints("x", "%d"), Vec::<i32>::new());
}

#[test]
fn hex_colour_like_sscanf() {
    let mut c = [0u32; 3];
    scan_hex_color(b"#FF8000Red\0", &mut c);
    assert_eq!(c, [0xFF, 0x80, 0x00]);
    scan_hex_color(b"#1234zz", &mut c);
    assert_eq!(c, [0x12, 0x34, 0x00]);
}

#[test]
fn compare_strings_like_strcmp() {
    assert!(compare_strings(b"a", b"b", true) < 0);
    assert!(compare_strings(b"B", b"a", true) < 0);
    assert!(compare_strings(b"B", b"a", false) > 0);
    assert_eq!(compare_strings(b"ab\0c", b"ab", true), 0);
    // Unsigned bytes.
    assert!(compare_strings(&[0xE9], b"z", true) > 0);
}

#[test]
fn libcxx_sort_orders() {
    let less = |a: &i32, b: &i32| a < b;
    for n in 0..40 {
        let mut v: Vec<i32> = (0..n).map(|i| (i * 7919 + 13) % 17).collect();
        let mut want = v.clone();
        want.sort_unstable();
        libcxx_sort(&mut v, &less);
        assert_eq!(v, want, "n = {n}");
    }
    let mut big: Vec<i32> = (0..1500).map(|i| (i * 104729 + 7) % 1013).collect();
    let mut want = big.clone();
    want.sort_unstable();
    libcxx_sort(&mut big, &less);
    assert_eq!(big, want);
}
