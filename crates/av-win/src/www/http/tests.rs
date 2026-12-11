use super::*;

fn words(v: &[Vec<u8>], n: usize) -> Vec<String> {
    v.iter().take(n).map(|s| String::from_utf8_lossy(s).into_owned()).collect()
}

#[test]
fn separated_list_splits_trims_and_counts() {
    let (n, v) = get_separated_string_list(b"a=1; b = 2 ;c", 40, true, b';', true);
    assert_eq!(n, 3);
    assert_eq!(words(&v, 4), ["a=1", "b = 2", "c", ""]);
    assert_eq!(v.len(), 40);
    // Without trim the blanks stay.
    let (n, v) = get_separated_string_list(b" a ; b ", 4, false, b';', false);
    assert_eq!((n, words(&v, 2)), (2, vec![" a ".to_string(), " b ".to_string()]));
    // A trailing separator adds an empty piece that is not counted... the piece before it is.
    let (n, v) = get_separated_string_list(b"x;", 4, false, b';', true);
    assert_eq!((n, words(&v, 2)), (1, vec!["x".to_string(), String::new()]));
    // Quotes: the separator inside is kept, the quotes dropped.
    let (n, v) = get_separated_string_list(b"a=\"x;y\";b", 4, true, b';', true);
    assert_eq!((n, words(&v, 2)), (2, vec!["a=x;y".to_string(), "b".to_string()]));
    // Without quote handling the quote is a plain character.
    let (n, v) = get_separated_string_list(b"\"p;q\"", 4, false, b';', false);
    assert_eq!((n, words(&v, 2)), (2, vec!["\"p".to_string(), "q\"".to_string()]));
}

#[test]
fn separated_list_stops_at_the_slot_count_and_handles_empty_cases() {
    let (n, v) = get_separated_string_list(b"1,2,3,4", 2, false, b',', true);
    assert_eq!((n, words(&v, 2)), (2, vec!["1".to_string(), "2".to_string()]));
    assert_eq!(get_separated_string_list(b"x", 0, false, b',', true).0, 0);
    assert_eq!(get_separated_string_list(b"", 3, false, b',', true).0, 0);
    // Blanks only: the piece trims to nothing but still counts (the end of the input
    // counts a non-empty piece before it trims).
    let (n, v) = get_separated_string_list(b"  ", 3, false, b',', true);
    assert_eq!((n, words(&v, 1)), (1, vec![String::new()]));
    let (n, v) = get_separated_string_list(b"  ", 3, false, b',', false);
    assert_eq!((n, words(&v, 1)), (1, vec!["  ".to_string()]));
    // A lone quote: no piece came out, the whole input lands in slot 0 and 0 comes back.
    let (n, v) = get_separated_string_list(b"\"", 3, true, b';', true);
    assert_eq!((n, words(&v, 1)), (0, vec!["\"".to_string()]));
}

#[test]
fn atoi_and_tokens() {
    assert_eq!(atoi(b"  -42xyz"), -42);
    assert_eq!(atoi(b"+7"), 7);
    assert_eq!(atoi(b"x"), 0);
    assert_eq!(atoi(b"99999999999"), 99999999999i64.trunc::<i32>());
    assert_eq!(scan_tokens(b" a\tb\x0bc  d", 3), vec![b"a".to_vec(), b"b".to_vec(), b"c".to_vec()]);
    assert_eq!(scan_tokens(b"ab\0cd", 5), vec![b"ab".to_vec()]);
}

#[test]
fn date_types() {
    assert_eq!(get_date_type_from_string(b"Sun, 06 Nov 1994 08:49:37 GMT"), 1);
    assert_eq!(get_date_type_from_string(b"Sun, 06-Nov-1994 08:49:37 GMT"), 1);
    assert_eq!(get_date_type_from_string(b"Sunday, 06-Nov-94 08:49:37 GMT"), 2);
    assert_eq!(get_date_type_from_string(b"Sunday, 06-Nov-1994 08:49:37 GMT"), 3);
    assert_eq!(get_date_type_from_string(b"Sun Nov  6 08:49:37 1994"), 4);
    assert_eq!(get_date_type_from_string(b"Sun Nov  6 08:49 19945"), 0);
    assert_eq!(get_date_type_from_string(b"not a date"), 0);
    assert_eq!(get_date_type_from_string(&[b'a'; 48]), 0);
    // Comma not at 3 and the length outside 30..=35.
    assert_eq!(get_date_type_from_string(b"Sunday, 6 Nov 94 08:49:37 GMT"), 0);
}

#[test]
fn parse_each_kind() {
    let want = ParsedDateTime { weekday: 7, mday: 6, month: 11, year: 1994, yday: 311, hour: 8, min: 49, sec: 37 };
    assert_eq!(parse_date_time_string(b"Sun, 06 Nov 1994 08:49:37 GMT"), Some(want));
    assert_eq!(parse_date_time_string(b"Sun, 06-Nov-1994 08:49:37 GMT"), Some(want));
    assert_eq!(parse_date_time_string(b"Sunday, 06-Nov-94 08:49:37 GMT"), Some(want));
    assert_eq!(parse_date_time_string(b"Sunday, 06-Nov-1994 08:49:37 GMT"), Some(want));
    // asctime: the original blanks s[colon] and s[colon + 2], which eats the minutes' last
    // digit: "08 4 :37 1994" reads as minute 4 and second atoi(":37") = 0.
    assert_eq!(parse_date_time_string(b"Sun Nov  6 08:49:37 1994"), Some(ParsedDateTime { min: 4, sec: 0, ..want }));
    // Case-insensitive names, an unknown name gives 0, years below 50 are 20xx, and a leap
    // year adds 2 instead of 1 to the day-of-year.
    let d = parse_date_time_string(b"SUN, 29 Feb 04 00:00:01 GMT").map(|d| (d.weekday, d.year, d.yday));
    assert_eq!(d, None); // 26 characters: not a recognised length
    let d = parse_date_time_string(b"Xyz, 29 Feb 2004 00:00:01 GMT").unwrap();
    assert_eq!((d.weekday, d.month, d.year, d.yday), (0, 2, 2004, 29 + 2 + 31));
    assert_eq!(parse_date_time_string(b"garbage"), None);
}

#[test]
fn time_string_to_seconds_is_local_mktime() {
    assert_eq!(time_string_to_seconds(b"garbage"), 0);
    let a = time_string_to_seconds(b"Sun, 06 Nov 1994 08:49:37 GMT");
    let b = time_string_to_seconds(b"Sun, 06 Nov 1994 08:49:38 GMT");
    assert_ne!(a, 0);
    assert_eq!(b - a, 1);
    assert_eq!(time_string_to_seconds(b"Sunday, 06-Nov-94 08:49:37 GMT"), a);
    // asctime reads minute 4 second 0 (see parse_each_kind): 8:04:00.
    assert_eq!(time_string_to_seconds(b"Sun Nov  6 08:49:37 1994"), a - (45 * 60 + 37));
}
