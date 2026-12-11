//! This exists only in Avenue. Backups of a region folder, offered before the player works on it with a mod whose
//! saves the original game may not read (`[compatibility] breaks_original_saves`).
//!
//! A backup is a plain copy of the region folder in `RegionBackups/<region>-<stamp>/`, beside `Regions/` so the game
//! never lists it as a region. It is written into a `.tmp` folder first and renamed when every file is on disk, so an
//! interrupted copy never looks like a backup. Links to folders are not followed (they can loop); a link to a file is
//! copied as the file it names.
//!
//! [`CompatGate`] decides when to ask, to copy or only to tell, from the player's [`CompatBackupPolicy`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The folder of the backups, in the user's data folder.
pub const BACKUPS_FOLDER: &str = "RegionBackups";

/// Free space a backup leaves untouched beyond the region's own size.
const SPACE_MARGIN: u64 = 16 * 1024 * 1024;

// ---- The policy ----------------------------------------------------------------------------------------------------

/// What the player wants done with a region while a mod that breaks original saves is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CompatBackupPolicy {
    /// Ask each time a region is first opened in a session. Nothing is copied unasked.
    #[default]
    Ask,
    /// Copy the region once per session, and say so.
    Always,
    /// Never copy; say once per region that the saves may not open in the original game.
    Never,
}

impl CompatBackupPolicy {
    /// Every policy, in the order of the setting's options.
    pub const ALL: [Self; 3] = [Self::Ask, Self::Always, Self::Never];

    /// The name the setting and the HUD use.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Always => "always",
            Self::Never => "never",
        }
    }

    /// The words the options window shows.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask",
            Self::Always => "Always",
            Self::Never => "Never",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|policy| policy.name() == name)
    }

    /// The position in [`Self::ALL`], the value a choice setting stores.
    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|policy| *policy == self).unwrap_or(0)
    }

    #[must_use]
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }
}

/// What to do about a region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionStep {
    /// Nothing: no such mod is on, or the player was already told about this region.
    Quiet,
    /// Ask the player.
    Prompt,
    /// Copy the region now.
    Backup,
    /// Tell the player, without asking.
    Notice,
}

/// What this session already settled, per region folder.
#[derive(Debug, Default)]
pub struct CompatGate {
    /// The mods the player has been told about (and has gone on with).
    acknowledged: HashMap<PathBuf, BTreeSet<String>>,
    /// The regions copied this session.
    backed_up: HashSet<PathBuf>,
    /// The region whose question the player cancelled, until another region is looked at.
    declined: Option<PathBuf>,
}

impl CompatGate {
    /// What opening `region` calls for with these mods on. A cancelled question is not repeated while the player
    /// stays on that region; [`Self::on_entry`] asks again.
    pub fn on_region(&mut self, policy: CompatBackupPolicy, region: &Path, mods: &[String]) -> RegionStep {
        if self.declined.as_deref().is_some_and(|declined| declined != region) {
            self.declined = None;
        }
        if self.declined.is_some() {
            return RegionStep::Quiet;
        }
        self.step(policy, region, mods)
    }

    /// What entering a city of `region` calls for: as [`Self::on_region`], but a cancelled question is asked again.
    pub fn on_entry(&mut self, policy: CompatBackupPolicy, region: &Path, mods: &[String]) -> RegionStep {
        self.declined = None;
        self.step(policy, region, mods)
    }

    /// Whether nothing is left to say about `region` with these mods on.
    #[must_use]
    pub fn settled(&self, region: &Path, mods: &[String]) -> bool {
        let told = self.acknowledged.get(region);
        mods.iter().all(|name| told.is_some_and(|told| told.contains(name)))
    }

    fn step(&mut self, policy: CompatBackupPolicy, region: &Path, mods: &[String]) -> RegionStep {
        if self.settled(region, mods) {
            return RegionStep::Quiet;
        }
        match policy {
            CompatBackupPolicy::Ask => RegionStep::Prompt,
            CompatBackupPolicy::Always if !self.backed_up.contains(region) => RegionStep::Backup,
            CompatBackupPolicy::Always => {
                self.acknowledge(region, mods);
                RegionStep::Quiet
            }
            CompatBackupPolicy::Never => {
                self.acknowledge(region, mods);
                RegionStep::Notice
            }
        }
    }

    /// The player goes on with this region and these mods.
    pub fn acknowledge(&mut self, region: &Path, mods: &[String]) {
        self.acknowledged.entry(region.to_path_buf()).or_default().extend(mods.iter().cloned());
    }

    /// The player cancelled the question about `region`.
    pub fn decline(&mut self, region: &Path) {
        self.declined = Some(region.to_path_buf());
    }

    /// A backup of `region` was made.
    pub fn record_backup(&mut self, region: &Path) {
        self.backed_up.insert(region.to_path_buf());
    }
}

// ---- The mods ------------------------------------------------------------------------------------------------------

/// The names of the loaded mods that declare `breaks_original_saves`, but for the size-bound ones (a manifest's
/// `breaks_original_saves = "beyond-original-size"`, or a mod the game declares so): they break only the saves of
/// cities larger than the original's, and a region they turn into one larger city is backed up once by the conversion
/// itself, so opening the region never asks for (or makes) another backup.
#[must_use]
pub fn active_save_breaking_mods(mods: &av_mods::Mods) -> Vec<String> {
    mods.rows()
        .into_iter()
        .filter(|row| row.breaks_original_saves && matches!(row.status, av_mods::ModStatus::Loaded(_)))
        .filter(|row| !mods.stamps_only_beyond_original_size(row.id.as_str()))
        .map(|row| row.name)
        .collect()
}

// ---- Sizes ---------------------------------------------------------------------------------------------------------

/// Files that are not part of a region: scratch files of editors and of the operating system.
fn is_temporary(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy().to_ascii_lowercase();
    Path::new(&name).extension().is_some_and(|ext| ext == "tmp")
        || name.starts_with('~')
        || name.ends_with('~')
        || name == ".ds_store"
        || name == "thumbs.db"
}

/// One thing of a region folder: a folder or a file, with its path under the region, the file's length and when it
/// was last written.
struct Entry {
    relative: PathBuf,
    is_dir: bool,
    len: u64,
    modified: Option<SystemTime>,
}

/// Everything a backup of `root` holds, folders before what they contain.
fn walk(root: &Path) -> io::Result<Vec<Entry>> {
    if !fs::metadata(root)?.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotADirectory, format!("{} is not a folder", root.display())));
    }
    let mut entries = Vec::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        for found in fs::read_dir(root.join(&folder))? {
            let found = found?;
            if is_temporary(&found.file_name()) {
                continue;
            }
            let relative = folder.join(found.file_name());
            let kind = found.file_type()?;
            if kind.is_dir() {
                entries.push(Entry { relative: relative.clone(), is_dir: true, len: 0, modified: None });
                folders.push(relative);
                continue;
            }
            // Follows a link to see what it names: folders (and links to nothing) are left out.
            match fs::metadata(found.path()) {
                Ok(meta) if meta.is_file() => {
                    entries.push(Entry { relative, is_dir: false, len: meta.len(), modified: meta.modified().ok() });
                }
                Ok(_) => {}
                Err(_) if kind.is_symlink() => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(entries)
}

/// Whether the backup folder `backup` still holds exactly what the region folder `region_dir` holds: the same
/// folders and files under the same paths, each file with the same length and last-written time (a backup keeps
/// each file's time). The region's file named `ignoring` (a note written into the region after the copy) is left
/// out of the comparison, as are the scratch files a backup never copies. Anything that cannot be read is a
/// difference: a backup is only trusted when it is known to match.
#[must_use]
pub fn holds_the_same_files(backup: &Path, region_dir: &Path, ignoring: &str) -> bool {
    let listing = |root: &Path| -> io::Result<BTreeMap<PathBuf, (bool, u64, Option<SystemTime>)>> {
        Ok(walk(root)?
            .into_iter()
            .filter(|entry| entry.relative.as_os_str() != ignoring)
            .map(|entry| (entry.relative, (entry.is_dir, entry.len, entry.modified)))
            .collect())
    };
    match (listing(backup), listing(region_dir)) {
        (Ok(backup), Ok(region)) => backup == region,
        _ => false,
    }
}

/// The bytes a backup of the folder `path` takes: the length of every file it would copy.
///
/// # Errors
/// When `path` is not a folder or something in it cannot be read.
pub fn dir_size_bytes(path: &Path) -> io::Result<u64> {
    Ok(walk(path)?.iter().map(|entry| entry.len).sum())
}

/// A size for people: `512 B`, `3.0 KB`, `42.5 MB`, `1.84 GB` (units of 1024).
#[must_use]
pub fn format_byte_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    #[expect(clippy::cast_precision_loss, reason = "shown with two decimals at most")]
    let mut value = bytes as f64 / 1024.0;
    for unit in ["KB", "MB"] {
        // What would round to 1024.0 is shown in the next unit.
        if value < 1023.95 {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.0;
    }
    format!("{value:.2} GB")
}

// ---- Free space ----------------------------------------------------------------------------------------------------

/// The bytes free for the user on the volume of `path` (which must exist); `None` when the system does not say.
#[cfg(unix)]
#[must_use]
pub fn free_space_bytes(path: &Path) -> Option<u64> {
    let output = std::process::Command::new("df").arg("-Pk").arg(path).output().ok()?;
    if !output.status.success() {
        return None;
    }
    parse_df(&String::from_utf8_lossy(&output.stdout))
}

/// The available bytes of the POSIX `df -Pk` report: the number before the use percentage (the file system's name
/// may contain spaces).
#[cfg(unix)]
fn parse_df(report: &str) -> Option<u64> {
    let fields: Vec<&str> = report.lines().nth(1)?.split_whitespace().collect();
    let percent = fields.iter().position(|field| field.ends_with('%'))?;
    fields.get(percent.checked_sub(1)?)?.parse::<u64>().ok()?.checked_mul(1024)
}

/// The bytes free for the user on the volume of `path` (which must exist); `None` when the system does not say.
#[cfg(windows)]
#[must_use]
pub fn free_space_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(directory: *const u16, available: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    }

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut available = 0;
    // SAFETY: `wide` is NUL-terminated and outlives the call, `available` is writable, and the unused outputs are
    // allowed to be null.
    let ok =
        unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &raw mut available, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(available)
}

/// Refuses a copy of `needed` bytes that would not fit in `free`; an unknown free space is let through, and the copy
/// itself reports a full disk.
fn check_space(needed: u64, free: Option<u64>) -> io::Result<()> {
    match free {
        Some(free) if free < needed.saturating_add(SPACE_MARGIN) => Err(io::Error::new(
            io::ErrorKind::StorageFull,
            format!(
                "not enough free space: the backup needs {} and the disk has {}",
                format_byte_size(needed),
                format_byte_size(free)
            ),
        )),
        _ => Ok(()),
    }
}

// ---- The copy ------------------------------------------------------------------------------------------------------

/// The local date and time now, `YYYYMMDD-HHMMSS`.
#[must_use]
pub fn timestamp() -> String {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs().cast_signed());
    let tm = framework::os::localtime(seconds).unwrap_or_default();
    format!("{:04}{:02}{:02}-{:02}{:02}{:02}", tm.year + 1900, tm.mon + 1, tm.mday, tm.hour, tm.min, tm.sec)
}

/// Copies the region folder `region_dir` to `backups_root/<region>-<stamp>/` and returns that folder. An existing
/// backup is never written over: a second one with the same stamp gets a number.
///
/// # Errors
/// When the region cannot be read, the backups folder is inside the region, the disk has too little room, or a file
/// cannot be written. Nothing named like a backup is left behind.
pub fn backup_region_dir(region_dir: &Path, backups_root: &Path, stamp: &str) -> io::Result<PathBuf> {
    backup_region_dir_with(region_dir, backups_root, stamp, copy_entries)
}

/// [`backup_region_dir`] with the copy step passed in, so a copy that fails half-way can be tested on any account.
fn backup_region_dir_with(
    region_dir: &Path,
    backups_root: &Path,
    stamp: &str,
    copy: impl FnOnce(&Path, &Path, &[Entry]) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let entries = walk(region_dir)?;
    let name = region_dir
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the region folder has no name"))?
        .to_string_lossy()
        .into_owned();
    fs::create_dir_all(backups_root)?;
    if fs::canonicalize(backups_root)?.starts_with(fs::canonicalize(region_dir)?) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "the backups folder is inside the region"));
    }
    check_space(entries.iter().map(|entry| entry.len).sum(), free_space_bytes(backups_root))?;

    let base = format!("{name}-{stamp}");
    let mut folder = backups_root.join(&base);
    let mut number = 1;
    while folder.exists() || partial_of(&folder).exists() {
        number += 1;
        folder = backups_root.join(format!("{base}-{number}"));
    }
    let partial = partial_of(&folder);
    let copied = copy(region_dir, &partial, &entries).and_then(|()| fs::rename(&partial, &folder));
    if let Err(error) = copied {
        // The partial copy is ours; if it cannot be removed it still does not pass for a backup.
        let _ = fs::remove_dir_all(&partial);
        return Err(error);
    }
    Ok(folder)
}

/// Where a backup is written before it is complete.
fn partial_of(folder: &Path) -> PathBuf {
    let mut name = folder.as_os_str().to_owned();
    name.push(".tmp");
    PathBuf::from(name)
}

fn copy_entries(from: &Path, to: &Path, entries: &[Entry]) -> io::Result<()> {
    fs::create_dir(to)?;
    for entry in entries {
        let target = to.join(&entry.relative);
        if entry.is_dir {
            fs::create_dir(&target)?;
            continue;
        }
        let mut source = fs::File::open(from.join(&entry.relative))?;
        let mut copy = fs::File::create_new(&target)?;
        let written = io::copy(&mut source, &mut copy)?;
        if written != entry.len {
            return Err(io::Error::other(format!("{} changed while it was copied", entry.relative.display())));
        }
        // The region screen shows when a city was last played from its file's time.
        if let Ok(modified) = source.metadata().and_then(|meta| meta.modified()) {
            copy.set_modified(modified)?;
        }
        copy.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, run_inline};
    use avenue_mod_api::{API, Hooks, NativeMod, Registrar};

    use super::*;

    /// A region folder with two cities, a subfolder and the scratch files a backup leaves out.
    fn region(root: &Path) -> PathBuf {
        let dir = root.join("Regions").join("Timbuktu");
        fs::create_dir_all(dir.join("extra")).unwrap();
        fs::write(dir.join("City - One.sc4"), vec![1; 3000]).unwrap();
        fs::write(dir.join("City - Two.sc4"), vec![2; 500]).unwrap();
        fs::write(dir.join("extra").join("note.txt"), b"hello").unwrap();
        fs::write(dir.join("save.tmp"), vec![9; 100]).unwrap();
        fs::write(dir.join(".DS_Store"), vec![9; 100]).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn the_size_counts_every_file_but_the_scratch_ones() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(dir_size_bytes(&region(root.path())).unwrap(), 3505);
        assert_eq!(dir_size_bytes(&root.path().join("nowhere")).unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn sizes_read_in_the_unit_that_fits() {
        assert_eq!(format_byte_size(0), "0 B");
        assert_eq!(format_byte_size(1023), "1023 B");
        assert_eq!(format_byte_size(1024), "1.0 KB");
        assert_eq!(format_byte_size(1536), "1.5 KB");
        assert_eq!(format_byte_size(44_564_480), "42.5 MB");
        assert_eq!(format_byte_size(1_048_575), "1.0 MB");
        assert_eq!(format_byte_size(1_975_684_956), "1.84 GB");
        assert_eq!(format_byte_size(1024 * 1024 * 1024 - 1), "1.00 GB");
    }

    #[test]
    fn a_backup_is_a_complete_copy_beside_the_regions() {
        let root = tempfile::tempdir().unwrap();
        let source = region(root.path());
        let backups = root.path().join(BACKUPS_FOLDER);
        let made = backup_region_dir(&source, &backups, "20260102-030405").unwrap();
        assert_eq!(made, backups.join("Timbuktu-20260102-030405"));
        assert_eq!(names(&made), ["City - One.sc4", "City - Two.sc4", "extra"]);
        assert_eq!(fs::read(made.join("City - One.sc4")).unwrap(), vec![1; 3000]);
        assert_eq!(fs::read(made.join("extra").join("note.txt")).unwrap(), b"hello");
        assert_eq!(names(&backups), ["Timbuktu-20260102-030405"], "no partial folder is left");
        assert_eq!(dir_size_bytes(&made).unwrap(), dir_size_bytes(&source).unwrap());
        let again = backup_region_dir(&source, &backups, "20260102-030405").unwrap();
        assert_eq!(again, backups.join("Timbuktu-20260102-030405-2"), "an existing backup is kept");
    }

    #[test]
    fn a_missing_region_is_an_error_and_leaves_nothing() {
        let root = tempfile::tempdir().unwrap();
        let backups = root.path().join(BACKUPS_FOLDER);
        let error = backup_region_dir(&root.path().join("Regions").join("Gone"), &backups, "s").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(!backups.exists());
    }

    #[test]
    fn a_backups_folder_inside_the_region_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let source = region(root.path());
        let error = backup_region_dir(&source, &source.join("backups"), "s").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    /// Behaviour: a copy that dies half-way leaves no backup and no partial folder, and the error is passed on.
    /// Why: a half-written folder must never pass for a backup; the failure is injected so it does not depend on
    /// file permissions (a user that reads anything cannot be made to fail through them).
    #[test]
    fn a_failed_copy_leaves_no_backup_and_no_partial_folder() {
        let root = tempfile::tempdir().unwrap();
        let source = region(root.path());
        let backups = root.path().join(BACKUPS_FOLDER);
        let dying = |from: &Path, to: &Path, entries: &[Entry]| -> io::Result<()> {
            fs::create_dir(to)?;
            let first = entries.iter().find(|entry| !entry.is_dir).expect("the region has files");
            fs::copy(from.join(&first.relative), to.join(&first.relative))?;
            Err(io::Error::other("disk gone"))
        };
        let error = backup_region_dir_with(&source, &backups, "s", dying).unwrap_err();
        assert_eq!(error.to_string(), "disk gone");
        assert!(names(&backups).is_empty(), "{:?}", names(&backups));
    }

    #[cfg(unix)]
    #[test]
    fn links_to_folders_are_not_followed_and_links_to_files_are_copied() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let source = region(root.path());
        symlink(&source, source.join("loop")).unwrap();
        symlink(source.join("City - Two.sc4"), source.join("linked.sc4")).unwrap();
        symlink(source.join("nothing"), source.join("dangling")).unwrap();
        assert_eq!(dir_size_bytes(&source).unwrap(), 4005);
        let made = backup_region_dir(&source, &root.path().join(BACKUPS_FOLDER), "s").unwrap();
        assert_eq!(names(&made), ["City - One.sc4", "City - Two.sc4", "extra", "linked.sc4"]);
        assert!(!fs::symlink_metadata(made.join("linked.sc4")).unwrap().is_symlink());
    }

    #[test]
    fn a_copy_that_does_not_fit_is_refused() {
        assert!(check_space(10, None).is_ok());
        assert!(check_space(10, Some(10 + SPACE_MARGIN)).is_ok());
        let error = check_space(10, Some(9 + SPACE_MARGIN)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::StorageFull);
        assert!(free_space_bytes(&std::env::temp_dir()).is_some_and(|free| free > 0));
    }

    #[cfg(unix)]
    #[test]
    fn the_free_space_is_read_from_the_df_report() {
        let report = "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                      map auto home 100 60 40 60% /System/Volumes/Data/home\n";
        assert_eq!(parse_df(report), Some(40 * 1024));
        assert_eq!(parse_df("nothing"), None);
    }

    #[test]
    fn stamps_are_dates_and_times() {
        let stamp = timestamp();
        assert_eq!(stamp.len(), 15, "{stamp}");
        assert!(stamp.chars().enumerate().all(|(i, c)| if i == 8 { c == '-' } else { c.is_ascii_digit() }), "{stamp}");
    }

    #[test]
    fn the_policy_is_ask_unless_told_otherwise() {
        assert_eq!(CompatBackupPolicy::default(), CompatBackupPolicy::Ask);
        for policy in CompatBackupPolicy::ALL {
            assert_eq!(CompatBackupPolicy::from_name(policy.name()), Some(policy));
            assert_eq!(CompatBackupPolicy::from_index(policy.index()), Some(policy));
        }
        assert_eq!(CompatBackupPolicy::from_name("sometimes"), None);
        assert_eq!(CompatBackupPolicy::from_index(3), None);
    }

    fn mods(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn without_a_breaking_mod_every_policy_is_quiet() {
        for policy in CompatBackupPolicy::ALL {
            assert_eq!(CompatGate::default().on_region(policy, Path::new("a"), &[]), RegionStep::Quiet);
        }
    }

    #[test]
    fn ask_prompts_until_the_player_goes_on() {
        use CompatBackupPolicy::Ask;
        let (a, b, on) = (Path::new("a"), Path::new("b"), mods(&["Zones"]));
        let mut gate = CompatGate::default();
        assert_eq!(gate.on_region(Ask, a, &on), RegionStep::Prompt);
        assert_eq!(gate.on_region(Ask, a, &on), RegionStep::Prompt, "unanswered");
        gate.decline(a);
        assert_eq!(gate.on_region(Ask, a, &on), RegionStep::Quiet, "cancelled: not repeated at once");
        assert_eq!(gate.on_entry(Ask, a, &on), RegionStep::Prompt, "entering a city asks again");
        gate.decline(a);
        assert_eq!(gate.on_region(Ask, b, &on), RegionStep::Prompt);
        assert_eq!(gate.on_region(Ask, a, &on), RegionStep::Prompt, "coming back asks again");
        gate.acknowledge(a, &on);
        assert_eq!(gate.on_region(Ask, a, &on), RegionStep::Quiet);
        assert_eq!(gate.on_entry(Ask, a, &on), RegionStep::Quiet);
        assert_eq!(gate.on_region(Ask, a, &mods(&["Zones", "Roads"])), RegionStep::Prompt, "another mod");
    }

    #[test]
    fn always_copies_each_region_once_a_session() {
        use CompatBackupPolicy::Always;
        let (a, on) = (Path::new("a"), mods(&["Zones"]));
        let mut gate = CompatGate::default();
        assert_eq!(gate.on_region(Always, a, &on), RegionStep::Backup);
        gate.record_backup(a);
        gate.acknowledge(a, &on);
        assert_eq!(gate.on_entry(Always, a, &on), RegionStep::Quiet);
        assert_eq!(gate.on_region(Always, a, &mods(&["Zones", "Roads"])), RegionStep::Quiet, "one copy a session");
        assert_eq!(gate.on_region(Always, Path::new("b"), &on), RegionStep::Backup);
    }

    #[test]
    fn never_tells_once_per_region() {
        use CompatBackupPolicy::Never;
        let (a, on) = (Path::new("a"), mods(&["Zones"]));
        let mut gate = CompatGate::default();
        assert_eq!(gate.on_region(Never, a, &on), RegionStep::Notice);
        assert_eq!(gate.on_region(Never, a, &on), RegionStep::Quiet);
        assert_eq!(gate.on_entry(Never, a, &on), RegionStep::Quiet);
        assert_eq!(gate.on_region(Never, Path::new("b"), &on), RegionStep::Notice);
    }

    struct Idle;

    impl Hooks for Idle {
        fn register(&self, _r: &mut dyn Registrar) {}
    }

    fn entry() -> NativeMod {
        NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Idle) } }
    }

    #[test]
    fn only_loaded_mods_that_break_saves_are_listed() {
        const BREAKING: &str = "id = \"zones\"\nname = \"More Zones\"\nversion = \"1.0.0\"\napi = \"1.0\"\n\
                                kind = \"native\"\n[native]\nbuild = \"test\"\n\
                                [compatibility]\nbreaks_original_saves = true\n";
        const OFF: &str = "id = \"off\"\nname = \"Off\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n\
                           [native]\nbuild = \"test\"\n[compatibility]\nbreaks_original_saves = true\n";
        const SAFE: &str = "id = \"safe\"\nname = \"Safe\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n\
                            [native]\nbuild = \"test\"\n";
        let root = tempfile::tempdir().unwrap();
        let paths = ModPaths { mods_dir: root.path().join("mods"), settings_dir: root.path().join("settings") };
        fs::create_dir_all(&paths.mods_dir).unwrap();
        fs::create_dir_all(&paths.settings_dir).unwrap();
        let mut choices = Choices::default();
        for (id, enabled) in [("zones", true), ("off", false), ("safe", true)] {
            choices.set_enabled(ModId::new(id).unwrap(), enabled);
            choices.set_trusted(format!("{id}@1.0.0"), true);
        }
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).unwrap();
        let loaded = Mods::load(LoadOptions {
            paths: Some(paths),
            linked: [BREAKING, OFF, SAFE].map(|manifest| Linked { locales: &[], manifest, entry }).into(),
            build: "test".to_owned(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        assert_eq!(active_save_breaking_mods(&loaded), ["More Zones"]);
    }

    /// A mod whose own manifest says it breaks only the saves of cities beyond the original's size is size-bound
    /// with no declaration by the game: opening a region never asks about it.
    #[test]
    fn a_manifest_beyond_the_original_size_is_size_bound() {
        const SIZED: &str = "id = \"sized\"\nname = \"Sized\"\nversion = \"1.0.0\"\napi = \"1.1\"\n\
                             kind = \"native\"\n[native]\nbuild = \"test\"\n\
                             [compatibility]\nbreaks_original_saves = \"beyond-original-size\"\n";
        const BREAKING: &str = "id = \"zones\"\nname = \"More Zones\"\nversion = \"1.0.0\"\napi = \"1.0\"\n\
                                kind = \"native\"\n[native]\nbuild = \"test\"\n\
                                [compatibility]\nbreaks_original_saves = true\n";
        let root = tempfile::tempdir().unwrap();
        let paths = ModPaths { mods_dir: root.path().join("mods"), settings_dir: root.path().join("settings") };
        fs::create_dir_all(&paths.mods_dir).unwrap();
        fs::create_dir_all(&paths.settings_dir).unwrap();
        let mut choices = Choices::default();
        for id in ["sized", "zones"] {
            choices.set_enabled(ModId::new(id).unwrap(), true);
            choices.set_trusted(format!("{id}@1.0.0"), true);
        }
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).unwrap();
        let loaded = Mods::load(LoadOptions {
            paths: Some(paths),
            linked: [SIZED, BREAKING].map(|manifest| Linked { locales: &[], manifest, entry }).into(),
            build: "test".to_owned(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        assert_eq!(loaded.load_order().len(), 2, "both run");
        assert_eq!(active_save_breaking_mods(&loaded), ["More Zones"]);
    }
}
