use super::*;

#[test]
fn convert_detects_base() {
    assert_eq!(convert_to_uint32("0x0a4d1926"), 0x0a4d1926);
    assert_eq!(convert_to_uint32("0xca88cc85;Am_Abandoned"), 0xca88cc85);
    assert_eq!(convert_to_uint32("1eced1cb"), 0x1eced1cb);
    assert_eq!(convert_to_uint32("1234"), 1234);
    assert_eq!(convert_to_uint32("12;x"), 12);
}

#[test]
fn hex_reads_at_most_8_digits() {
    assert_eq!(atouint32_hex("  0x1eced1cb"), 0x1eced1cb);
    assert_eq!(atouint32_hex("1eced1cbff"), 0x1eced1cb);
    assert_eq!(atouint32_hex("ea768228.hit"), 0xea768228);
    assert_eq!(atouint32_hex("zz"), 0);
}

#[test]
fn hit_fullpath_upper_joins_the_base_and_normalises() {
    // Joins the base path and name with '/', folds `/.` and `/..` segments, then uppercases the result.
    assert_eq!(hit_fullpath_upper("Sound/a.hit", "/App/"), "/APP/SOUND/A.HIT");
    assert_eq!(hit_fullpath_upper("Sound/a.hit", "/App"), "/APP/SOUND/A.HIT");
    assert_eq!(hit_fullpath_upper("x/../y/./b.hit", "/d/"), "/D/Y/B.HIT");
    // A name that is already absolute still gets the base (no drive on the Mac): '//' stays.
    assert_eq!(hit_fullpath_upper("/Data/c.hit", "/App/"), "/APP//DATA/C.HIT");
    // No base: the name alone.
    assert_eq!(hit_fullpath_upper("e.hit", ""), "E.HIT");
    // The empty name of a record-backed block: the base, trailing '/' kept.
    assert_eq!(hit_fullpath_upper("", "/App/"), "/APP/");
}

#[test]
fn hit_fullpath_upper_keeps_the_name_when_fullpath_fails() {
    // A result of 260 bytes or more is refused (dest size 260).
    let long = "n".repeat(300);
    assert_eq!(hit_fullpath_upper(&long, "/b/"), long.to_ascii_uppercase());
    // ".." above the root.
    assert_eq!(hit_fullpath_upper("../../x", "/"), "../../X");
}

#[test]
fn adir_and_ddir_read_the_file_system_service() {
    crate::com::reset_thread_registries();
    assert_eq!(adir(), "");
    assert_eq!(ddir(), "");
    crate::com::add_service::<String>(crate::ids::SERVICE_FILESYSTEM, "/data/".to_string());
    crate::com::add_service(crate::ids::SERVICE_FILESYSTEM, AppDirectory("/app/".to_string()));
    assert_eq!(adir(), "/app/");
    assert_eq!(ddir(), "/data/");
    crate::com::reset_thread_registries();
}
