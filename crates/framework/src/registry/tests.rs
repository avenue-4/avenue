use super::*;

/// The text before the first NUL is kept; a string without NUL is unchanged.
#[test]
fn until_nul_cuts_at_first_nul() {
    assert_eq!(until_nul("ab\0cd\0e"), "ab");
    assert_eq!(until_nul("abc"), "abc");
    assert_eq!(until_nul("\0abc"), "");
    assert_eq!(until_nul(""), "");
}

/// A miss is reported as the 32-bit all-ones position, a hit as its byte offset.
#[test]
fn find_u32_reports_miss_as_all_ones() {
    assert_eq!(find_u32("abc", "x"), u32::MAX);
    assert_eq!(find_u32("a://b", CATEGORY_SEPARATOR), 1);
    assert_eq!(find_u32("k/v/w", TOKEN_SEPARATOR), 1);
    assert_eq!(find_u32("", "/"), u32::MAX);
}

/// `substr_to` clamps the length to the string (all-ones meaning "the rest"), `substr_from`
/// accepts a start equal to the length and gives the empty tail.
#[test]
fn substr_helpers_bounds() {
    assert_eq!(substr_to("abc", u32::MAX), "abc");
    assert_eq!(substr_to("abc", 1), "a");
    assert_eq!(substr_to("abc", 0), "");
    assert_eq!(substr_from("abc", 0), "abc");
    assert_eq!(substr_from("abc", 2), "c");
    assert_eq!(substr_from("abc", 3), "");
}

/// A start past the end is the out-of-range error of the original's `substr`.
#[test]
#[should_panic(expected = "std::out_of_range")]
fn substr_from_past_end_panics() {
    let _ = substr_from("abc", 4);
}

/// Key and value are cut at their first NUL, the category keeps it; enumeration cuts the asked
/// category at its NUL, so such a category can never be matched.
#[test]
fn register_nul_handling() {
    let mut reg = Registry::new();
    assert!(reg.register("cat://k\0x/v\0y"));
    assert_eq!(reg.map.get("cat"), Some(&vec![("k".to_string(), "v".to_string())]));
    assert!(reg.register("c\0t://a/b"));
    assert!(reg.map.contains_key("c\0t"));
    assert!(!reg.map.contains_key("c"));
    fn count(_: &EngineString, _: &EngineString, data: *mut std::ffi::c_void) {
        // SAFETY: the test passes a pointer to a live `u32`.
        unsafe { *data.cast::<u32>() += 1 };
    }
    let mut n = 0u32;
    assert!(reg.enum_category("c\0t", Some(count), (&raw mut n).cast()));
    assert_eq!(n, 0);
    assert!(reg.enum_category("cat\0ignored", Some(count), (&raw mut n).cast()));
    assert_eq!(n, 1);
}

/// A trailing "/" gives an empty value; anything after the value's own "/" is dropped.
#[test]
fn register_value_edges() {
    let mut reg = Registry::new();
    assert!(reg.register("cat://k/"));
    assert!(reg.register("cat://k2/v/w/x"));
    assert_eq!(reg.map["cat"], vec![("k".to_string(), String::new()), ("k2".to_string(), "v".to_string())]);
}

/// Registered names live in their own table: they do not show up as typed values.
#[test]
fn register_does_not_touch_typed_entries() {
    let mut reg = Registry::new();
    assert!(reg.register("cat://k/v"));
    assert_eq!(reg.keys().count(), 0);
    assert!(!reg.contains_key("k"));
    assert!(!reg.contains_key("cat://k/v"));
}

/// Each part of a built name is cut at its first NUL before joining.
#[test]
fn make_registry_name_cuts_parts_at_nul() {
    let reg = Registry::new();
    let mut out = EngineString::from_str("");
    assert!(reg.make_registry_name(Some("ab\0c"), "k\0z", "v\0", &mut out));
    assert_eq!(out.as_str(), "ab://k/v");
}

/// A built name registers back to the same category, key and value.
#[test]
fn make_then_register_round_trips() {
    let mut reg = Registry::new();
    let mut name = EngineString::from_str("");
    assert!(reg.make_registry_name(Some("CN_PDBS"), "Key", "Value", &mut name));
    assert!(reg.register(name.as_str()));
    assert_eq!(reg.map["CN_PDBS"], vec![("Key".to_string(), "Value".to_string())]);
}

/// Each typed getter answers only for a value stored with its own type.
#[test]
fn typed_values_round_trip_and_reject_other_types() {
    let mut reg = Registry::new();
    reg.set_int("i", -7);
    reg.set_uint("u", u32::MAX);
    reg.set_float("f", 1.5);
    reg.set_string("s", "text");
    reg.set_bool("b", true);
    assert_eq!(reg.get_int("i"), Some(-7));
    assert_eq!(reg.get_uint("u"), Some(u32::MAX));
    assert_eq!(reg.get_float("f"), Some(1.5));
    assert_eq!(reg.get_string("s"), Some("text"));
    assert_eq!(reg.get_bool("b"), Some(true));
    assert_eq!(reg.get_uint("i"), None);
    assert_eq!(reg.get_int("u"), None);
    assert_eq!(reg.get_int("f"), None);
    assert_eq!(reg.get_string("b"), None);
    assert_eq!(reg.get_bool("s"), None);
    assert_eq!(reg.get_float("missing"), None);
}

/// Setting an existing key replaces its value, even with a different type.
#[test]
fn overwrite_replaces_value_and_type() {
    let mut reg = Registry::new();
    reg.set_int("k", 1);
    reg.set_int("k", 2);
    assert_eq!(reg.get_int("k"), Some(2));
    reg.set_string("k", "now a string");
    assert_eq!(reg.get_int("k"), None);
    assert_eq!(reg.get_string("k"), Some("now a string"));
    assert_eq!(reg.keys().count(), 1);
}

/// `remove` reports whether the key existed; afterwards the key is gone.
#[test]
fn remove_and_contains_key() {
    let mut reg = Registry::new();
    reg.set_bool("flag", false);
    assert!(reg.contains_key("flag"));
    assert_eq!(reg.get_bool("flag"), Some(false));
    assert!(reg.remove("flag"));
    assert!(!reg.contains_key("flag"));
    assert!(!reg.remove("flag"));
    assert_eq!(reg.get_bool("flag"), None);
}

/// Keys come back in byte order whatever the insertion order, so walks are reproducible.
#[test]
fn keys_are_sorted() {
    let mut reg = Registry::default();
    for k in ["zeta", "Alpha", "beta", "alpha", "_x"] {
        reg.set_int(k, 0);
    }
    assert_eq!(reg.keys().collect::<Vec<_>>(), ["Alpha", "_x", "alpha", "beta", "zeta"]);
}

/// A NaN float is stored and returned as NaN.
#[test]
fn float_nan_is_kept() {
    let mut reg = Registry::new();
    reg.set_float("nan", f32::NAN);
    assert!(reg.get_float("nan").is_some_and(f32::is_nan));
}

/// A clone is independent of its source, for typed values and registered names alike.
#[test]
fn clone_is_independent() {
    let mut a = Registry::new();
    a.set_int("k", 1);
    assert!(a.register("cat://x/y"));
    let mut b = a.clone();
    b.set_int("k", 2);
    b.set_int("only_b", 3);
    assert!(b.register("cat://z/w"));
    assert_eq!(a.get_int("k"), Some(1));
    assert!(!a.contains_key("only_b"));
    assert_eq!(a.map["cat"].len(), 1);
    assert_eq!(b.map["cat"].len(), 2);
}

/// The debug form lists the typed values in key order.
#[test]
fn debug_lists_typed_values_in_order() {
    let mut reg = Registry::new();
    reg.set_bool("b", true);
    reg.set_int("a", 1);
    assert_eq!(format!("{reg:?}"), r#"{"a": Int(1), "b": Bool(true)}"#);
    assert_eq!(format!("{:?}", Registry::new()), "{}");
}

/// A sub-registry value carries a full registry of its own.
#[test]
fn sub_registry_value_clones_deeply() {
    let mut inner = Registry::new();
    inner.set_string("name", "inner");
    let v = RegistryValue::SubRegistry(inner);
    let RegistryValue::SubRegistry(copy) = v.clone() else { panic!("variant changed") };
    assert_eq!(copy.get_string("name"), Some("inner"));
    assert!(matches!(RegistryValue::Double(0.5), RegistryValue::Double(d) if d == 0.5));
}
