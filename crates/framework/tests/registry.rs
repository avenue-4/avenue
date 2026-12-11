//! Covers `Register`, `MakeRegistryName` and `EnumCategory`: splitting `category://key/value` names, enumerating a category in insertion order, and building registry names.
//! The expected values are the reference results for the same inputs.

use framework::EngineString;
use framework::registry::Registry;
use std::cell::RefCell;
use std::ffi::c_void;

thread_local! {
    static SEEN: RefCell<Vec<(String, String, usize)>> = const { RefCell::new(Vec::new()) };
}

fn cb(k: &EngineString, v: &EngineString, user_data: *mut c_void) {
    SEEN.with(|s| s.borrow_mut().push((k.as_str().to_string(), v.as_str().to_string(), user_data as usize)));
}

/// Enumerates `category` with data 7 and returns (ret, [(key, value, data)]).
fn enumerate(reg: &mut Registry, category: &str) -> (bool, Vec<(String, String, usize)>) {
    SEEN.with(|s| s.borrow_mut().clear());
    let ret = reg.enum_category(category, Some(cb), 7 as *mut c_void);
    (ret, SEEN.with(|s| s.borrow().clone()))
}

fn entry(k: &str, v: &str) -> (String, String, usize) {
    (k.to_string(), v.to_string(), 7)
}

/// Categories are exact (case-sensitive, no prefix matching); entries of one category come back
/// in insertion order; text after the value's "/" is ignored; an empty key and value is
/// allowed; an unknown category enumerates nothing but succeeds.
#[test]
fn register_and_enum_category() {
    let mut reg = Registry::new();
    for n in [
        "CN_PDBS://b/1",
        "CN_PDBS://a/2",
        "CN_PDBS://b/3",
        "CN_PDB://z/9",
        "CN_PDBSX://y/8",
        "cn_pdbs://x/7",
        "CN_PDBS://c/4/extra",
        "CN_PDBS:///",
    ] {
        assert!(reg.register(n), "{n}");
    }
    let want = vec![entry("b", "1"), entry("a", "2"), entry("b", "3"), entry("c", "4"), entry("", "")];
    assert_eq!(enumerate(&mut reg, "CN_PDBS"), (true, want));
    assert_eq!(enumerate(&mut reg, "CN_PDB"), (true, vec![entry("z", "9")]));
    assert_eq!(enumerate(&mut reg, "CN_PDBSX"), (true, vec![entry("y", "8")]));
    assert_eq!(enumerate(&mut reg, "cn_pdbs"), (true, vec![entry("x", "7")]));
    assert_eq!(enumerate(&mut reg, "CN_PD"), (true, vec![]));
    assert_eq!(enumerate(&mut reg, "none"), (true, vec![]));
}

/// The category ends at the first "://"; the value keeps its ':'; "cat:/" is not a separator.
#[test]
fn register_separator_rules() {
    let mut reg = Registry::new();
    for n in ["://k/v", "a://b://c/d", "x://k/v:w", "cat:/x://k/v", "e:///"] {
        assert!(reg.register(n), "{n}");
    }
    assert_eq!(enumerate(&mut reg, ""), (true, vec![entry("k", "v")]));
    assert_eq!(enumerate(&mut reg, "a"), (true, vec![entry("b:", "")]));
    assert_eq!(enumerate(&mut reg, "x"), (true, vec![entry("k", "v:w")]));
    assert_eq!(enumerate(&mut reg, "cat:/x"), (true, vec![entry("k", "v")]));
    assert_eq!(enumerate(&mut reg, "e"), (true, vec![entry("", "")]));
}

/// `EnumCategory` with a NULL callback or NULL data returns false; with both it enumerates.
#[test]
fn enum_category_requires_callback_and_data() {
    let mut reg = Registry::new();
    assert!(reg.register("cat://k/v"));
    SEEN.with(|s| s.borrow_mut().clear());
    assert!(!reg.enum_category("cat", Some(cb), std::ptr::null_mut()));
    assert!(!reg.enum_category("cat", None, 7 as *mut c_void));
    assert!(SEEN.with(|s| s.borrow().is_empty()));
    assert_eq!(enumerate(&mut reg, "cat"), (true, vec![entry("k", "v")]));
}

/// A name without "://" or without a "/" after the key makes the original throw
/// `std::out_of_range` (uncaught: abort); the port panics.
#[test]
fn register_malformed_names_panic() {
    for n in ["noseparator", "cat://novalue"] {
        let r = std::panic::catch_unwind(|| Registry::new().register(n));
        assert!(r.is_err(), "{n}");
    }
}

/// `MakeRegistryName(category, key, value, out)`: "<category://key/value>"; empty parts are kept;
/// a NULL category fails and leaves `out` untouched.
#[test]
fn make_registry_name() {
    let make = |cat: Option<&str>, key: &str, value: &str| {
        let reg = Registry::new();
        let mut out = EngineString::from_str("untouched");
        let r = reg.make_registry_name(cat, key, value, &mut out);
        (r, out.as_str().to_string())
    };
    assert_eq!(make(Some("CN_PDBS"), "key", "value"), (true, "CN_PDBS://key/value".to_string()));
    assert_eq!(make(Some(""), "", ""), (true, ":///".to_string()));
    assert_eq!(make(None, "key", "value"), (false, "untouched".to_string()));
    assert_eq!(make(Some("a/b"), "c://d", "e/f"), (true, "a/b://c://d/e/f".to_string()));
}
