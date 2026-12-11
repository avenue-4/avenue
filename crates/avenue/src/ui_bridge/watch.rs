//! The theme folder: loaded over the built-in theme and looked at every few frames for changes.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use avenue_ui::ThemeSet;
use framework::cast::*;

/// Frames between two looks at the theme folder.
pub(super) const WATCH_FRAMES: u32 = 30;

/// Watches a theme folder by looking at it: the files' names, sizes and modification times, every few frames.
/// No thread and no OS notification API, so it behaves the same on every platform.
pub(super) struct DirWatch {
    pub(super) dir: PathBuf,
    stamp: u64,
    countdown: u32,
}

/// A number that changes when a file under `dir` is added, removed, resized or written.
fn dir_stamp(dir: &Path) -> u64 {
    fn visit(dir: &Path, depth: u32, acc: &mut u64) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                if depth < 6 {
                    visit(&path, depth + 1, acc);
                }
                continue;
            }
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos().trunc::<u64>());
            let mut h = 0xcbf2_9ce4_8422_2325_u64;
            for byte in path.to_string_lossy().bytes() {
                h = (h ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
            // Order of the directory listing must not matter: the files' hashes are summed.
            *acc = acc.wrapping_add(h ^ modified.rotate_left(17) ^ meta.len().rotate_left(41));
        }
    }
    let mut acc = 0;
    visit(dir, 0, &mut acc);
    acc
}

impl DirWatch {
    pub(super) fn new(dir: PathBuf) -> DirWatch {
        let stamp = dir_stamp(&dir);
        DirWatch { dir, stamp, countdown: WATCH_FRAMES }
    }

    /// Once a frame: true when the folder changed since the last true (looked at every [`WATCH_FRAMES`] frames).
    pub(super) fn changed(&mut self) -> bool {
        self.countdown = self.countdown.saturating_sub(1);
        if self.countdown > 0 {
            return false;
        }
        self.countdown = WATCH_FRAMES;
        let stamp = dir_stamp(&self.dir);
        let changed = stamp != self.stamp;
        self.stamp = stamp;
        changed
    }
}

/// The themes of a run: the folder of [`THEME_DIR_ENV`] over the built-in theme it extends, else the built-in
/// theme `id`.
pub(super) fn load_themes(id: &str, dir: Option<&Path>) -> ThemeSet {
    dir.map_or_else(|| ThemeSet::builtin(id), ThemeSet::load_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// changes, looking at the folder only every few frames.
    #[test]
    fn the_theme_folder_watch_sees_writes_additions_and_removals() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tokens.css"), ":root { --av-accent: red; }").unwrap();
        let mut watch = DirWatch::new(dir.path().to_owned());
        let next_look = |watch: &mut DirWatch| (0..WATCH_FRAMES).any(|_| watch.changed());
        assert!(!next_look(&mut watch), "nothing changed");
        std::fs::write(dir.path().join("tokens.css"), ":root { --av-accent: blue; } /* longer */").unwrap();
        assert!(next_look(&mut watch), "a saved file");
        assert!(!next_look(&mut watch), "reported once");
        std::fs::create_dir(dir.path().join("templates")).unwrap();
        std::fs::write(dir.path().join("templates/status-bar.html"), "<div/>").unwrap();
        assert!(next_look(&mut watch), "a new file in a subfolder");
        std::fs::remove_file(dir.path().join("templates/status-bar.html")).unwrap();
        assert!(next_look(&mut watch), "a removed file");
    }
}
