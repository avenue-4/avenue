use super::*;
use graphic::font::fontsys::FontSysImpl;

fn game_fonts() -> Option<String> {
    let p = std::path::PathBuf::from(std::env::var_os("HOME")?).join(
        "Library/Application Support/Steam/steamapps/common/SimCity 4 Deluxe/Sim City 4 Deluxe Edition.app/Contents/GameData/Fonts/",
    );
    p.is_dir().then(|| p.to_string_lossy().into_owned())
}

fn names(fo: &FontSysImpl) -> Vec<String> {
    let mut v: Vec<String> = fo.enumerate_font_info().into_iter().map(|i| i.name.to_ascii_lowercase()).collect();
    v.sort();
    v.dedup();
    v
}

#[test]
fn asian_language_mask() {
    let set: Vec<u32> = (0..=20).filter(|l| (ASIAN_LANGUAGES >> l) & 1 != 0).collect();
    assert_eq!(set, [15, 17, 18, 19, 20]);
}

#[test]
fn exclusions_per_language() {
    let fo = FontSysImpl::new();
    let common = ["arial mt", "arta", "courier ld", "stoclet"];
    let with =
        |extra: &[&str]| -> Vec<String> { common.iter().chain(extra).map(std::string::ToString::to_string).collect() };
    assert_eq!(asian_font_exclusions(&fo, 15), with(&["mhei gb ", "mhei b5", "hy round gothic", "cordiaupc"]));
    assert_eq!(asian_font_exclusions(&fo, 17), with(&["hg-gothic", "mhei b5", "hy round gothic", "cordiaupc"]));
    assert_eq!(asian_font_exclusions(&fo, 18), with(&["hg-gothic", "mhei gb", "hy round gothic", "cordiaupc"]));
    // 19 and 20: GetSystemFontsDirectory is false on the Mac, so the
    // micross.ttf / Gulim.ttc names are never pushed.
    assert_eq!(asian_font_exclusions(&fo, 19), with(&["hg-gothic", "mhei gb", "mhei b5", "hy round gothic"]));
    assert_eq!(asian_font_exclusions(&fo, 20), with(&["hg-gothic", "mhei gb", "mhei b5", "cordiaupc"]));
    assert_eq!(asian_font_exclusions(&fo, 16), with(&[]));
    assert_eq!(asian_font_exclusions(&fo, 0), with(&[]));
    assert!(fo.enumerate_font_info().is_empty(), "no AddFont happened");
}

#[test]
fn remove_with_no_fonts_is_a_no_op() {
    let fo = FontSysImpl::new();
    remove_excluded_fonts(&fo, &asian_font_exclusions(&fo, 18));
    remove_excluded_fonts(&fo, &[String::new()]);
    assert!(fo.enumerate_font_info().is_empty());
}

#[test]
fn removes_matching_families_of_the_game_fonts() {
    let Some(dir) = game_fonts() else { return };
    let fo = FontSysImpl::new();
    assert!(fo.add_all_fonts_from_directory(&dir) > 0);
    let before = names(&fo);
    assert!(before.iter().any(|n| n.contains("mhei b5")), "{before:?}");
    // Language 18 keeps only the families no exclusion is found in.
    remove_excluded_fonts(&fo, &asian_font_exclusions(&fo, 18));
    let after = names(&fo);
    let want: Vec<String> = before
        .iter()
        .filter(|n| !asian_font_exclusions(&fo, 18).iter().any(|e| n.contains(e.as_str())))
        .cloned()
        .collect();
    assert_eq!(after, want);
    assert!(after.iter().any(|n| n.contains("mhei b5")), "{after:?}");
    assert!(!after.iter().any(|n| n.contains("arta") || n.contains("hg-gothic")), "{after:?}");
    assert!(!fo.is_font_available("Arta", 12, 0));
}

#[test]
fn trailing_space_exclusion_keeps_mhei_gb_and_empty_removes_all() {
    let Some(dir) = game_fonts() else { return };
    let fo = FontSysImpl::new();
    fo.add_all_fonts_from_directory(&dir);
    // Language 15's "mhei gb " (the original's trailing space) is not
    // found in "mhei gb".
    remove_excluded_fonts(&fo, &asian_font_exclusions(&fo, 15));
    let after = names(&fo);
    assert!(after.iter().any(|n| n == "mhei gb"), "{after:?}");
    assert!(!after.iter().any(|n| n.contains("mhei b5") || n.contains("cordiaupc")), "{after:?}");
    // An empty exclusion is found in every name.
    remove_excluded_fonts(&fo, &[String::new()]);
    assert!(fo.enumerate_font_info().is_empty());
}
