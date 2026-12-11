//! Locations of the real game data used by the tests and examples. Tests
//! that need it skip themselves (print a note and return) when the Steam
//! install of `SimCity` 4 Deluxe is absent.

use std::path::PathBuf;

/// `.../Sim City 4 Deluxe Edition.app/Contents`, overridable with the
/// `AVENUE_APP_CONTENTS` environment variable.
pub fn app_contents() -> PathBuf {
    if let Ok(p) = std::env::var("AVENUE_APP_CONTENTS") {
        return PathBuf::from(p);
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(
        "Library/Application Support/Steam/steamapps/common/SimCity 4 Deluxe/Sim City 4 Deluxe Edition.app/Contents",
    )
}

/// The `GameData` directory, if the game is installed: `AVENUE_APP_CONTENTS/GameData`, else
/// `framework::install_dir` (`AVENUE_GAMEDATA`, else the default Steam install of this OS).
pub fn game_dir() -> Option<PathBuf> {
    let p = match std::env::var_os("AVENUE_APP_CONTENTS") {
        Some(_) => app_contents().join("GameData"),
        None => framework::install_dir::game_data_dir()?,
    };
    p.join("Sound.dat").exists().then_some(p)
}

/// The game executable (`x86_64` Mach-O), if installed.
pub fn game_binary() -> Option<PathBuf> {
    let p = app_contents().join("MacOS/Sim City 4 Deluxe Editionsub");
    p.exists().then_some(p)
}

/// `GameData/<name>` when present.
pub fn game_file(name: &str) -> Option<PathBuf> {
    let p = game_dir()?.join(name);
    p.exists().then_some(p)
}

/// Prints the standard skip note; returns `None` so tests can `let Some(..) = .. else { return }`.
pub fn skip(what: &str) -> Option<PathBuf> {
    eprintln!("skipped: {what} not found (SimCity 4 Deluxe not installed?)");
    None
}
