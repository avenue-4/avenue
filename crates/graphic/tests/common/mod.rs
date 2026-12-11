//! Locates the installed game data for the tests that run on the real `GameData`.

use std::path::PathBuf;

/// Whether a test that cannot find the game must fail instead of skipping (`AVENUE_NO_SKIP=1`).
fn no_skip() -> bool {
    std::env::var("AVENUE_NO_SKIP").is_ok_and(|v| !v.is_empty() && v != "0")
}

/// Install directories to try after `AVENUE_GAMEDATA`: Steam, GOG and EA on macOS, Windows and Linux.
fn candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from);
    if let Some(h) = &home {
        v.push(h.join("Library/Application Support/Steam/steamapps/common/SimCity 4 Deluxe/Sim City 4 Deluxe Edition.app/Contents/GameData"));
        v.push(h.join(".steam/steam/steamapps/common/SimCity 4 Deluxe"));
        v.push(h.join(".local/share/Steam/steamapps/common/SimCity 4 Deluxe"));
    }
    for base in [
        r"C:\Program Files (x86)\Steam\steamapps\common\SimCity 4 Deluxe",
        r"C:\Program Files\Steam\steamapps\common\SimCity 4 Deluxe",
        r"C:\GOG Games\SimCity 4 Deluxe Edition",
        r"C:\Program Files (x86)\GOG Galaxy\Games\SimCity 4 Deluxe Edition",
        r"C:\Program Files (x86)\Origin Games\SimCity 4 Deluxe Edition",
        r"C:\Program Files\EA Games\SimCity 4 Deluxe Edition",
        r"C:\Program Files (x86)\EA Games\SimCity 4 Deluxe Edition",
    ] {
        v.push(PathBuf::from(base));
        v.push(PathBuf::from(base).join("GameData"));
    }
    v
}

/// The directory holding `SimCity_1.dat`: `AVENUE_GAMEDATA` first, then the usual install places.
/// `None` when the game is not installed, unless `AVENUE_NO_SKIP=1`, which turns the skip into a panic.
pub fn game_data_dir() -> Option<PathBuf> {
    let found = std::env::var_os("AVENUE_GAMEDATA")
        .map(PathBuf::from)
        .into_iter()
        .chain(candidates())
        .find(|p| p.join("SimCity_1.dat").is_file());
    if found.is_none() && no_skip() {
        panic!(
            "AVENUE_NO_SKIP is set but no SimCity 4 GameData was found: set AVENUE_GAMEDATA to the directory holding SimCity_1.dat"
        );
    }
    found
}

/// The game's `Fonts` directory: `AVENUE_FONTS_DIR` first, then `Fonts` under the game data.
/// `None` when absent, unless `AVENUE_NO_SKIP=1`, which turns the skip into a panic.
pub fn fonts_dir() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("AVENUE_FONTS_DIR") {
        let p = PathBuf::from(p);
        if p.is_dir() {
            return Some(p);
        }
    }
    game_data_dir().map(|d| d.join("Fonts")).filter(|p| p.is_dir())
}
