//! Watches a theme or mod folder for edits by looking at it, with no thread and no OS notification API, so it
//! behaves the same on every platform.
//!
//! [`Watcher::poll`] walks the folders and takes a stamp of every file the theme loader may read: markup, CSS and
//! Sass, the `theme.toml` / `mod.toml` manifests, data and locale tables, icons, pictures and fonts. A file's stamp is
//! its modification time and length, plus a hash of the bytes for small text files, so two saves within one tick of
//! the file system's clock still differ. A rename is a change too: the stamps are kept by path.
//!
//! A change counts once the new stamps are seen on two polls in a row, so a file still being written (or missing for
//! an instant between the two steps of a write-and-rename) never triggers a reload of half a file.
//!
//! The walk skips hidden entries and editor scratch files (`*~`, `*.swp`, `*.tmp`, `#name#`), never follows a link to
//! a folder (a link back up the tree cannot loop), and stops at [`MAX_WATCH_DEPTH`] folders deep or
//! [`MAX_WATCH_FILES`] entries: past either cap the watcher reports the problem once and stops watching.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::api::{ChangeSource, WatchPoll};

/// How often the preview looks at the watched folders.
pub const POLL_INTERVAL: Duration = Duration::from_millis(300);

/// The deepest folder looked into, counted from a watched root.
pub const MAX_WATCH_DEPTH: usize = 16;

/// The most entries (files and folders) one walk looks at.
pub const MAX_WATCH_FILES: usize = 20_000;

/// Text files up to this size are also hashed.
const HASHED_BYTES: u64 = 256 << 10;

/// The extensions of the files a theme or mod may read.
pub const WATCHED_EXTENSIONS: [&str; 14] =
    ["html", "css", "scss", "toml", "json", "svg", "png", "jpg", "jpeg", "webp", "ttf", "otf", "woff", "woff2"];

/// The extensions whose files are also hashed when small.
const TEXT_EXTENSIONS: [&str; 6] = ["html", "css", "scss", "toml", "json", "svg"];

/// What one file looks like on one poll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
    hash: Option<u64>,
}

/// Every watched file on one poll, by path.
type Stamps = BTreeMap<PathBuf, Stamp>;

/// What a poll found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchEvent {
    /// Nothing new, or a change that has not settled yet.
    Quiet,
    /// The files changed and have stayed the same for two polls: the theme should be loaded again. The paths are
    /// the files added, removed or edited, relative to their watched root.
    Changed(Vec<PathBuf>),
    /// The folders are too large or too deep to watch: this message is given once, then the watcher stays quiet.
    Stopped(String),
}

/// Why a walk gave up.
#[derive(Clone, Debug, PartialEq, Eq)]
struct WalkError(String);

/// How far a walk goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WatchLimits {
    pub max_depth: usize,
    pub max_entries: usize,
}

impl Default for WatchLimits {
    fn default() -> WatchLimits {
        WatchLimits { max_depth: MAX_WATCH_DEPTH, max_entries: MAX_WATCH_FILES }
    }
}

/// Polls a set of folders for edits.
#[derive(Debug)]
pub struct Watcher {
    roots: Vec<PathBuf>,
    limits: WatchLimits,
    /// The stamps last reported (or seen at the start).
    settled: Stamps,
    /// Stamps different from `settled` seen on the previous poll; they settle when the next poll sees them again.
    pending: Option<Stamps>,
    /// Set once a cap was hit: the watcher stays quiet from then on.
    stopped: bool,
}

impl Watcher {
    /// Watches `roots` with the default caps. The current files are the starting point: only later edits count.
    pub fn new(roots: Vec<PathBuf>) -> Watcher {
        Watcher::with_limits(roots, WatchLimits::default())
    }

    /// Watches `roots` with the given caps.
    pub fn with_limits(roots: Vec<PathBuf>, limits: WatchLimits) -> Watcher {
        let mut watcher = Watcher { roots, limits, settled: Stamps::new(), pending: None, stopped: false };
        // A tree over the caps is reported by the first poll.
        if let Ok(stamps) = watcher.walk() {
            watcher.settled = stamps;
        }
        watcher
    }

    /// The folders watched.
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// How many files are watched now.
    pub fn files(&self) -> usize {
        self.settled.len()
    }

    /// Whether a cap stopped the watcher.
    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// Looks at the folders once.
    pub fn poll(&mut self) -> WatchEvent {
        if self.stopped {
            return WatchEvent::Quiet;
        }
        let now = match self.walk() {
            Ok(now) => now,
            Err(WalkError(message)) => {
                self.stopped = true;
                self.pending = None;
                return WatchEvent::Stopped(message);
            }
        };
        if now == self.settled {
            self.pending = None;
            return WatchEvent::Quiet;
        }
        if self.pending.as_ref() != Some(&now) {
            self.pending = Some(now);
            return WatchEvent::Quiet;
        }
        self.pending = None;
        let changed = changed_paths(&self.settled, &now, &self.roots);
        self.settled = now;
        WatchEvent::Changed(changed)
    }

    /// The stamps of every watched file under every root.
    fn walk(&self) -> Result<Stamps, WalkError> {
        let mut stamps = Stamps::new();
        let mut entries = 0;
        for root in &self.roots {
            walk_root(root, self.limits, &mut entries, &mut stamps)?;
        }
        Ok(stamps)
    }
}

impl ChangeSource for Watcher {
    fn poll(&mut self) -> WatchPoll {
        match Watcher::poll(self) {
            WatchEvent::Quiet => WatchPoll::Quiet,
            WatchEvent::Changed(_) => WatchPoll::Changed,
            WatchEvent::Stopped(message) => WatchPoll::Failed(message),
        }
    }
}

/// Walks one root folder (or stamps one file given as a root) into `stamps`.
fn walk_root(root: &Path, limits: WatchLimits, entries: &mut usize, stamps: &mut Stamps) -> Result<(), WalkError> {
    if root.is_file() {
        if let Some(stamp) = stamp(root) {
            stamps.insert(root.to_path_buf(), stamp);
        }
        return Ok(());
    }
    let mut stack = vec![(root.to_path_buf(), 0_usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(list) = std::fs::read_dir(&dir) else { continue };
        for entry in list.flatten() {
            *entries += 1;
            if *entries > limits.max_entries {
                return Err(WalkError(format!(
                    "{} holds more than {} files and folders: the preview stopped watching it (restart with fewer \
                     files, or with --no-watch)",
                    root.display(),
                    limits.max_entries
                )));
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if is_skipped(&name) {
                continue;
            }
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_dir() {
                if depth + 1 > limits.max_depth {
                    return Err(WalkError(format!(
                        "{} is more than {} folders deep: the preview stopped watching it",
                        path.display(),
                        limits.max_depth
                    )));
                }
                stack.push((path, depth + 1));
                continue;
            }
            if !is_watched(&name) {
                continue;
            }
            // A link to a file counts with its target's stamp; a link to a folder is not a file and is skipped.
            if let Some(stamp) = stamp(&path) {
                stamps.insert(path, stamp);
            }
        }
    }
    Ok(())
}

/// Hidden entries and the scratch files editors leave next to the one being edited.
fn is_skipped(name: &str) -> bool {
    name.starts_with('.')
        || name.ends_with('~')
        || name.ends_with(".swp")
        || name.ends_with(".swx")
        || name.ends_with(".tmp")
        || (name.starts_with('#') && name.ends_with('#'))
}

/// Whether a file with this name is one a theme or mod may read.
fn is_watched(name: &str) -> bool {
    extension(name).is_some_and(|ext| WATCHED_EXTENSIONS.contains(&ext.as_str()))
}

fn extension(name: &str) -> Option<String> {
    Path::new(name).extension().map(|ext| ext.to_string_lossy().to_ascii_lowercase())
}

/// The stamp of a file now; `None` when it is not a file or cannot be read this instant.
fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let len = meta.len();
    let text = path
        .file_name()
        .and_then(|name| extension(&name.to_string_lossy()))
        .is_some_and(|ext| TEXT_EXTENSIONS.contains(&ext.as_str()));
    let hash = if text && len <= HASHED_BYTES { std::fs::read(path).ok().map(|bytes| fnv1a(&bytes)) } else { None };
    Some(Stamp { modified: meta.modified().ok(), len, hash })
}

/// FNV-1a over the bytes: cheap, and enough to tell two versions of a small text file apart.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

/// The files added, removed or edited between two polls, relative to the root they are under.
fn changed_paths(before: &Stamps, after: &Stamps, roots: &[PathBuf]) -> Vec<PathBuf> {
    let relative = |path: &PathBuf| {
        roots
            .iter()
            .find_map(|root| path.strip_prefix(root).ok().filter(|rel| !rel.as_os_str().is_empty()))
            .map_or_else(|| path.clone(), Path::to_path_buf)
    };
    let edited = after.iter().filter(|(path, stamp)| before.get(*path) != Some(stamp)).map(|(path, _)| path);
    let removed = before.keys().filter(|path| !after.contains_key(*path));
    let mut paths: Vec<PathBuf> = edited.chain(removed).map(relative).collect();
    paths.sort();
    paths.dedup();
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watch(dir: &Path) -> Watcher {
        Watcher::new(vec![dir.to_path_buf()])
    }

    /// Polls until the watcher reports something other than `Quiet`, at most `polls` times.
    fn settle(watcher: &mut Watcher, polls: usize) -> WatchEvent {
        (0..polls).map(|_| watcher.poll()).find(|event| *event != WatchEvent::Quiet).unwrap_or(WatchEvent::Quiet)
    }

    /// The theme loader reads `.scss` (compiled), `theme.toml` and `mod.toml` (the manifests) as well as `.html` and
    /// `.css`: an edit to any of them is a change.
    #[test]
    fn sees_scss_and_manifest_edits() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let scss = dir.path().join("theme.scss");
        std::fs::write(&scss, "a { color: red; }").expect("write");
        let mut watcher = watch(dir.path());
        std::fs::write(&scss, "a { color: blue; }").expect("write");
        assert_eq!(settle(&mut watcher, 3), WatchEvent::Changed(vec![PathBuf::from("theme.scss")]));
        std::fs::write(dir.path().join("theme.toml"), "id = \"x\"").expect("write");
        assert_eq!(settle(&mut watcher, 3), WatchEvent::Changed(vec![PathBuf::from("theme.toml")]));
        std::fs::write(dir.path().join("mod.toml"), "id = \"x\"").expect("write");
        assert_eq!(settle(&mut watcher, 3), WatchEvent::Changed(vec![PathBuf::from("mod.toml")]));
        std::fs::create_dir_all(dir.path().join("fonts")).expect("mkdir");
        std::fs::write(dir.path().join("fonts/Face.otf"), [0_u8; 16]).expect("write");
        assert_eq!(settle(&mut watcher, 3), WatchEvent::Changed(vec![PathBuf::from("fonts/Face.otf")]));
    }

    /// Two links back to the theme folder must not send the watcher round in circles: the walk ends at once and
    /// still sees the real file.
    #[cfg(unix)]
    #[test]
    fn symlink_loop_does_not_hang() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("theme.css"), "a{}").expect("write");
        std::os::unix::fs::symlink(".", dir.path().join("a")).expect("link");
        std::os::unix::fs::symlink(".", dir.path().join("b.css")).expect("link");
        let path = dir.path().to_path_buf();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut watcher = Watcher::new(vec![path]);
            let event = watcher.poll();
            let _ = sender.send((watcher.files(), event));
        });
        let (files, event) = receiver.recv_timeout(Duration::from_secs(2)).expect("the walk ends within two seconds");
        assert_eq!(files, 1, "the real file once, nothing through the links");
        assert_eq!(event, WatchEvent::Quiet);
    }

    /// A change counts once it has been seen the same on two polls in a row, and only once.
    #[test]
    fn change_reported_once_stable_over_two_polls() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("hud.css"), "a{}").expect("write");
        let mut watcher = watch(dir.path());
        assert_eq!(watcher.poll(), WatchEvent::Quiet, "nothing changed yet");
        std::fs::write(dir.path().join("hud.css"), "a{color:red}").expect("write");
        assert_eq!(watcher.poll(), WatchEvent::Quiet, "first sight: not settled");
        assert_eq!(watcher.poll(), WatchEvent::Changed(vec![PathBuf::from("hud.css")]), "seen twice: settled");
        assert_eq!(watcher.poll(), WatchEvent::Quiet, "reported once");
    }

    /// A file that is still being written (different on every poll) is not reported until it holds still.
    #[test]
    fn a_file_still_being_written_waits() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let css = dir.path().join("hud.css");
        std::fs::write(&css, "a{}").expect("write");
        let mut watcher = watch(dir.path());
        std::fs::write(&css, "a{color:").expect("write");
        assert_eq!(watcher.poll(), WatchEvent::Quiet);
        std::fs::write(&css, "a{color:red").expect("write");
        assert_eq!(watcher.poll(), WatchEvent::Quiet, "it moved again");
        std::fs::write(&css, "a{color:red}").expect("write");
        assert_eq!(watcher.poll(), WatchEvent::Quiet, "and again");
        assert_eq!(watcher.poll(), WatchEvent::Changed(vec![PathBuf::from("hud.css")]));
    }

    /// Hidden files, editor scratch files and files no theme reads are not watched.
    #[test]
    fn hidden_and_editor_temp_files_are_ignored() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("hud.css"), "a{}").expect("write");
        let mut watcher = watch(dir.path());
        for name in [".hud.css.swp", "hud.css~", "#hud.css#", "hud.css.tmp", "notes.txt", "build.rs", ".DS_Store"] {
            std::fs::write(dir.path().join(name), "x").expect("write");
        }
        std::fs::create_dir_all(dir.path().join(".git")).expect("mkdir");
        std::fs::write(dir.path().join(".git/hud.css"), "x").expect("write");
        assert_eq!(settle(&mut watcher, 4), WatchEvent::Quiet);
        assert_eq!(watcher.files(), 1);
    }

    /// A rename keeps the newest modification time and the file count: it is a change all the same.
    #[test]
    fn rename_with_same_mtime_is_a_change() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("a.css"), "a{}").expect("write");
        let mut watcher = watch(dir.path());
        std::fs::rename(dir.path().join("a.css"), dir.path().join("b.css")).expect("rename");
        assert_eq!(settle(&mut watcher, 3), WatchEvent::Changed(vec![PathBuf::from("a.css"), PathBuf::from("b.css")]));
    }

    /// A tree past the entry cap or the depth cap stops the watcher with one message, and it stays quiet after.
    #[test]
    fn walk_is_capped() {
        let dir = tempfile::tempdir().expect("a temp dir");
        for i in 0..11 {
            std::fs::write(dir.path().join(format!("f{i}.css")), "a{}").expect("write");
        }
        let limits = WatchLimits { max_depth: 3, max_entries: 10 };
        let mut watcher = Watcher::with_limits(vec![dir.path().to_path_buf()], limits);
        let WatchEvent::Stopped(message) = watcher.poll() else { panic!("the cap stops the watcher") };
        assert!(message.contains("10"), "{message}");
        assert!(watcher.is_stopped());
        assert_eq!(watcher.poll(), WatchEvent::Quiet, "reported once");

        let deep = tempfile::tempdir().expect("a temp dir");
        let mut path = deep.path().to_path_buf();
        for level in 0..5 {
            path = path.join(format!("d{level}"));
        }
        std::fs::create_dir_all(&path).expect("mkdir");
        let mut watcher = Watcher::with_limits(vec![deep.path().to_path_buf()], limits);
        assert!(matches!(watcher.poll(), WatchEvent::Stopped(message) if message.contains("deep")));
    }

    /// The defaults are the documented caps.
    #[test]
    fn default_caps() {
        assert_eq!(WatchLimits::default(), WatchLimits { max_depth: MAX_WATCH_DEPTH, max_entries: MAX_WATCH_FILES });
        assert_eq!((MAX_WATCH_DEPTH, MAX_WATCH_FILES), (16, 20_000));
    }

    /// The engine sees the watcher through [`ChangeSource`]: a settled change, or the reason it gave up.
    #[test]
    fn change_source_reports_changes_and_failures() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("tokens.css"), ":root{}").expect("write");
        let mut source: Box<dyn ChangeSource> = Box::new(watch(dir.path()));
        std::fs::write(dir.path().join("tokens.css"), ":root{--a:1}").expect("write");
        assert_eq!(source.poll(), WatchPoll::Quiet);
        assert_eq!(source.poll(), WatchPoll::Changed);
        let limits = WatchLimits { max_depth: 16, max_entries: 0 };
        let mut capped: Box<dyn ChangeSource> = Box::new(Watcher::with_limits(vec![dir.path().to_path_buf()], limits));
        assert!(matches!(capped.poll(), WatchPoll::Failed(_)));
    }

    /// A single file can be watched too (a mod's `mod.toml` next to its theme folder).
    #[test]
    fn a_file_root_is_watched() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let manifest = dir.path().join("mod.toml");
        std::fs::write(&manifest, "id = \"a\"").expect("write");
        let mut watcher = Watcher::new(vec![manifest.clone()]);
        std::fs::write(&manifest, "id = \"b\"").expect("write");
        assert_eq!(settle(&mut watcher, 3), WatchEvent::Changed(vec![manifest]));
    }
}
