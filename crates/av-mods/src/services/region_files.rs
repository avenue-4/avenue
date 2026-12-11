//! The files of the open region, as a mod's long job may touch them. Every path is relative to one of two roots,
//! the region folder or the mod's staging folder ([`RegionRoot`]), and is refused unless it stays inside it:
//!
//! - lexically: no absolute path, drive, `..` or `.` component, NUL byte, backslash, `:` (an alternate data
//!   stream), Windows reserved device name (`CON`, `NUL`, `COM1`, ...) or name ending in a dot or a space;
//! - on disk: no component that is a symbolic link (each is checked with `symlink_metadata`, and the last one is
//!   opened with `O_NOFOLLOW` on Unix), and the resolved parent must still be under the root's canonical path.
//!
//! One read or write moves at most [`REGION_FILE_BYTES`] (or the smaller cap the service was made with). A write
//! goes to a new temporary file that is renamed over the target, so a reader never sees half of it.
//!
//! [`RegionFileService::backup`] copies the region's files under the staging folder's `.backups/<n>`, and
//! [`RegionFileService::restore`] puts them back. [`RegionFileService::commit_swap`] replaces the region's files
//! with a folder prepared in the staging folder: it takes a backup first and restores it if any move fails, so the
//! region is either fully the new one or still the old one.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

/// The most bytes one read or write may move.
pub const REGION_FILE_BYTES: u64 = 512 << 20;
/// The most bytes of a relative path.
const PATH_BYTES: usize = 1024;
/// The most bytes of one path component.
const COMPONENT_BYTES: usize = 255;
/// The folder of the staging root that holds the backups.
const BACKUPS: &str = ".backups";
/// The prefix of a temporary file a write fills before it is renamed over its target.
const TEMP_PREFIX: &str = ".avenue-tmp-";

/// The two folders a path may be relative to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionRoot {
    /// The open region's folder.
    Region,
    /// The mod's own staging folder, where it prepares new files.
    Staging,
}

/// A backup of the region's files, by number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BackupId(pub u32);

/// One entry of a listed folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub is_dir: bool,
    /// The size of a file; 0 for a folder.
    pub bytes: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum RegionFileError {
    #[error("the path {path:?} is refused: {why}")]
    BadPath { path: String, why: &'static str },
    #[error("the path {path:?} goes through a symbolic link")]
    Symlink { path: String },
    #[error("{bytes} bytes are over the cap of {cap}")]
    TooLarge { bytes: u64, cap: u64 },
    #[error("the root folder {0} is not a plain folder")]
    BadRoot(PathBuf),
    #[error("there is no backup {0:?}")]
    NoBackup(BackupId),
    #[error("{0}")]
    Io(#[from] io::Error),
}

/// Checks a relative path lexically (see the module) and gives its components.
///
/// # Errors
/// [`RegionFileError::BadPath`] naming the rule it breaks.
pub fn check_relative(path: &str) -> Result<Vec<&str>, RegionFileError> {
    let bad = |why| Err(RegionFileError::BadPath { path: path.to_owned(), why });
    if path.len() > PATH_BYTES {
        return bad("it is too long");
    }
    if path.contains('\0') {
        return bad("it holds a NUL byte");
    }
    if path.contains('\\') {
        return bad("it holds a backslash");
    }
    if path.contains(':') {
        return bad("it holds a colon");
    }
    if path.starts_with('/') || Path::new(path).is_absolute() {
        return bad("it is absolute");
    }
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" => return bad("it has an empty component"),
            "." | ".." => return bad("it has a relative component"),
            _ if part.len() > COMPONENT_BYTES => return bad("a component is too long"),
            _ if part.ends_with('.') || part.ends_with(' ') => return bad("a component ends in a dot or a space"),
            _ if is_reserved(part) => return bad("a component is a reserved device name"),
            _ => parts.push(part),
        }
    }
    if Path::new(path).components().any(|component| !matches!(component, Component::Normal(_))) {
        return bad("it has a component that is not a plain name");
    }
    Ok(parts)
}

/// Whether `name` is a Windows device name, with or without an extension, in any case.
fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    match stem.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => true,
        _ => {
            let (base, digit) = stem.split_at(stem.len().saturating_sub(1));
            matches!(base, "COM" | "LPT") && digit.chars().all(|c| c.is_ascii_digit() && c != '0')
        }
    }
}

/// The files of one region, as one mod may touch them.
#[derive(Debug)]
pub struct RegionFileService {
    region: PathBuf,
    staging: PathBuf,
    cap: u64,
}

impl RegionFileService {
    /// A service over the region folder `region` and the mod's staging folder `staging` (made if missing), each
    /// moving at most `cap` bytes (clamped to [`REGION_FILE_BYTES`]) per read or write.
    ///
    /// # Errors
    /// [`RegionFileError::BadRoot`] when a root is a symbolic link or not a folder.
    pub fn new(region: &Path, staging: &Path, cap: u64) -> Result<RegionFileService, RegionFileError> {
        fs::create_dir_all(staging)?;
        Ok(RegionFileService {
            region: plain_dir(region)?,
            staging: plain_dir(staging)?,
            cap: cap.min(REGION_FILE_BYTES),
        })
    }

    fn root(&self, root: RegionRoot) -> &Path {
        match root {
            RegionRoot::Region => &self.region,
            RegionRoot::Staging => &self.staging,
        }
    }

    /// The checked path of `path` under `root`: every existing component is a plain file or folder, and the
    /// resolved parent is under the root.
    fn resolve(&self, root: RegionRoot, path: &str) -> Result<PathBuf, RegionFileError> {
        let base = self.root(root);
        let mut full = base.to_path_buf();
        for part in check_relative(path)? {
            full.push(part);
            match fs::symlink_metadata(&full) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(RegionFileError::Symlink { path: path.to_owned() });
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        if let Some(parent) = full.parent().filter(|parent| parent.exists()) {
            if !parent.canonicalize()?.starts_with(base) {
                return Err(RegionFileError::BadPath { path: path.to_owned(), why: "it leaves its root" });
            }
        }
        Ok(full)
    }

    /// The checked path of the existing plain file `path`, for a reader the service does not own (the engine's
    /// city-file reader).
    ///
    /// # Errors
    /// A refused path, a link, or a path that is not a plain file.
    pub fn checked_file(&self, root: RegionRoot, path: &str) -> Result<PathBuf, RegionFileError> {
        let full = self.resolve(root, path)?;
        if !fs::symlink_metadata(&full)?.is_file() {
            return Err(RegionFileError::BadPath { path: path.to_owned(), why: "it is not a plain file" });
        }
        Ok(full)
    }

    /// The entries of the folder `dir` (`""` for the root), by name; symbolic links are left out.
    ///
    /// # Errors
    /// A refused path or a read error.
    pub fn list(&self, root: RegionRoot, dir: &str) -> Result<Vec<FileEntry>, RegionFileError> {
        let folder = if dir.is_empty() { self.root(root).to_path_buf() } else { self.resolve(root, dir)? };
        let mut entries = Vec::new();
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let meta = fs::symlink_metadata(entry.path())?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
            if meta.file_type().is_symlink() || name.starts_with(TEMP_PREFIX) {
                continue;
            }
            if root == RegionRoot::Staging && dir.is_empty() && name == BACKUPS {
                continue;
            }
            entries.push(FileEntry { name, is_dir: meta.is_dir(), bytes: if meta.is_dir() { 0 } else { meta.len() } });
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(entries)
    }

    /// The bytes of the file `path`.
    ///
    /// # Errors
    /// A refused path, a file over the cap, or a read error.
    pub fn read(&self, root: RegionRoot, path: &str) -> Result<Vec<u8>, RegionFileError> {
        let full = self.resolve(root, path)?;
        let file = open_no_follow(&full, OpenOptions::new().read(true))?;
        let bytes = file.metadata()?.len();
        if bytes > self.cap {
            return Err(RegionFileError::TooLarge { bytes, cap: self.cap });
        }
        let mut out = Vec::with_capacity(usize::try_from(bytes).unwrap_or(0));
        file.take(self.cap + 1).read_to_end(&mut out)?;
        let read = u64::try_from(out.len()).unwrap_or(u64::MAX);
        if read > self.cap {
            return Err(RegionFileError::TooLarge { bytes: read, cap: self.cap });
        }
        Ok(out)
    }

    /// Writes `bytes` as the file `path`, replacing it whole; its folders are made.
    ///
    /// # Errors
    /// A refused path, bytes over the cap, or a write error.
    pub fn write(&self, root: RegionRoot, path: &str, bytes: &[u8]) -> Result<(), RegionFileError> {
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if size > self.cap {
            return Err(RegionFileError::TooLarge { bytes: size, cap: self.cap });
        }
        let full = self.resolve(root, path)?;
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent)?;
            // A folder made just now is checked again: nothing may have linked it elsewhere meanwhile.
            self.resolve(root, path)?;
        }
        write_atomic(&full, bytes)
    }

    /// Renames the file or folder `from` to `to`, both under `root`.
    ///
    /// # Errors
    /// A refused path or a rename error.
    pub fn rename(&self, root: RegionRoot, from: &str, to: &str) -> Result<(), RegionFileError> {
        let (from, to) = (self.resolve(root, from)?, self.resolve(root, to)?);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(from, to)?;
        Ok(())
    }

    /// Removes the file `path` (or an empty folder).
    ///
    /// # Errors
    /// A refused path or a remove error.
    pub fn remove(&self, root: RegionRoot, path: &str) -> Result<(), RegionFileError> {
        let full = self.resolve(root, path)?;
        if fs::symlink_metadata(&full)?.is_dir() {
            fs::remove_dir(full)?
        } else {
            fs::remove_file(full)?
        }
        Ok(())
    }

    fn backup_dir(&self, id: BackupId) -> PathBuf {
        self.staging.join(BACKUPS).join(id.0.to_string())
    }

    /// Copies every file of the region under a new backup; its number.
    ///
    /// # Errors
    /// A copy error, or a symbolic link inside the region.
    pub fn backup(&self) -> Result<BackupId, RegionFileError> {
        let folder = self.staging.join(BACKUPS);
        fs::create_dir_all(&folder)?;
        let next = fs::read_dir(&folder)?
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok())
            .max()
            .map_or(1, |last| last.saturating_add(1));
        let id = BackupId(next);
        let target = self.backup_dir(id);
        fs::create_dir(&target)?;
        copy_tree(&self.region, &target)?;
        Ok(id)
    }

    /// Puts the region back as backup `id` had it: every file of the region is removed, then the backup's copied
    /// in. The backup is kept.
    ///
    /// # Errors
    /// [`RegionFileError::NoBackup`] for an unknown number, or a copy error.
    pub fn restore(&self, id: BackupId) -> Result<(), RegionFileError> {
        let source = self.backup_dir(id);
        if !fs::symlink_metadata(&source).is_ok_and(|meta| meta.is_dir()) {
            return Err(RegionFileError::NoBackup(id));
        }
        clear_tree(&self.region)?;
        copy_tree(&source, &self.region)
    }

    /// Replaces the region's files with the folder `prepared` of the staging folder: a backup is taken, the
    /// region is cleared and the prepared files are moved in. If any step fails the backup is restored and the
    /// error returned; on success the backup's number is returned, so the swap can be undone.
    ///
    /// # Errors
    /// A refused path, a prepared folder that is not a plain folder, or the error that stopped the swap.
    pub fn commit_swap(&self, prepared: &str) -> Result<BackupId, RegionFileError> {
        let source = self.resolve(RegionRoot::Staging, prepared)?;
        if prepared.split('/').next() == Some(BACKUPS) || !fs::symlink_metadata(&source)?.is_dir() {
            return Err(RegionFileError::BadPath { path: prepared.to_owned(), why: "it is not a prepared folder" });
        }
        // Checked before anything moves: a link inside the prepared folder refuses the whole swap.
        check_tree(&source)?;
        let backup = self.backup()?;
        let swapped = clear_tree(&self.region).and_then(|()| move_tree(&source, &self.region));
        match swapped {
            Ok(()) => Ok(backup),
            Err(error) => {
                self.restore(backup)?;
                Err(error)
            }
        }
    }
}

/// The canonical path of `dir`, which must be a folder and not a symbolic link.
fn plain_dir(dir: &Path) -> Result<PathBuf, RegionFileError> {
    let meta = fs::symlink_metadata(dir).map_err(|_| RegionFileError::BadRoot(dir.to_path_buf()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(RegionFileError::BadRoot(dir.to_path_buf()));
    }
    Ok(dir.canonicalize()?)
}

/// Opens `path` without following a symbolic link in its last component.
fn open_no_follow(path: &Path, options: &mut OpenOptions) -> Result<File, RegionFileError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT: open a link itself, which the check below then refuses.
        options.custom_flags(0x0020_0000);
    }
    let file = options.open(path).map_err(|error| {
        if fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
            RegionFileError::Symlink { path: path.display().to_string() }
        } else {
            error.into()
        }
    })?;
    if file.metadata()?.file_type().is_symlink() {
        return Err(RegionFileError::Symlink { path: path.display().to_string() });
    }
    Ok(file)
}

/// Writes `bytes` to a new temporary file beside `target`, flushes it and renames it over `target`.
fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), RegionFileError> {
    let name = target.file_name().and_then(|name| name.to_str()).unwrap_or("file");
    let temp = target.with_file_name(format!("{TEMP_PREFIX}{}-{name}", std::process::id()));
    let written = (|| {
        let mut file = open_no_follow(&temp, OpenOptions::new().write(true).create_new(true))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temp, target)?;
        Ok(())
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

/// Refuses a tree holding a symbolic link.
fn check_tree(dir: &Path) -> Result<(), RegionFileError> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            return Err(RegionFileError::Symlink { path: path.display().to_string() });
        }
        if meta.is_dir() {
            check_tree(&path)?;
        }
    }
    Ok(())
}

/// Copies every file and folder of `from` into `to` (which exists); a symbolic link stops the copy.
fn copy_tree(from: &Path, to: &Path) -> Result<(), RegionFileError> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        let meta = fs::symlink_metadata(&source)?;
        if meta.file_type().is_symlink() {
            return Err(RegionFileError::Symlink { path: source.display().to_string() });
        }
        if meta.is_dir() {
            fs::create_dir_all(&target)?;
            copy_tree(&source, &target)?;
        } else {
            fs::copy(&source, &target)?;
        }
    }
    Ok(())
}

/// Moves every entry of `from` into `to`.
fn move_tree(from: &Path, to: &Path) -> Result<(), RegionFileError> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        fs::rename(entry.path(), to.join(entry.file_name()))?;
    }
    Ok(())
}

/// Removes everything inside `dir`, keeping `dir`. A link is removed as a link, never followed.
fn clear_tree(dir: &Path) -> Result<(), RegionFileError> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if fs::symlink_metadata(&path)?.is_dir() { fs::remove_dir_all(path)? } else { fs::remove_file(path)? }
    }
    Ok(())
}

#[cfg(test)]
#[path = "region_files_tests.rs"]
mod tests;
