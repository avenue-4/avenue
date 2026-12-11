//! Commits a finished save crash-safely. A naive commit that writes to the system temp folder, ignores the close result, and swaps files through a backup can lose the city in three ways:
//! - a failed close still counts as saved, so a temp file without a valid index can replace the city;
//! - between the two renames no `.sc4` exists at all, so a crash or quit there leaves only a `<path>_` backup, which the region loader skips, and the tile loads empty;
//! - nothing is synced, so after a power loss the renamed file can be empty or truncated.
//!   This version avoids all three. The temp file lives beside the save (same directory, same volume) and is fsynced, then a single `rename` replaces the old save atomically (`MoveFileExW` with `MOVEFILE_REPLACE_EXISTING` on Windows, via `std::fs::rename`). Any failure before that rename leaves the previous save byte for byte unchanged. The file format is unchanged; only the commit step differs.

use std::fs::{self, OpenOptions};
use std::path::Path;

use framework::string::EngineString;

/// Creates a new empty temp file in the directory of `save_path` (named `<dir>/RZ_<time>.tmp`), so the final rename never crosses volumes. Returns `None` when the directory is missing or not writable; the caller then falls back to a path in the system temp folder.
pub(crate) fn temp_path_beside(save_path: &str) -> Option<String> {
    let dir = Path::new(save_path).parent()?;
    if dir.as_os_str().is_empty() || !dir.is_dir() {
        return None;
    }
    let mut dir_s = dir.to_str()?.to_string();
    if !dir_s.ends_with(std::path::MAIN_SEPARATOR) && !dir_s.ends_with('/') {
        dir_s.push('/');
    }
    let mut name = EngineString::new();
    framework::file::make_temp_file_name(&EngineString::from_str(&dir_s), &mut name, None)
        .then(|| name.as_str().to_string())
}

/// fsync of a file's data and metadata. Windows needs a writable handle for
/// `FlushFileBuffers`, so the file is opened for writing (never truncated).
fn sync_file(path: &Path) -> std::io::Result<()> {
    OpenOptions::new().write(true).open(path)?.sync_all()
}

/// fsync of the directory holding `path`, so the rename itself survives a power loss. Best effort: a
/// failure is ignored. Used where a directory can be opened and synced (POSIX).
#[cfg_attr(not(unix), allow(dead_code, reason = "Windows has no directory sync; only the tests use this there"))]
fn sync_parent_dir(path: &Path) {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty())
        && let Ok(d) = fs::File::open(dir)
    {
        let _ = d.sync_all();
    }
}

/// The directory sync of platforms that have none (Windows has no directory handle sync through std).
/// Plain code that builds everywhere so that the commit with it is tested on every OS.
#[cfg_attr(unix, allow(dead_code, reason = "Unix syncs the directory; only the tests use this there"))]
fn no_parent_dir_sync(_path: &Path) {}

/// The end of a city save. `written` is whether the whole segment was written and closed
/// (records, class objects and the Close/Flush that writes the index and header). Not written:
/// the temp is removed and `target` is untouched, false. Written: the temp is synced and renamed
/// over `target` in one step; true when it is there. On any error the temp is removed and
/// `target` keeps its previous contents.
pub(crate) fn finish_save(written: bool, temp: &str, target: &str) -> bool {
    #[cfg(unix)]
    let sync_dir: fn(&Path) = sync_parent_dir;
    #[cfg(not(unix))]
    let sync_dir: fn(&Path) = no_parent_dir_sync;
    commit_save(written, temp, target, sync_dir)
}

/// [`finish_save`] with the directory sync of the platform passed in.
fn commit_save(written: bool, temp: &str, target: &str, sync_dir: fn(&Path)) -> bool {
    let (tp, tg) = (Path::new(temp), Path::new(target));
    let committed = written && !temp.is_empty() && sync_file(tp).is_ok() && fs::rename(tp, tg).is_ok();
    if committed {
        sync_dir(tg);
    } else if !temp.is_empty() {
        let _ = fs::remove_file(tp);
    }
    committed
}

#[cfg(test)]
mod tests {
    //! A save must either replace the city file completely or leave the old one intact. A backup-and-rename sequence can leave neither, so this is the expected outcome for this bug.
    use super::*;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("sc4_b0408_{tag}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn failed_write_keeps_the_previous_city_untouched() {
        let d = scratch("fail");
        let target = d.join("Grünstadt.sc4");
        fs::write(&target, b"DBPF valid old city").unwrap();
        let temp = temp_path_beside(target.to_str().unwrap()).expect("temp beside the save");
        // A save that died half-way: a header and no index.
        fs::write(&temp, b"DBPF trunc").unwrap();
        assert!(!finish_save(false, &temp, target.to_str().unwrap()));
        assert_eq!(fs::read(&target).unwrap(), b"DBPF valid old city");
        assert!(!Path::new(&temp).exists(), "the partial temp is removed");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn failed_rename_keeps_the_previous_city_untouched() {
        let d = scratch("rename");
        let target = d.join("City.sc4");
        fs::write(&target, b"old").unwrap();
        // The temp vanished (or never existed): the rename fails, the save stays.
        let temp = d.join("RZ_gone.tmp");
        assert!(!finish_save(true, temp.to_str().unwrap(), target.to_str().unwrap()));
        assert_eq!(fs::read(&target).unwrap(), b"old");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    #[allow(clippy::case_sensitive_file_extension_comparisons, reason = "the temp name is generated in lower case")]
    fn successful_save_replaces_the_city_in_one_step() {
        let d = scratch("ok");
        let target = d.join("City.sc4");
        fs::write(&target, b"old").unwrap();
        let temp = temp_path_beside(target.to_str().unwrap()).unwrap();
        assert_eq!(Path::new(&temp).parent(), Some(d.as_path()), "same directory: same volume");
        assert!(temp.ends_with(".tmp"), "never picked up by the region loader (only .sc4)");
        fs::write(&temp, b"new city").unwrap();
        assert!(finish_save(true, &temp, target.to_str().unwrap()));
        assert_eq!(fs::read(&target).unwrap(), b"new city");
        assert!(!Path::new(&temp).exists());
        // No "<path>_" backup window: the only files left are the save.
        let names: Vec<_> = fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, vec![std::ffi::OsString::from("City.sc4")]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn first_save_creates_the_city() {
        let d = scratch("first");
        let target = d.join("New City.sc4");
        let temp = temp_path_beside(target.to_str().unwrap()).unwrap();
        fs::write(&temp, b"fresh").unwrap();
        assert!(finish_save(true, &temp, target.to_str().unwrap()));
        assert_eq!(fs::read(&target).unwrap(), b"fresh");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn missing_directory_falls_back() {
        assert!(temp_path_beside("/nonexistent_sc4_b0408_dir/City.sc4").is_none());
        assert!(temp_path_beside("City.sc4").is_none());
    }

    /// Behaviour: the commit used where a directory cannot be synced (Windows) writes the same file as the Unix commit and leaves no temp file.
    /// Why: that variant only ever runs on Windows in the shipped game, so it is run on every OS here.
    #[test]
    fn the_commit_without_directory_sync_gives_the_same_file() {
        let d = scratch("nosync");
        let mut results = Vec::new();
        for (tag, sync) in [("unix", sync_parent_dir as fn(&Path)), ("windows", no_parent_dir_sync as fn(&Path))] {
            let target = d.join(format!("{tag}.sc4"));
            fs::write(&target, b"old").unwrap();
            let temp = temp_path_beside(target.to_str().unwrap()).unwrap();
            fs::write(&temp, b"new city").unwrap();
            assert!(commit_save(true, &temp, target.to_str().unwrap(), sync));
            assert!(!Path::new(&temp).exists(), "{tag}: no temp file is left");
            results.push(fs::read(&target).unwrap());
        }
        assert_eq!(results[0], b"new city");
        assert_eq!(results[0], results[1]);
        let mut names: Vec<_> = fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        assert_eq!(names, vec![std::ffi::OsString::from("unix.sc4"), std::ffi::OsString::from("windows.sc4")]);
        let _ = fs::remove_dir_all(&d);
    }
}
