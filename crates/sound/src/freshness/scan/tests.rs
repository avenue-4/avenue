use super::*;

#[test]
fn split_token_is_a_substring_split() {
    let mut s = b"version 7\r\n#\tvol".to_vec();
    assert_eq!(split_token(&mut s, b"version"), b"");
    assert_eq!(s, b" 7\r\n#\tvol");
    assert_eq!(split_token(&mut s, b"\n"), b" 7\r");
    assert_eq!(s, b"#\tvol");
    // Not found: empty token, string unchanged.
    assert_eq!(split_token(&mut s, b"("), b"");
    assert_eq!(s, b"#\tvol");
    // Delimiter at the start: empty token, delimiter removed.
    let mut t = b"(0,5)\t(1,2)".to_vec();
    assert_eq!(split_token(&mut t, b"("), b"");
    assert_eq!(split_token(&mut t, b")"), b"0,5");
    assert_eq!(split_token(&mut t, b"("), b"\t");
    assert_eq!(split_token(&mut t, b")"), b"1,2");
    assert_eq!(split_token(&mut t, b"("), b"");
}

#[test]
fn right_and_begins_with() {
    assert_eq!(right(b"am_x_bec82bdc", 8), b"bec82bdc");
    assert_eq!(right(b"abc", 8), b"abc");
    assert!(begins_with(b"version 7", b"version"));
    assert!(!begins_with(b"Version 7", b"version"));
}

#[test]
fn sscanf_stops_at_the_first_failure() {
    let (mut a, mut b, mut c) = (-1, -1, -1);
    let mut s = b"keep".to_vec();
    let n = sscanf(
        b"\t1\t2\tname.xa",
        b"\t%d\t%d\t%d\t%s",
        &mut [Conv::Int(&mut a), Conv::Int(&mut b), Conv::Int(&mut c), Conv::Str(&mut s)],
    );
    assert_eq!((n, a, b, c), (2, 1, 2, -1));
    assert_eq!(s, b"keep", "%s after a failed %d is not reached");
    // White space in the format matches spaces too, and none at all.
    let n = sscanf(b"   937     0", b"\t%d\t%d", &mut [Conv::Int(&mut a), Conv::Int(&mut b)]);
    assert_eq!((n, a, b), (2, 937, 0));
    // "%d,%d" on a parenthesised pair fails at once.
    let (mut x, mut y) = (7, 8);
    assert_eq!(sscanf(b"(0,5)", b"%d,%d", &mut [Conv::Int(&mut x), Conv::Int(&mut y)]), 0);
    assert_eq!((x, y), (7, 8));
    assert_eq!(sscanf(b"0,5", b"%d,%d", &mut [Conv::Int(&mut x), Conv::Int(&mut y)]), 2);
    assert_eq!((x, y), (0, 5));
    assert_eq!(sscanf(b"-3", b"%d", &mut [Conv::Int(&mut x)]), 1);
    assert_eq!(x, -3);
    // strtoimax then truncation to int.
    assert_eq!(sscanf(b"4294967304", b"%d", &mut [Conv::Int(&mut x)]), 1);
    assert_eq!(x, 8);
}
