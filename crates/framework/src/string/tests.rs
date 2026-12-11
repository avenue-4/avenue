use super::*;

#[test]
fn test_basic_ops() {
    let mut s = EngineString::from_str("Hello, World!");
    assert_eq!(s.strlen(), 13);
    assert!(s.begins_with("Hello"));
    assert!(s.ends_with("World!"));

    s.make_lower();
    assert_eq!(s.as_str(), "hello, world!");

    s.make_upper();
    assert_eq!(s.as_str(), "HELLO, WORLD!");
}

#[test]
fn test_split() {
    let s = EngineString::from_str("one:two:three");
    let parts = s.split_token_delimited(':');
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0].as_str(), "one");
    assert_eq!(parts[2].as_str(), "three");
}

#[test]
fn test_case_insensitive() {
    let a = EngineString::from_str("Hello");
    let b = EngineString::from_str("hello");
    assert!(!a.is_equal(&b, true));
    assert!(a.is_equal(&b, false));
}
