//! One launcher at a time per user: the first launcher holds an advisory lock on a file in its data folder for as
//! long as it runs (the system releases it when the process ends, crash included). A second launcher (each
//! `avenue://` click on Windows and Linux starts one) finds the file locked, leaves its arguments in the hand-over
//! folder and exits; the first one picks them up, shows its window and takes the install link among them.
//!
//! The update gate (`launch::UpdateLock`) and the state files' locks (`mods.rs`) live in one process, so this is
//! what keeps a second launcher from swapping the engine under a game the first one started.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The lock file, in the launcher's data folder.
pub const LOCK_FILE: &str = "launcher.lock";

/// The folder a second launcher leaves its arguments in.
pub const HANDOVER_DIR: &str = "handover";

/// The most a hand-over carries; the rest is cut off (an install link is at most a few hundred bytes).
pub const MAX_HANDOVER_BYTES: usize = 4096;

/// What [`claim`] found.
pub enum Instance {
    /// No other launcher runs: this one holds the lock until the value is dropped (or the process ends).
    First(InstanceLock),
    /// Another launcher holds the lock.
    Second,
}

/// The first launcher's hold on [`LOCK_FILE`].
pub struct InstanceLock {
    _file: File,
}

/// Claims `dir` (the launcher's data folder) for this launcher. The first claim also drops hand-overs an earlier
/// session left untaken, so an old link is never replayed.
pub fn claim(dir: &Path) -> io::Result<Instance> {
    fs::create_dir_all(dir)?;
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(LOCK_FILE))?;
    match file.try_lock() {
        Ok(()) => {
            let _ = take_handovers(dir);
            Ok(Instance::First(InstanceLock { _file: file }))
        }
        Err(fs::TryLockError::WouldBlock) => Ok(Instance::Second),
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}

/// The second launcher's side: leaves `args` (its arguments after the program name) for the first one. Written to
/// a hidden temporary name and renamed, so the first launcher never reads half a file. Arguments past
/// [`MAX_HANDOVER_BYTES`] are cut off.
pub fn hand_over(dir: &Path, args: &[String]) -> io::Result<()> {
    let folder = dir.join(HANDOVER_DIR);
    fs::create_dir_all(&folder)?;
    let mut text = String::new();
    for arg in args {
        // One argument per line: an argument holding a line break would split, so it is dropped.
        if arg.contains(['\n', '\r']) || text.len() + arg.len() + 1 > MAX_HANDOVER_BYTES {
            continue;
        }
        text.push_str(arg);
        text.push('\n');
    }
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
    let name = format!("{nanos:039}-{}", std::process::id());
    let tmp = folder.join(format!(".{name}.tmp"));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, folder.join(name))
}

/// The first launcher's side: the hand-overs left since the last call, oldest first, each removed as it is read.
pub fn take_handovers(dir: &Path) -> Vec<Vec<String>> {
    let Ok(entries) = fs::read_dir(dir.join(HANDOVER_DIR)) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|path| {
            let mut text = String::new();
            let read = File::open(&path).and_then(|f| f.take(MAX_HANDOVER_BYTES as u64).read_to_string(&mut text));
            let _ = fs::remove_file(&path);
            read.ok()?;
            Some(text.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deep_link::{self, InstallLink};

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("avenue-instance-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// Behaviour: while one launcher holds the data folder, a second claim of the same folder is refused; once the
    /// first ends, the next claim is the first again.
    /// Why: the lock that keeps an engine update away from a running game (and a second Play away from the first)
    /// lives in one process; a second launcher (each `avenue://` click on Windows and Linux starts one) bypassed
    /// it and could swap the engine under the game the first one started.
    #[test]
    fn a_second_claim_in_the_same_folder_is_refused_until_the_first_ends() {
        let dir = scratch("claim");
        let first = claim(&dir).unwrap();
        assert!(matches!(first, Instance::First(_)));
        assert!(matches!(claim(&dir).unwrap(), Instance::Second), "a second launcher is refused");
        drop(first);
        assert!(matches!(claim(&dir).unwrap(), Instance::First(_)), "the folder is free once the first ends");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Behaviour: a second launcher leaves its arguments for the first, which takes each hand-over once, oldest
    /// first; the install link among them reaches the first launcher's window. Hand-overs left by an earlier
    /// session are dropped when the next first launcher claims the folder.
    /// Why: the second launcher exits at once, so the link the player clicked must reach the running one.
    #[test]
    fn a_second_instance_hands_its_link_to_the_first() {
        let dir = scratch("handover");
        let first = claim(&dir).unwrap();
        hand_over(&dir, &["avenue://install/foo".to_owned()]).unwrap();
        hand_over(&dir, &[]).unwrap();
        let got = take_handovers(&dir);
        assert_eq!(got, [vec!["avenue://install/foo".to_owned()], vec![]], "each hand-over, oldest first");
        assert_eq!(deep_link::from_urls(got[0].clone()), Some(Ok(InstallLink { slug: "foo".into(), version: None })));
        assert!(take_handovers(&dir).is_empty(), "each hand-over is taken once");

        hand_over(&dir, &["avenue://install/stale".to_owned()]).unwrap();
        drop(first);
        let _next = claim(&dir).unwrap();
        assert!(take_handovers(&dir).is_empty(), "a hand-over nobody took is not replayed next session");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Behaviour: a hand-over carries at most a few kilobytes of arguments; the rest is cut off.
    /// Why: anything in the folder is read by the first launcher; a huge file must not stall it.
    #[test]
    fn a_huge_hand_over_is_cut_off() {
        let dir = scratch("huge");
        let _first = claim(&dir).unwrap();
        hand_over(&dir, &["x".repeat(1 << 20)]).unwrap();
        let got = take_handovers(&dir);
        assert_eq!(got.len(), 1);
        assert!(got[0].iter().map(String::len).sum::<usize>() <= MAX_HANDOVER_BYTES);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
