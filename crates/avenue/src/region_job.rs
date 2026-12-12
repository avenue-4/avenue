//! This exists only in Avenue. The host side of region jobs ([`avenue_mod_api::region_job`]): reading a region folder
//! into a job's snapshot and writing a job's files as a region folder, for [`av_mods::site::pump_region_jobs`].
//!
//! - The regions folder is `AVENUE_REGIONS` when set (a script or a test points it at a folder of its own), else the
//!   game's `Regions/`. Every folder a job names is a bare name inside it.
//! - A pack reads every plain file of the source folder, refuses a link, and refuses a folder over the region job input
//!   bound ([`REGION_JOB_INPUT_BYTES`]) from its files' sizes, before reading any. For every city save (`.sc4`) it can
//!   read whole, the snapshot also carries the city's surface network cells ([`network_cells`]); a file that is no
//!   game save gets no entry.
//! - A publish checks the files ([`check_files`]), writes them into a fresh staging folder under
//!   `RegionBackups/.staging` (beside `Regions/`, where the game never looks for regions), then moves it into place in
//!   one rename. An existing target is first copied to `RegionBackups/<out>-<stamp>` ([`backup_region_dir`]) and moved
//!   aside; if the staged folder cannot take its place, the old one is moved back. The region is either fully the new
//!   folder or still the old one.

use std::cell::OnceCell;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use av_mods::REGION_JOB_INPUT_BYTES;
use av_mods::site::{RegionJobHost, RegionJobReport};
use avenue_mod_api::region_job::{
    CityNetworkCells, RegionFile, RegionJobOutput, RegionSnapshot, check_files, check_folder_name,
};

use crate::region_backup::{BACKUPS_FOLDER, backup_region_dir, timestamp};

/// The environment variable that names the regions folder region jobs read and write.
pub const REGIONS_ENV: &str = "AVENUE_REGIONS";

/// The folder of [`BACKUPS_FOLDER`] that holds the staged and the set-aside folders of a publish.
const STAGING: &str = ".staging";

/// Numbers the staging folders of this process.
static NEXT_STAGE: AtomicU32 = AtomicU32::new(1);

/// The regions folder: `AVENUE_REGIONS`, else the game's; `None` when neither is known (no game booted, no variable).
fn regions_root() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(REGIONS_ENV).filter(|dir| !dir.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let dir = crate::sl::sc4().map(|app| app.get_regions_directory())?;
    (!dir.is_empty()).then(|| PathBuf::from(dir))
}

/// Where the backups of a regions folder go: `RegionBackups/` beside it.
fn backups_of(regions: &Path) -> PathBuf {
    regions.parent().unwrap_or(regions).join(BACKUPS_FOLDER)
}

/// A fresh path in `staging` for `name`.
fn fresh(staging: &Path, name: &str) -> PathBuf {
    loop {
        let n = NEXT_STAGE.fetch_add(1, Ordering::Relaxed);
        let path = staging.join(format!("{name}-{}-{n}", std::process::id()));
        if fs::symlink_metadata(&path).is_err() {
            return path;
        }
    }
}

/// A plain file found under a folder: its `/` separated path from the folder, where it is, and its size.
struct Found {
    relative: String,
    path: PathBuf,
    len: u64,
}

/// Every plain file under `dir`; a link or a name that is not UTF-8 is refused.
fn walk(dir: &Path, prefix: &str, found: &mut Vec<Found>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("{} cannot be read: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("{} cannot be read: {e}", dir.display()))?;
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(|| format!("{name:?} in {} is not UTF-8", dir.display()))?;
        let relative = if prefix.is_empty() { name.to_owned() } else { format!("{prefix}/{name}") };
        let meta = entry.metadata().map_err(|e| format!("{relative} cannot be read: {e}"))?;
        if meta.file_type().is_symlink() {
            return Err(format!("{relative} is a link; a region job reads no link"));
        }
        if meta.is_dir() {
            walk(&entry.path(), &relative, found)?;
        } else {
            found.push(Found { relative, path: entry.path(), len: meta.len() });
        }
    }
    Ok(())
}

/// Writes `files` into the new folder `stage`.
fn write_stage(stage: &Path, files: &[RegionFile]) -> io::Result<()> {
    fs::create_dir(stage)?;
    for file in files {
        let path = file.path.split('/').fold(stage.to_path_buf(), |path, part| path.join(part));
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut written = fs::File::create_new(&path)?;
        written.write_all(&file.bytes)?;
        written.sync_all()?;
    }
    Ok(())
}

/// The region folders of the game (or of `AVENUE_REGIONS`), as a region job's host.
pub struct RegionFolders {
    regions: OnceCell<Option<PathBuf>>,
}

impl RegionFolders {
    /// Over the regions folder `regions`; `None` refuses every job with the reason.
    #[must_use]
    pub fn new(regions: Option<PathBuf>) -> RegionFolders {
        RegionFolders { regions: OnceCell::from(regions) }
    }

    /// Over the game's regions folder, found on first use.
    #[must_use]
    pub fn of_game() -> RegionFolders {
        RegionFolders { regions: OnceCell::new() }
    }

    fn regions(&self) -> Result<&Path, String> {
        self.regions
            .get_or_init(regions_root)
            .as_deref()
            .ok_or_else(|| format!("the regions folder is unknown (no game is running and {REGIONS_ENV} is not set)"))
    }

    /// [`RegionJobHost::publish`] with the rename step passed in, so a swap that fails half-way can be tested.
    ///
    /// # Errors
    /// Why nothing changed: a refused name or file, a failed write or backup, or a failed swap (the old folder is
    /// moved back).
    pub fn publish_with(
        &self,
        out: &str,
        files: Vec<RegionFile>,
        rename: &mut dyn FnMut(&Path, &Path) -> io::Result<()>,
    ) -> Result<(), String> {
        let regions = self.regions()?;
        check_folder_name("target", out)?;
        check_files(&files)?;
        let backups = backups_of(regions);
        let staging = backups.join(STAGING);
        fs::create_dir_all(&staging).map_err(|e| format!("the staging folder cannot be made: {e}"))?;
        let stage = fresh(&staging, out);
        let published = write_stage(&stage, &files)
            .map_err(|e| format!("the new folder cannot be written: {e}"))
            .and_then(|()| swap(&stage, &regions.join(out), out, &backups, &staging, rename));
        if published.is_err() {
            // The staged copy is ours alone; one that cannot be removed sits where the game never looks.
            let _ = fs::remove_dir_all(&stage);
        }
        published
    }
}

/// Moves `stage` into place as `target`, backing up and setting aside an existing folder first.
fn swap(
    stage: &Path,
    target: &Path,
    out: &str,
    backups: &Path,
    staging: &Path,
    rename: &mut dyn FnMut(&Path, &Path) -> io::Result<()>,
) -> Result<(), String> {
    let moved = |e: io::Error| format!("the new folder could not be moved into place: {e}");
    let meta = match fs::symlink_metadata(target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return rename(stage, target).map_err(moved),
        Err(e) => return Err(format!("the folder {out:?} cannot be read: {e}")),
        Ok(meta) => meta,
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(format!("{out:?} exists and is not a plain folder"));
    }
    backup_region_dir(target, backups, &timestamp())
        .map_err(|e| format!("the folder {out:?} could not be backed up, so it was left as it was: {e}"))?;
    let aside = fresh(staging, &format!("{out}.old"));
    rename(target, &aside).map_err(|e| format!("the folder {out:?} could not be moved aside: {e}"))?;
    if let Err(e) = rename(stage, target) {
        let back = match rename(&aside, target) {
            Ok(()) => "the old folder is back".to_owned(),
            Err(again) => format!("the old folder could not be moved back ({again}); it is in {}", aside.display()),
        };
        return Err(format!("{}; {back}", moved(e)));
    }
    // The old folder has its backup; one that cannot be removed sits where the game never looks.
    let _ = fs::remove_dir_all(&aside);
    Ok(())
}

impl RegionJobHost for RegionFolders {
    fn pack(&mut self, source: &str) -> Result<RegionSnapshot, String> {
        let regions = self.regions()?;
        check_folder_name("source", source)?;
        let dir = regions.join(source);
        if !fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir()) {
            return Err(format!("the region folder {source:?} does not exist in {}", regions.display()));
        }
        let mut found = Vec::new();
        walk(&dir, "", &mut found)?;
        let total: u64 = found.iter().map(|file| file.len).sum();
        if total > REGION_JOB_INPUT_BYTES as u64 {
            return Err(format!(
                "the region {source:?} holds {total} bytes, over the {REGION_JOB_INPUT_BYTES} byte region job input cap"
            ));
        }
        found.sort_by(|a, b| a.relative.cmp(&b.relative));
        let files = found
            .into_iter()
            .map(|file| {
                let bytes = fs::read(&file.path).map_err(|e| format!("{} cannot be read: {e}", file.relative))?;
                Ok(RegionFile { path: file.relative, bytes })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let cities = files
            .iter()
            .filter(|file| is_city_file(&file.path))
            .filter_map(|file| {
                let cells = network_cells::city_network_cells(&file.bytes)?;
                Some(CityNetworkCells { file: file.path.clone(), cells })
            })
            .collect();
        Ok(RegionSnapshot { files, cities })
    }

    fn publish(&mut self, out: &str, files: Vec<RegionFile>) -> Result<(), String> {
        self.publish_with(out, files, &mut |from, to| fs::rename(from, to))
    }
}

/// Whether `path` names a city save: a `.sc4` file, in any case.
fn is_city_file(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("sc4"))
}

/// Once per drawn frame: the region jobs' turn over the game's region folders ([`pump_with`]).
pub fn pump_frame() -> Vec<RegionJobReport> {
    pump_with(&mut RegionFolders::of_game())
}

/// The region jobs' turn with `host` ([`av_mods::site::pump_region_jobs`]): requests packed and started, results
/// published, and on the region screen the due jobs delivered as `JobDone` with no tick. Each ended job is written to
/// the log. With no mod loaded it returns at once.
pub fn pump_with(host: &mut dyn RegionJobHost) -> Vec<RegionJobReport> {
    if !av_mods::site::active() {
        return Vec::new();
    }
    let reports = av_mods::site::pump_region_jobs(host);
    for report in &reports {
        crate::log_line!(
            "[mods] {}: region job {} for {:?} {}",
            report.owner,
            report.job.0,
            report.out,
            outcome(report)
        );
    }
    reports
}

/// How a region job ended, in words: `published`, or `failed: <why>`.
#[must_use]
pub fn outcome(report: &RegionJobReport) -> String {
    match &report.outcome {
        RegionJobOutput::Published { .. } => "published".to_owned(),
        RegionJobOutput::Failed { message } => format!("failed: {message}"),
    }
}

#[cfg(test)]
fn staging_of(user: &Path) -> PathBuf {
    user.join(BACKUPS_FOLDER).join(STAGING)
}

mod network_cells;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_cells;
