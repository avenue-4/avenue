use super::*;

/// Returns the decimal separator for a language id: `,` for ids 3..=11, 13, 14, 16 and 35;
/// `.` for 1, 2, 12, 15 and 17..=20; and `.` with a false return for every other id (0, 21..=34, 36 and above, and out-of-range values). The output always ends up one char long.
#[test]
fn decimal_separator_by_language() {
    let mut cases: Vec<(u32, bool, u8)> = vec![(0, false, b'.')];
    for l in [1, 2, 12, 15, 17, 18, 19, 20] {
        cases.push((l, true, b'.'));
    }
    for l in (3..=11).chain([13, 14, 16, 35]) {
        cases.push((l, true, b','));
    }
    for l in (21..=34).chain(36..=40).chain([63, 64, 0x7fff_ffff, 0xffff_ffff]) {
        cases.push((l, false, b'.'));
    }
    for (l, ret, sep) in cases {
        let mut out = crate::EngineString::from_str("junk");
        let r = LanguageUtility { language: l }.get_decimal_separator(&mut out);
        assert_eq!((r, out.as_str().as_bytes()), (ret, &[sep][..]), "language {l}");
    }
}

#[test]
fn test_language_from_id() {
    assert_eq!(Language::from_id(1), Some(Language::English));
    assert_eq!(Language::from_id(44), Some(Language::Vietnamese));
    assert_eq!(Language::from_id(0), None);
    assert_eq!(Language::from_id(45), None);
}

#[test]
fn test_language_english_names() {
    assert_eq!(Language::English.english_name(), "English");
    assert_eq!(Language::French.english_name(), "French");
    assert_eq!(Language::BrazilianPortuguese.english_name(), "Brazilian Portuguese");
    assert_eq!(Language::Vietnamese.english_name(), "Vietnamese");
}

#[test]
fn test_language_local_names() {
    assert_eq!(Language::French.local_name(), "Fran\u{00e7}ais");
    assert_eq!(Language::German.local_name(), "Deutsch");
    assert_eq!(Language::Spanish.local_name(), "Espa\u{00f1}ol");
    assert_eq!(Language::Japanese.local_name(), "Untranslated");
}

#[test]
fn test_language_directory_names() {
    assert_eq!(Language::English.directory_name(), "English");
    assert_eq!(Language::UKEnglish.directory_name(), "UKEnglsh");
    assert_eq!(Language::Norwegian.directory_name(), "Norwgian");
    assert_eq!(Language::SimplifiedChinese.directory_name(), "SChinese");
    assert_eq!(Language::Vietnamese.directory_name(), "Vietnmse");
}

#[test]
fn test_language_iso639() {
    assert_eq!(Language::English.iso639_code(), "en");
    assert_eq!(Language::French.iso639_code(), "fr");
    assert_eq!(Language::SwissFrench.iso639_code(), "fr");
    assert_eq!(Language::Japanese.iso639_code(), "ja");
}

#[test]
fn test_manager_default_language() {
    let mgr = LanguageManager::new();
    assert_eq!(mgr.get_current_language(), 1);
}

/// Switching to a language with no runtime-library name (the ISO 639 default case) succeeds but returns false; one with a name returns true.
/// Switching to the current language returns true immediately. A refused switch returns false and keeps the current language.
#[test]
fn test_set_current_language_runtime_name() {
    let mut mgr = LanguageManager::new();
    assert!(mgr.set_current_language(0));
    assert_eq!(mgr.get_current_language(), 1);
    assert!(!mgr.set_current_language(45));
    assert_eq!(mgr.get_current_language(), 45);
    assert!(mgr.set_current_language(45));
    assert!(mgr.set_current_language(4));
    assert_eq!(mgr.get_current_language(), 4);
    mgr.add_available_language(4);
    assert!(!mgr.set_current_language(6));
    assert_eq!(mgr.get_current_language(), 4);
}

/// Raw-id switch: an id of 0 means the current language.
#[test]
fn test_iso639_from_language_id_switch() {
    let mut mgr = LanguageManager::new();
    assert_eq!(mgr.get_iso639_language_code_from_language_id(0), Some("en"));
    assert_eq!(mgr.get_iso639_language_code_from_language_id(2), Some("uk"));
    assert_eq!(mgr.get_iso639_language_code_from_language_id(12), Some("iw"));
    assert_eq!(mgr.get_iso639_language_code_from_language_id(33), Some("al"));
    assert_eq!(mgr.get_iso639_language_code_from_language_id(42), Some("sp"));
    assert_eq!(mgr.get_iso639_language_code_from_language_id(45), None);
    assert!(mgr.set_current_language(3));
    assert_eq!(mgr.get_language_runtime_library_name(0), Some("fr"));
    assert_eq!(mgr.get_language_runtime_library_name(15), Some("ja"));
}

#[test]
fn test_manager_set_language() {
    let mut mgr = LanguageManager::new();
    assert!(mgr.set_current_language(3));
    assert_eq!(mgr.get_current_language(), 3);
}

#[test]
fn test_manager_available_languages() {
    let mut mgr = LanguageManager::new();
    assert!(mgr.can_switch_to_language(1));
    assert!(mgr.can_switch_to_language(44));

    mgr.add_available_language(1);
    mgr.add_available_language(3);
    mgr.add_available_language(4);

    assert!(mgr.can_switch_to_language(1));
    assert!(!mgr.can_switch_to_language(2));
    assert!(mgr.can_switch_to_language(3));

    assert!(!mgr.set_current_language(2));
    assert!(mgr.set_current_language(3));
}

#[test]
fn test_manager_get_next_available() {
    let mut mgr = LanguageManager::new();
    mgr.add_available_language(1);
    mgr.add_available_language(5);
    mgr.add_available_language(10);

    let mut id = 0;
    assert!(mgr.get_next_available_language(&mut id));
    assert_eq!(id, 1);
    assert!(mgr.get_next_available_language(&mut id));
    assert_eq!(id, 5);
    assert!(mgr.get_next_available_language(&mut id));
    assert_eq!(id, 10);
    assert!(!mgr.get_next_available_language(&mut id));
}

#[test]
fn test_manager_lookup_by_name() {
    let mgr = LanguageManager::new();
    assert_eq!(mgr.get_language_id_from_english_name("French"), Some(3));
    assert_eq!(mgr.get_language_id_from_english_name("french"), Some(3));
    assert_eq!(mgr.get_language_id_from_english_name("Klingon"), None);
    assert_eq!(mgr.get_language_id_from_local_name("Deutsch"), Some(4));
}

#[test]
fn test_manager_english_name_with_current() {
    let mut mgr = LanguageManager::new();
    mgr.set_current_language(6);
    assert_eq!(mgr.get_language_english_name(0), Some("Spanish"));
    assert_eq!(mgr.get_language_english_name(3), Some("French"));
}

#[test]
fn test_constants() {
    assert_eq!(LANGUAGE_MANAGER_IID, 5552085);
    assert_eq!(LANGUAGE_SERVICE_ID, 1142837360);
    assert_eq!(LANGUAGE_SERVICE_PRIORITY, -3000000);
}

#[test]
fn test_system_to_language_table() {
    assert_eq!(SYSTEM_TO_LANGUAGE.len(), 56);
    assert_eq!(SYSTEM_TO_LANGUAGE[6], 1); // maps to English
}

#[test]
fn test_remove_available() {
    let mut mgr = LanguageManager::new();
    mgr.add_available_language(1);
    mgr.add_available_language(3);
    assert!(mgr.remove_available_language(3));
    assert!(!mgr.can_switch_to_language(3));
    assert!(!mgr.remove_available_language(99));
}

#[test]
fn test_zero_language_defaults_to_one() {
    let mut mgr = LanguageManager::new();
    mgr.set_current_language(5);
    assert!(mgr.set_current_language(0));
    assert_eq!(mgr.get_current_language(), 1);
}

/// Covers `MakeFormattedMoneyString`: the prefix and suffix, the `%%` escape, the separators and the template's "1", the sign via `MakeMoneyString(-1)`, and the false-return paths.
#[test]
fn formatted_money_string() {
    let mut money = |v: i64| Some(make_money_string(1, false, v, None));
    let mut out = b"junk".to_vec();
    assert!(make_formatted_money_string(1234567.5, &mut out, b"Cost: %.1f/mo", b",", &mut money));
    let t = make_money_string(1, false, 1, None);
    let i = t.iter().position(|&b| b == b'1').unwrap();
    let mut want = b"Cost: ".to_vec();
    want.extend_from_slice(&t[..i]);
    want.extend_from_slice(b"1,234,567.5");
    want.extend_from_slice(&t[i + 1..]);
    want.extend_from_slice(b"/mo");
    assert_eq!(out, want);
    // negative: the template of -1, |x| in it; "%%" collapsed except at index 0
    let mut out = Vec::new();
    assert!(make_formatted_money_string(-12.0, &mut out, b"%%a%%b %.0f c%%", b"", &mut money));
    let t = make_money_string(1, false, -1, None);
    let i = t.iter().position(|&b| b == b'1').unwrap();
    let mut want = b"%%a%b ".to_vec();
    want.extend_from_slice(&t[..i]);
    want.extend_from_slice(b"12");
    want.extend_from_slice(&t[i + 1..]);
    want.extend_from_slice(b" c%");
    assert_eq!(out, want);
    // width padding: no separator left of a space
    let mut out = Vec::new();
    assert!(make_formatted_money_string(1234.0, &mut out, b"%8.0f", b",", &mut |_| Some(b"1".to_vec())));
    assert_eq!(out, b"    1,234");
    // false paths: no '%', a non-float conversion, "%lf", a failing template; out erased
    let mut out = b"x".to_vec();
    assert!(!make_formatted_money_string(1.0, &mut out, b"none", b",", &mut money));
    assert_eq!(out, [] as [u8; 0]);
    assert!(!make_formatted_money_string(1.0, &mut out, b"%d", b",", &mut money));
    assert!(!make_formatted_money_string(1.0, &mut out, b"%lf", b",", &mut money));
    assert!(!make_formatted_money_string(1.0, &mut out, b"%%%f", b",", &mut |_| None));
    assert_eq!(out, [] as [u8; 0]);
}

/// Every id in 1..=44 maps to a language whose `id` is that id; ids outside the range map to none.
#[test]
fn language_ids_round_trip() {
    for id in MIN_LANGUAGE_ID..=MAX_LANGUAGE_ID {
        let lang = Language::from_id(id).unwrap_or_else(|| panic!("id {id}"));
        assert_eq!(lang.id(), id);
    }
    for id in [0, 45, 100, u32::MAX] {
        assert_eq!(Language::from_id(id), None);
    }
}

/// Directory names fit the 8-character folder limit and are plain ASCII; the long English names
/// are abbreviated, the others reuse the English name.
#[test]
fn directory_names_fit_eight_ascii_chars() {
    for id in MIN_LANGUAGE_ID..=MAX_LANGUAGE_ID {
        let d = Language::from_id(id).unwrap().directory_name();
        assert!(!d.is_empty() && d.len() <= 8 && d.is_ascii(), "{id}: {d}");
    }
    assert_eq!(Language::BrazilianPortuguese.directory_name(), "Portgese");
    assert_eq!(Language::Portuguese.directory_name(), "Portuges");
    assert_eq!(Language::Hungarian.directory_name(), "Hngarian");
    assert_eq!(Language::Japanese.directory_name(), Language::Japanese.english_name());
    assert_eq!(Language::Ukrainian.directory_name(), "Ukranian");
}

/// The English name of Ukrainian keeps the original's spelling, and lookups by name use it.
#[test]
fn ukrainian_english_name_keeps_original_spelling() {
    assert_eq!(Language::Ukrainian.english_name(), "Ukranian");
    let mgr = LanguageManager::new();
    assert_eq!(mgr.get_language_id_from_english_name("Ukranian"), Some(25));
    assert_eq!(mgr.get_language_id_from_english_name("Ukrainian"), None);
}

/// The manager's ISO 639 table uses the older codes the original ships for five languages; for
/// every other id it agrees with the language's own code.
#[test]
fn manager_iso_codes_differ_from_enum_only_where_documented() {
    let mgr = LanguageManager::new();
    let mut differ = Vec::new();
    for id in MIN_LANGUAGE_ID..=MAX_LANGUAGE_ID {
        let ours = Language::from_id(id).unwrap().iso639_code();
        let manager = mgr.get_iso639_language_code_from_language_id(id).unwrap();
        if ours != manager {
            differ.push((id, ours, manager));
        }
    }
    assert_eq!(differ, [(2, "en", "uk"), (12, "he", "iw"), (33, "sq", "al"), (39, "de", "gr"), (42, "es", "sp")]);
}

/// Local names: the English variants share "English", the Portuguese variants share "Portugues",
/// and the languages without a translation say "Untranslated".
#[test]
fn local_name_groups() {
    assert_eq!(Language::UKEnglish.local_name(), "English");
    assert_eq!(Language::BrazilianPortuguese.local_name(), "Portugues");
    assert_eq!(Language::Swedish.local_name(), "Svensk");
    assert_eq!(Language::Finnish.local_name(), "Suomi");
    assert_eq!(Language::Norwegian.local_name(), "Untranslated");
    assert_eq!(Language::Vietnamese.local_name(), "Untranslated");
}

/// Local-name lookup ignores ASCII case only and returns the first language with that name.
#[test]
fn local_name_lookup_first_match_and_case() {
    let mgr = LanguageManager::new();
    assert_eq!(mgr.get_language_id_from_local_name("english"), Some(1));
    assert_eq!(mgr.get_language_id_from_local_name("PORTUGUES"), Some(14));
    assert_eq!(mgr.get_language_id_from_local_name("Untranslated"), Some(10));
    assert_eq!(mgr.get_language_id_from_local_name("FRAN\u{00e7}AIS"), Some(3));
    assert_eq!(mgr.get_language_id_from_local_name("FRAN\u{00c7}AIS"), None);
    assert_eq!(mgr.get_language_id_from_local_name(""), None);
}

/// English-name lookup drops spaces anywhere in the asked name.
#[test]
fn english_name_lookup_drops_all_spaces() {
    let mgr = LanguageManager::new();
    assert_eq!(mgr.get_language_id_from_english_name("  French "), Some(3));
    assert_eq!(mgr.get_language_id_from_english_name("brazilian portuguese"), Some(35));
    assert_eq!(mgr.get_language_id_from_english_name("Mexican  Spanish"), Some(42));
    assert_eq!(mgr.get_language_id_from_english_name("   "), None);
}

/// Name getters treat 0 as the current language and answer none for an unknown id.
#[test]
fn name_getters_current_and_unknown() {
    let mut mgr = LanguageManager::new();
    assert!(mgr.set_current_language(4));
    assert_eq!(mgr.get_language_local_name(0), Some("Deutsch"));
    assert_eq!(mgr.get_language_directory_name(0), Some("German"));
    assert_eq!(mgr.get_language_directory_name(2), Some("UKEnglsh"));
    assert_eq!(mgr.get_language_english_name(45), None);
    assert_eq!(mgr.get_language_local_name(45), None);
    assert_eq!(mgr.get_language_directory_name(45), None);
    assert_eq!(mgr.get_language_runtime_library_name(45), None);
}

/// The country starts at 54, any non-zero id is stored, and 0 resets it to 54; the system
/// language is always 1.
#[test]
fn current_country_and_system_language() {
    let mut mgr = LanguageManager::default();
    assert_eq!(mgr.get_current_country(), 54);
    assert!(mgr.set_current_country(7));
    assert_eq!(mgr.get_current_country(), 7);
    assert!(mgr.set_current_country(0));
    assert_eq!(mgr.get_current_country(), 54);
    assert!(mgr.set_current_country(u32::MAX));
    assert_eq!(mgr.get_current_country(), u32::MAX);
    assert_eq!(mgr.get_current_system_language(), 1);
}

/// With no explicit list every language is available; ids outside 1..=44 are never added, and
/// the list comes back sorted without duplicates.
#[test]
fn available_language_list() {
    let mut mgr = LanguageManager::new();
    assert_eq!(mgr.available_language_count(), 44);
    assert_eq!(mgr.get_available_languages(), (1..=44).collect::<Vec<u32>>());
    mgr.add_available_language(0);
    mgr.add_available_language(45);
    assert_eq!(mgr.available_language_count(), 44);
    for id in [9, 3, 44, 3, 1] {
        mgr.add_available_language(id);
    }
    assert_eq!(mgr.available_language_count(), 4);
    assert_eq!(mgr.get_available_languages(), [1, 3, 9, 44]);
    assert!(!mgr.can_switch_to_language(0));
    assert!(mgr.remove_available_language(1));
    assert!(mgr.remove_available_language(3));
    assert!(mgr.remove_available_language(9));
    assert!(mgr.remove_available_language(44));
    // An emptied list means "everything" again.
    assert_eq!(mgr.available_language_count(), 44);
    assert!(mgr.can_switch_to_language(17));
}

/// With every language available, stepping walks one id at a time and stops past 44, leaving the
/// counter at 45.
#[test]
fn next_available_language_without_list() {
    let mgr = LanguageManager::new();
    let mut id = 43;
    assert!(mgr.get_next_available_language(&mut id));
    assert_eq!(id, 44);
    assert!(!mgr.get_next_available_language(&mut id));
    assert_eq!(id, 45);
    let mut id = 0;
    assert!(mgr.get_next_available_language(&mut id));
    assert_eq!(id, 1);
}

/// Every language the system table maps to is a valid language id (0 means "no mapping"), and
/// the reverse table has one entry per language from 2 to 44.
#[test]
fn system_language_tables_are_in_range() {
    for (i, &l) in SYSTEM_TO_LANGUAGE.iter().enumerate() {
        assert!(l == 0 || Language::from_id(l).is_some(), "entry {i}: {l}");
    }
    assert_eq!(LANGUAGE_TO_SYSTEM.len(), 43);
    assert!(LANGUAGE_TO_SYSTEM.iter().all(|&s| (s as usize) < SYSTEM_TO_LANGUAGE.len()));
}

/// The utility's space is the UTF-8 non-breaking space, and Latin-1 bytes that are not valid
/// UTF-8 become replacement characters when they reach a string.
#[test]
fn utility_space_and_rz_from_bytes() {
    assert_eq!(UTILITY_SPACE, "\u{a0}".as_bytes());
    assert_eq!(from_bytes(b"mars").as_str(), "mars");
    assert_eq!(from_bytes(b"F\xe9vrier").as_str(), "F\u{fffd}vrier");
    assert_eq!(from_bytes(UTILITY_SPACE).as_str(), "\u{a0}");
}

/// 24-hour layouts: ':' for languages 2, 3, 4, 10, 16 and 29; '.' for 8, 9, 36, 39 and 40; an
/// unpadded hour with '.' for 5 and 28; an unpadded hour with ':' for the rest. A negative second
/// drops the seconds, a negative minute as well prints ":00".
#[test]
fn time_string_layouts() {
    let t = |lang: u32, h: i32, m: i32, s: i32| {
        let mut out = crate::EngineString::from_str("old");
        assert!(make_time_string(lang, h, m, s, &mut out));
        out.as_str().to_string()
    };
    assert_eq!(t(3, 7, 5, 3), "07:05:03");
    assert_eq!(t(3, 7, 5, -1), "07:05");
    assert_eq!(t(3, 7, -1, -1), "07:00");
    assert_eq!(t(8, 7, 5, 3), "07.05.03");
    assert_eq!(t(8, 7, 5, -1), "07.05");
    assert_eq!(t(8, 7, -1, -1), "07:00");
    assert_eq!(t(5, 7, 5, 3), "7.05.03");
    assert_eq!(t(5, 7, 5, -1), "7.05");
    assert_eq!(t(5, 7, -1, -1), "7:00");
    assert_eq!(t(15, 7, 5, 3), "7:05:03");
    assert_eq!(t(15, 7, 5, -1), "7:05");
    assert_eq!(t(15, 7, -1, -1), "7:00");
    assert_eq!(t(40, 23, 59, 59), "23.59.59");
}

/// Languages 1 and 42 use a 12-hour clock with "am"/"pm": midnight is 12 am, noon is 12 pm.
#[test]
fn time_string_twelve_hour_clock() {
    let t = |lang: u32, h: i32, m: i32, s: i32| {
        let mut out = crate::EngineString::from_str("");
        assert!(make_time_string(lang, h, m, s, &mut out));
        out.as_str().to_string()
    };
    assert_eq!(t(1, 13, 5, 9), "1:05:09 pm");
    assert_eq!(t(1, 0, 30, -1), "12:30 am");
    assert_eq!(t(1, 12, -1, -1), "12 pm");
    assert_eq!(t(1, 11, 59, 0), "11:59:00 am");
    assert_eq!(t(42, 23, 0, -1), "11:00 pm");
}

/// Out-of-range parts wrap (hour modulo 24, minute and second modulo 60); negative parts are
/// printed as unsigned numbers, which is how the original's "%u" prints them.
#[test]
fn time_string_wrapping_and_negative_parts() {
    let t = |lang: u32, h: i32, m: i32, s: i32| {
        let mut out = crate::EngineString::from_str("");
        assert!(make_time_string(lang, h, m, s, &mut out));
        out.as_str().to_string()
    };
    assert_eq!(t(1, 25, 61, 125), "1:01:05 am");
    assert_eq!(t(1, 48, 0, 0), "12:00:00 am");
    assert_eq!(t(3, 24, 60, 60), "00:00:00");
    assert_eq!(t(3, -1, 0, 0), "4294967295:00:00");
    assert_eq!(t(3, 7, -1, 5), "07:4294967295:05");
}

/// Month names come from the per-language table: exact bytes, Latin-1 included.
#[test]
fn month_names_from_table() {
    let name = |lang: u32, month: u8, abbr: bool| {
        let mut out = Vec::new();
        let ok = if abbr { get_abbr_month_name(lang, month, &mut out) } else { get_month_name(lang, month, &mut out) };
        (ok, out)
    };
    assert_eq!(name(1, 1, false), (true, b"January".to_vec()));
    assert_eq!(name(1, 12, true), (true, b"Dec".to_vec()));
    assert_eq!(name(3, 2, false), (true, b"F\xe9vrier".to_vec()));
    assert_eq!(name(3, 8, true), (true, b"Ao\xfbt".to_vec()));
    assert_eq!(name(4, 3, true), (true, b"M\xe4r".to_vec()));
    assert_eq!(name(35, 3, false), (true, b"Mar\xe7o".to_vec()));
    assert_eq!(name(15, 2, true), (true, b"2 \xe6\x9c\x88".to_vec()));
}

/// A missing name leaves the output as it was: an empty output becomes "Untranslated" and false,
/// a non-empty one is kept and reported as true. Unknown languages and months behave the same.
#[test]
fn month_names_missing_entries() {
    let name = |lang: u32, month: u8, start: &[u8]| {
        let mut out = start.to_vec();
        let ok = get_month_name(lang, month, &mut out);
        (ok, out)
    };
    // Language 15 has no full February name.
    assert_eq!(name(15, 2, b""), (false, b"Untranslated".to_vec()));
    assert_eq!(name(15, 2, b"keep"), (true, b"keep".to_vec()));
    assert_eq!(name(10, 1, b""), (false, b"Untranslated".to_vec()));
    assert_eq!(name(21, 6, b""), (false, b"Untranslated".to_vec()));
    assert_eq!(name(0, 1, b""), (false, b"Untranslated".to_vec()));
    assert_eq!(name(36, 1, b""), (false, b"Untranslated".to_vec()));
    assert_eq!(name(1, 0, b""), (false, b"Untranslated".to_vec()));
    assert_eq!(name(1, 13, b""), (false, b"Untranslated".to_vec()));
    let mut out = Vec::new();
    assert!(!get_abbr_month_name(10, 1, &mut out));
    assert_eq!(out, b"Untranslated");
}

/// Without the per-language flag the symbol is always "$"; with it, the language table applies,
/// and a language with no entry gets the untranslated tail.
#[test]
fn currency_symbols() {
    let sym = |lang: u32, f14: bool, start: &[u8]| {
        let mut out = start.to_vec();
        let ok = get_currency_symbol(lang, f14, &mut out);
        (ok, out)
    };
    for lang in [0, 1, 3, 21, 99] {
        assert_eq!(sym(lang, false, b"x"), (true, b"$".to_vec()), "{lang}");
    }
    assert_eq!(sym(1, true, b""), (true, b"$".to_vec()));
    assert_eq!(sym(2, true, b""), (true, b"\xc2\xa3".to_vec()));
    assert_eq!(sym(3, true, b""), (true, b"\xe2,\x82,\xac".to_vec()));
    assert_eq!(sym(38, true, b""), (true, b"\xe2,\x82,\xac".to_vec()));
    assert_eq!(sym(9, true, b""), (true, b"kr".to_vec()));
    assert_eq!(sym(15, true, b""), (true, b"\xc2\xa5".to_vec()));
    assert_eq!(sym(35, true, b""), (true, b"Esc.".to_vec()));
    assert_eq!(sym(21, true, b""), (false, b"Untranslated".to_vec()));
    assert_eq!(sym(21, true, b"kept"), (true, b"kept".to_vec()));
}

/// The symbol goes first for languages 1, 2, 5, 7, 8, 10, 12, 15, 17..=20, 34 and 35; a space
/// separates it for 3..=9, 11, 13, 14, 16 and 21..=35. Outside 1..=35 the symbol follows, with a
/// space.
#[test]
fn currency_placement_masks() {
    let precede: Vec<u32> = (0..=40).filter(|&l| does_currency_symbol_precede_amount(l)).collect();
    assert_eq!(precede, [1, 2, 5, 7, 8, 10, 12, 15, 17, 18, 19, 20, 34, 35]);
    let no_space: Vec<u32> = (0..=40).filter(|&l| !is_space_between_currency_symbol_and_amount(l)).collect();
    assert_eq!(no_space, [1, 2, 10, 12, 15, 17, 18, 19, 20]);
    assert!(!does_currency_symbol_precede_amount(u32::MAX));
    assert!(is_space_between_currency_symbol_and_amount(u32::MAX));
}

/// Thousands separators: "." for 3..=9, 13, 14 and 35; "," for 1, 2, 12, 15 and 17..=20; the
/// non-breaking space for 10, 11 and 16 (all true); "," and false for every other language.
#[test]
fn thousand_separators() {
    let sep = |lang: u32| {
        let mut out = b"junk".to_vec();
        let ok = get_thousand_separator(lang, &mut out);
        (ok, out)
    };
    for l in (3..=9).chain([13, 14, 35]) {
        assert_eq!(sep(l), (true, b".".to_vec()), "{l}");
    }
    for l in [1, 2, 12, 15, 17, 18, 19, 20] {
        assert_eq!(sep(l), (true, b",".to_vec()), "{l}");
    }
    for l in [10, 11, 16] {
        assert_eq!(sep(l), (true, UTILITY_SPACE.to_vec()), "{l}");
    }
    for l in (21..=34).chain([0, 36, 63, 64, u32::MAX]) {
        assert_eq!(sep(l), (false, b",".to_vec()), "{l}");
    }
}

/// Digits are grouped by three from the right with the language's separator.
#[test]
fn number_string_grouping() {
    assert_eq!(make_number_string(1, 0), b"0");
    assert_eq!(make_number_string(1, 999), b"999");
    assert_eq!(make_number_string(1, 1000), b"1,000");
    assert_eq!(make_number_string(1, 1234567), b"1,234,567");
    assert_eq!(make_number_string(1, 999999), b"999,999");
    assert_eq!(make_number_string(3, 1234567), b"1.234.567");
    assert_eq!(make_number_string(10, 1234), b"1\xc2\xa0234");
    assert_eq!(make_number_string(0, 12345), b"12,345");
}

/// A negative number gets a leading '-' for the languages of the sign mask, a trailing '-' for
/// language 11, and an empty result for every other language (the original never assigns it).
#[test]
fn number_string_negative_sign_placement() {
    assert_eq!(make_number_string(1, -1234), b"-1,234");
    assert_eq!(make_number_string(3, -5), b"-5");
    assert_eq!(make_number_string(11, -1234), b"1\xc2\xa0234-");
    for l in [0, 14, 21, 35, 44] {
        assert_eq!(make_number_string(l, -5), b"", "{l}");
    }
    assert_eq!(make_number_string(21, 5), b"5");
}

/// Money strings: symbol before or after the grouped digits, with the non-breaking space when the
/// language wants one; a given symbol replaces the language's.
#[test]
fn money_string_positive() {
    assert_eq!(make_money_string(1, false, 1234, None), b"$1,234");
    assert_eq!(make_money_string(3, false, 1234, None), b"1.234\xc2\xa0$");
    assert_eq!(make_money_string(3, true, 1234, None), b"1.234\xc2\xa0\xe2,\x82,\xac");
    assert_eq!(make_money_string(2, true, 7, None), b"\xc2\xa37");
    assert_eq!(make_money_string(1, false, 5, Some(b"EUR")), b"EUR5");
    assert_eq!(make_money_string(8, false, 1234, None), b"$\xc2\xa01.234");
    // No symbol in the table: the untranslated text stands in for it.
    assert_eq!(make_money_string(21, true, 5, None), b"5\xc2\xa0Untranslated");
}

/// Negative money: languages 8 and 12 put symbol, space, '-', digits; language 10 symbol, '-',
/// digits; everyone else puts '-' before the whole text.
#[test]
fn money_string_negative() {
    assert_eq!(make_money_string(1, false, -1234, None), b"-$1,234");
    assert_eq!(make_money_string(3, false, -1234, None), b"-1.234\xc2\xa0$");
    assert_eq!(make_money_string(8, false, -1234, None), b"$\xc2\xa0-1.234");
    assert_eq!(make_money_string(12, false, -1234, None), b"$\xc2\xa0-1,234");
    assert_eq!(make_money_string(10, false, -1234, None), b"$-1\xc2\xa0234");
    assert_eq!(make_money_string(10, false, -1, Some(b"kr")), b"kr-1");
}

/// Date formats 0..=5 for the US-style languages: numeric, month/year, full name, full name and
/// year, abbreviation with day, abbreviation and year. Formats above 5 (including negative ones,
/// taken as unsigned) give none.
#[test]
fn date_string_us_formats() {
    let d = |f: i32| make_date_string(1, 3, 14, 2003, f);
    assert_eq!(d(0).unwrap(), b"3/14/2003");
    assert_eq!(d(1).unwrap(), b"3/2003");
    assert_eq!(d(2).unwrap(), b"March 14, 2003");
    assert_eq!(d(3).unwrap(), b"March 2003");
    assert_eq!(d(4).unwrap(), b"Mar. 14, 2003");
    assert_eq!(d(5).unwrap(), b"Mar. 2003");
    assert_eq!(d(6), None);
    assert_eq!(d(-1), None);
}

/// The year is zero-padded to two, three, four or five digits depending on its size.
#[test]
fn date_string_year_padding() {
    let y = |year: u32| make_date_string(1, 1, 2, year, 1).unwrap();
    assert_eq!(y(5), b"1/05");
    assert_eq!(y(99), b"1/99");
    assert_eq!(y(100), b"1/100");
    assert_eq!(y(999), b"1/999");
    assert_eq!(y(1000), b"1/1000");
    assert_eq!(y(10000), b"1/10000");
    assert_eq!(y(123456), b"1/123456");
}

/// European languages put the day first, with '/', '.' or '-' by language, and the month name
/// after the day.
#[test]
fn date_string_day_first_languages() {
    assert_eq!(make_date_string(3, 3, 14, 2003, 0).unwrap(), b"14/3/2003");
    assert_eq!(make_date_string(4, 3, 14, 2003, 0).unwrap(), b"14.3.2003");
    assert_eq!(make_date_string(7, 3, 14, 2003, 0).unwrap(), b"14-3-2003");
    assert_eq!(make_date_string(3, 3, 14, 2003, 1).unwrap(), b"3/2003");
    assert_eq!(make_date_string(3, 3, 14, 2003, 2).unwrap(), b"14 mars, 2003");
    assert_eq!(make_date_string(3, 2, 1, 2003, 4).unwrap(), b"1 F\xe9v., 2003");
    assert_eq!(make_date_string(3, 2, 1, 2003, 5).unwrap(), b"F\xe9v. 2003");
    // Language 10 has no month names: the untranslated text stands in for them.
    assert_eq!(make_date_string(10, 3, 14, 2003, 2).unwrap(), b"14 Untranslated, 2003");
}

/// Japanese (15) and the Chinese/Korean group (17, 18, 20) put the year first.
#[test]
fn date_string_year_first_languages() {
    assert_eq!(make_date_string(15, 3, 14, 2003, 0).unwrap(), b"2003/3/14");
    assert_eq!(make_date_string(15, 3, 14, 2003, 1).unwrap(), b"2003/3");
    assert_eq!(make_date_string(15, 2, 14, 2003, 2).unwrap(), b"2003.Untranslated.14");
    assert_eq!(make_date_string(15, 2, 14, 2003, 4).unwrap(), b"2003.2 \xe6\x9c\x88.14");
    assert_eq!(make_date_string(17, 3, 14, 2003, 0).unwrap(), b"2003-3-14");
    assert_eq!(make_date_string(20, 3, 14, 2003, 1).unwrap(), b"2003-3");
    assert_eq!(make_date_string(18, 3, 14, 2003, 5).unwrap(), b"2003 3\xe6\x9c\x88");
}

/// `rz_find`: none past the end, an empty needle at the start position, otherwise the first match
/// at or after it.
#[test]
fn find_positions() {
    assert_eq!(find(b"abc", b"", 3), Some(3));
    assert_eq!(find(b"abc", b"", 4), None);
    assert_eq!(find(b"abc", b"x", 4), None);
    assert_eq!(find(b"abcabc", b"bc", 0), Some(1));
    assert_eq!(find(b"abcabc", b"bc", 2), Some(4));
    assert_eq!(find(b"abc", b"abcd", 0), None);
}

/// "%%" pairs collapse to "%", except one at index 0, which the search skips.
#[test]
fn collapse_percent_pairs_skips_index_zero() {
    let c = |s: &[u8]| {
        let mut v = s.to_vec();
        collapse_percent_pairs(&mut v);
        v
    };
    assert_eq!(c(b"a%%%%"), b"a%%");
    assert_eq!(c(b"%%x%%"), b"%%x%");
    assert_eq!(c(b"no pairs"), b"no pairs");
    assert_eq!(c(b""), b"");
}

/// A template without a "1" keeps no number; a bare "%" is not a format; a later string
/// conversion before the float one fails.
#[test]
fn formatted_money_string_edges() {
    let mut out = Vec::new();
    assert!(make_formatted_money_string(42.0, &mut out, b"<%.0f>", b",", &mut |_| Some(b"$".to_vec())));
    assert_eq!(out, b"<$>");
    assert!(!make_formatted_money_string(1.0, &mut out, b"%", b",", &mut |_| Some(b"1".to_vec())));
    assert!(!make_formatted_money_string(1.0, &mut out, b"%s%f", b",", &mut |_| Some(b"1".to_vec())));
    let mut signs = Vec::new();
    assert!(make_formatted_money_string(-1234567.0, &mut out, b"%.0f", b".", &mut |s| {
        signs.push(s);
        Some(b"1".to_vec())
    }));
    assert_eq!(out, b"1.234.567");
    assert_eq!(signs, [-1]);
}

/// `make_formatted_number_string` prints the double through the format and replaces the output.
#[test]
fn formatted_number_string_replaces_output() {
    let mut out = crate::EngineString::from_str("previous");
    assert!(make_formatted_number_string(3.14159, &mut out, &crate::EngineString::from_str("%.2f")));
    assert_eq!(out.as_str(), "3.14");
}
