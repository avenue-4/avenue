//! This code exists only in Avenue (the Rust port), not in the original game: it is platform
//! plumbing that finds where the game's data lives. The original game runs from inside its install
//! (on the Mac, the app bundle; on Windows, the game's own directory), but this binary does not, so
//! it looks the install up:
//! `AVENUE_GAMEDATA` when set, else the Steam install's default location on this platform.
//!
//! The Mac's GameData folder and the Windows install root hold the same files (SimCity_1.dat ..
//! SimCity_5.dat, EP1.dat, Sound.dat, Intro.dat, Plugins, Video, Fonts, ...), so either one is a
//! game data directory.

use std::path::PathBuf;

/// The variable that names the game data directory.
pub const GAMEDATA_ENV: &str = "AVENUE_GAMEDATA";

/// Where a default Steam install of the game keeps its data on this OS, in order of preference
/// ([`crate::os::game_data_candidates`]); the first one that exists is [`default_game_data_dir`].
pub fn default_game_data_candidates() -> Vec<PathBuf> {
    crate::os::game_data_candidates()
}

/// The first of [`default_game_data_candidates`] that holds `SimCity_1.dat`, else the first that is a directory.
/// An empty leftover folder (a Steam uninstall leaves one) never hides a working GOG or retail install.
pub fn default_game_data_dir() -> Option<PathBuf> {
    pick_game_data_dir(default_game_data_candidates(), |p| p.join("SimCity_1.dat").is_file(), |p| p.is_dir())
}

/// [`default_game_data_dir`] with the file system probes injected.
fn pick_game_data_dir(
    candidates: Vec<PathBuf>,
    has_dat: impl Fn(&std::path::Path) -> bool,
    is_dir: impl Fn(&std::path::Path) -> bool,
) -> Option<PathBuf> {
    candidates.iter().find(|p| has_dat(p)).or_else(|| candidates.iter().find(|p| is_dir(p))).cloned()
}

/// `AVENUE_GAMEDATA` when set (whether or not it exists), else [`default_game_data_dir`].
pub fn game_data_dir() -> Option<PathBuf> {
    match std::env::var_os(GAMEDATA_ENV) {
        Some(p) => Some(PathBuf::from(p)),
        None => default_game_data_dir(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_candidate_with_the_data_file_beats_an_empty_leftover_folder() {
        let steam = PathBuf::from("steam");
        let gog = PathBuf::from("gog");
        let pick = pick_game_data_dir(vec![steam.clone(), gog.clone()], |p| p == gog, |_| true);
        assert_eq!(pick, Some(gog));
    }

    #[test]
    fn without_any_data_file_the_first_existing_directory_is_used() {
        let a = PathBuf::from("a");
        let b = PathBuf::from("b");
        let pick = pick_game_data_dir(vec![a, b.clone()], |_| false, |p| p == b);
        assert_eq!(pick, Some(b));
        assert_eq!(pick_game_data_dir(vec![PathBuf::from("a")], |_| false, |_| false), None);
    }
}
