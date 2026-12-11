//! This exists only in Avenue: the pure part of finding a Windows SimCity 4 install: Steam's `libraryfolders.vdf`
//! and the list of stock install folders. Paths are built as Windows strings so the logic runs (and is tested) on
//! every OS; `os/windows.rs` supplies the real Program Files folders and checks the disk.

use std::path::PathBuf;

/// The library folders listed in Steam's `libraryfolders.vdf` (every `"path"` entry, `\\` unescaped).
#[must_use]
pub fn parse_libraryfolders_vdf(text: &str) -> Vec<String> {
    let mut libs: Vec<String> = Vec::new();
    for line in text.lines() {
        let mut quoted = line.split('"').skip(1).step_by(2);
        let (Some(key), Some(value)) = (quoted.next(), quoted.next()) else { continue };
        if key.eq_ignore_ascii_case("path") && !value.is_empty() {
            let path = value.replace("\\\\", "\\");
            if !libs.contains(&path) {
                libs.push(path);
            }
        }
    }
    libs
}

/// The SimCity 4 Deluxe folder inside a Steam library root.
#[must_use]
pub fn steam_game_dir(library: &str) -> PathBuf {
    PathBuf::from(format!("{}\\steamapps\\common\\SimCity 4 Deluxe", library.trim_end_matches(['\\', '/'])))
}

/// Every install root to try, most likely first: Steam (the default and the `steam_libraries`), GOG, retail and
/// EA App / Origin under each Program Files folder, then the stock `C:` locations. No duplicates.
#[must_use]
pub fn install_roots(program_files: &[String], steam_libraries: &[String]) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut add = |p: PathBuf| {
        if !roots.contains(&p) {
            roots.push(p);
        }
    };
    for pf in program_files {
        add(steam_game_dir(&format!("{}\\Steam", pf.trim_end_matches('\\'))));
    }
    add(steam_game_dir(r"C:\Program Files (x86)\Steam"));
    for lib in steam_libraries {
        add(steam_game_dir(lib));
    }
    add(PathBuf::from(r"C:\GOG Games\SimCity 4 Deluxe Edition"));
    add(PathBuf::from(r"C:\GOG Games\SimCity 4 Deluxe"));
    const UNDER_PF: [&str; 7] = [
        r"Maxis\SimCity 4 Deluxe",
        r"Maxis\SimCity 4 Deluxe Edition",
        r"GOG Galaxy\Games\SimCity 4 Deluxe Edition",
        r"EA Games\SimCity 4 Deluxe Edition",
        r"Origin Games\SimCity 4 Deluxe Edition",
        r"EA Games\SimCity 4 Deluxe",
        r"Electronic Arts\SimCity 4 Deluxe Edition",
    ];
    for pf in program_files {
        for rel in UNDER_PF {
            add(PathBuf::from(format!("{}\\{rel}", pf.trim_end_matches('\\'))));
        }
    }
    add(PathBuf::from(r"C:\Program Files (x86)\Maxis\SimCity 4 Deluxe"));
    add(PathBuf::from(r"C:\Program Files\Maxis\SimCity 4 Deluxe"));
    add(PathBuf::from(r"C:\Program Files (x86)\Origin Games\SimCity 4 Deluxe Edition"));
    add(PathBuf::from(r"C:\Program Files\EA Games\SimCity 4 Deluxe Edition"));
    roots
}

#[cfg(test)]
mod tests {
    use super::*;

    const VDF: &str = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t\t\"label\"\t\t\"\"\n\t\t\"apps\"\n\t\t{\n\t\t\t\"24780\"\t\t\"1\"\n\t\t}\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t}\n\t\"2\"\n\t{\n\t\t\"path\"\t\t\"E:\\\\Games\\\\Steam\\\\\"\n\t}\n}\n";

    #[test]
    fn vdf_paths_are_unescaped_in_order() {
        assert_eq!(
            parse_libraryfolders_vdf(VDF),
            [r"C:\Program Files (x86)\Steam", r"D:\SteamLibrary", r"E:\Games\Steam\"]
        );
    }

    #[test]
    fn vdf_garbage_gives_nothing() {
        assert!(parse_libraryfolders_vdf("").is_empty());
        assert!(parse_libraryfolders_vdf("\"path\"\n\"path\" \"\"\nnot vdf").is_empty());
    }

    #[test]
    fn secondary_steam_libraries_are_candidates() {
        let libs = parse_libraryfolders_vdf(VDF);
        let roots = install_roots(&[], &libs);
        assert!(roots.contains(&PathBuf::from(r"D:\SteamLibrary\steamapps\common\SimCity 4 Deluxe")));
        assert!(roots.contains(&PathBuf::from(r"E:\Games\Steam\steamapps\common\SimCity 4 Deluxe")));
    }

    #[test]
    fn retail_gog_and_ea_roots_exist_under_both_program_files() {
        let pf = [r"C:\Program Files (x86)".to_string(), r"C:\Program Files".to_string()];
        let roots = install_roots(&pf, &[]);
        for want in [
            r"C:\Program Files (x86)\Maxis\SimCity 4 Deluxe",
            r"C:\Program Files\Maxis\SimCity 4 Deluxe",
            r"C:\Program Files (x86)\GOG Galaxy\Games\SimCity 4 Deluxe Edition",
            r"C:\Program Files\EA Games\SimCity 4 Deluxe Edition",
        ] {
            assert!(roots.contains(&PathBuf::from(want)), "{want}");
        }
    }

    #[test]
    fn steam_first_and_no_duplicates() {
        let pf = [r"C:\Program Files (x86)".to_string()];
        let roots = install_roots(&pf, &[r"C:\Program Files (x86)\Steam".to_string()]);
        assert_eq!(roots[0], PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\SimCity 4 Deluxe"));
        let mut s = roots.clone();
        s.sort();
        s.dedup();
        assert_eq!(s.len(), roots.len());
    }
}
