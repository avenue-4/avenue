use super::*;

/// Path separators are made the platform's: on the Mac and Linux a backslash (`92`) is replaced with `47` (forward slash), as the Mac game does; on Windows, where both separate folders, the path is copied unchanged. Only the first `len(src)` bytes of the destination are written.
#[test]
fn adjust_path_separators() {
    let src = EngineString::from_str("a\\b\\c");
    let mut dst = EngineString::from_str("xxxxxYZ");
    adjust_path_separators_for_platform(&src, &mut dst);
    assert_eq!(dst.as_str(), if cfg!(windows) { "a\\b\\cYZ" } else { "a/b/cYZ" });
    let mut same = EngineString::from_str("12");
    adjust_path_separators_for_platform(&EngineString::from_str(""), &mut same);
    assert_eq!(same.as_str(), "12");
}

/// Covers the group filter applied when registering the DB segment callback.
#[test]
fn group_filter_branches() {
    assert!(!db_segment_group_skipped(0, false, false));
    assert!(db_segment_group_skipped(1, false, true));
    assert!(!db_segment_group_skipped(1, true, true));
    assert!(db_segment_group_skipped(2, true, false));
    assert!(!db_segment_group_skipped(2, false, false));
    assert!(db_segment_group_skipped(4, true, false));
    assert!(!db_segment_group_skipped(4, false, true));
    assert!(db_segment_group_skipped(8, false, true));
    assert!(!db_segment_group_skipped(8, false, false));
    // END_GROUP's mask `-2 << i | 0xfffffffe >> (32 - i)` is ~(1 << i).
    for i in 0..4u32 {
        assert_eq!(((-2i32).cast_unsigned()).rotate_left(i), !(1u32 << i));
    }
}

/// The tags and message types are fixed literal values: `5928812224298042690 + 5264719` and `6147222482878484037 + 80`.
#[test]
fn literals_from_decomp() {
    let begin = [&5928812224298042690u64.to_le_bytes()[..], &5264719u32.to_le_bytes()[..3]].concat();
    assert_eq!(begin, DB_SEGMENT_BEGIN_TAG.as_bytes());
    let end = [&6147222482878484037u64.to_le_bytes()[..], &[80u8][..]].concat();
    assert_eq!(end, DB_SEGMENT_END_TAG.as_bytes());
    assert_eq!(
        [
            MSG_LOAD_CITY_BEGIN,
            MSG_LOAD_CITY_READ,
            MSG_LOAD_CITY_END,
            MSG_SAVE_CITY_BEGIN,
            MSG_SAVE_CITY_WRITTEN,
            MSG_SAVE_CITY_END,
            MSG_SAVE_CITY_OPENED
        ],
        [650523456, 650523457, 650523458, 650523459, 650523460, 650523461, 650523462]
    );
    assert_eq!([MSG_CITY_PRE_SHUTDOWN, MSG_CITY_POST_SHUTDOWN], [651370178, 651370179]);
    assert_eq!(APP_RECORD_KEY, (1239248716, 1239248718, 1));
    assert_eq!(MODULE_VERSION_RECORD_KEY, (192759264, 192759265, 192759266));
    assert_eq!(
        APP_LOAD_SAVE_VERSION_KEY,
        (
            (-364907275i32).cast_unsigned(),
            ((-1567264735252974347i64).cast_unsigned() >> 32) as u32,
            (-364907275i32).cast_unsigned()
        )
    );
}

/// `GetModuleVersion(unsigned)` unconditionally returns `0xffffffff`.
#[test]
fn module_version_is_all_ones() {
    assert_eq!([0, 1, 2, 3].map(pending_module_version), [0xffff_ffff; 4]);
}
