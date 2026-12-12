//! Region jobs (API 1.3): a long job that reads one region folder and writes another, with the host doing every file
//! operation.
//!
//! A guest cannot touch files. It queues [`RegionCommand::SpawnRegionJob`](crate::RegionCommand::SpawnRegionJob)
//! naming a `source` region folder, a target folder `out` (both bare names inside the game's regions folder) and its
//! own `payload`. The host then:
//!
//! 1. packs a [`RegionJobInput`]: the payload and a [`RegionSnapshot`] of the source folder (its files and, when the
//!    host can read them, the network cells of its city files), refused with a reason when it is over the job input
//!    cap or the source is missing;
//! 2. runs the guest's job of the given kind on those bytes;
//! 3. reads the job's [`RegionJobOutput`]: for `Published`, checks every file ([`check_files`]), writes them to a
//!    staging folder, backs up an existing `out`, and swaps the staged folder in as `out` in one rename (the old
//!    `out` is put back if the swap fails);
//! 4. delivers `JobDone` to the guest with a `RegionJobOutput` as the output: `Published` with the report and no
//!    files once the folder is in place, or `Failed` with the job's own message or the host's refusal.
//!
//! The layouts are the wire's ([`crate::wire`]): structs are their fields in order, the outcome is a tag byte
//! (0 `Published`, 1 `Failed`) then its fields.

use crate::wire::{wire_enum, wire_struct};

/// The most bytes of a region job's own payload (well under one command's byte cap).
pub const REGION_JOB_PAYLOAD_BYTES: usize = 32 << 10;
/// The longest region folder name, in bytes.
pub const REGION_FOLDER_NAME_BYTES: usize = 255;
/// The most files a snapshot or a job's output may hold.
pub const REGION_JOB_FILES: usize = 4096;
/// The longest relative file path inside a region folder, in bytes.
pub const REGION_FILE_PATH_BYTES: usize = 1024;

/// One file of a region folder: its path relative to the folder (`/` separated) and its bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegionFile {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// One cell of a city's transport network, as the host's city-file reader gives it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RegionNetworkCell {
    /// The cell, in city cells from the north-west corner.
    pub x: u32,
    pub z: u32,
    /// The network kind, as the game numbers it.
    pub network: u8,
    /// The sides it connects to: bit 0 west, 1 north, 2 east, 3 south.
    pub edges: u8,
}

/// The network cells the host read from one city file of the snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CityNetworkCells {
    /// The city file's path, as in [`RegionSnapshot::files`].
    pub file: String,
    pub cells: Vec<RegionNetworkCell>,
}

/// What the host read of a region folder for a job.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegionSnapshot {
    /// Every plain file under the folder, sorted by path.
    pub files: Vec<RegionFile>,
    /// The network cells of the city files the host could read; empty when it reads none.
    pub cities: Vec<CityNetworkCells>,
}

/// The input of a region job: the guest's payload and the source folder's snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegionJobInput {
    pub payload: Vec<u8>,
    pub snapshot: RegionSnapshot,
}

/// What a region job hands back, and what its `JobDone` carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegionJobOutput {
    /// The job's files for the target folder. In `JobDone`, the folder is in place and `files` is empty.
    Published { report: String, files: Vec<RegionFile> },
    /// Nothing was written: the job's own message, or why the host refused the job or its files.
    Failed { message: String },
}

wire_struct!(RegionFile { path, bytes });
wire_struct!(RegionNetworkCell { x, z, network, edges });
wire_struct!(CityNetworkCells { file, cells });
wire_struct!(RegionSnapshot { files, cities });
wire_struct!(RegionJobInput { payload, snapshot });
wire_enum!(RegionJobOutput { 0 => Published { report, files }, 1 => Failed { message } });

/// Whether `name` is a bare folder name of the regions folder: not empty, at most [`REGION_FOLDER_NAME_BYTES`], no
/// separator, drive colon or NUL, not `.`/`..` and not hidden (a leading dot is the host's own staging space).
///
/// # Errors
/// Why it is refused.
pub fn check_folder_name(what: &str, name: &str) -> Result<(), String> {
    let refuse = |why: &str| Err(format!("the {what} folder {name:?} is refused: {why}"));
    if name.is_empty() {
        return refuse("it is empty");
    }
    if name.len() > REGION_FOLDER_NAME_BYTES {
        return refuse("it is too long");
    }
    if name.contains(['/', '\\', ':', '\0']) {
        return refuse("a folder name holds no separator, colon or NUL");
    }
    if name.starts_with('.') {
        return refuse("it starts with a dot");
    }
    if name.ends_with([' ', '.']) {
        return refuse("it ends with a space or a dot");
    }
    Ok(())
}

/// Whether `path` is a relative file path that stays inside its folder: not empty, at most
/// [`REGION_FILE_PATH_BYTES`], `/` separated, no empty, `.` or `..` component, no backslash, colon or NUL.
///
/// # Errors
/// Why it is refused.
pub fn check_file_path(path: &str) -> Result<(), String> {
    let refuse = |why: &str| Err(format!("the file path {path:?} is refused: {why}"));
    if path.is_empty() {
        return refuse("it is empty");
    }
    if path.len() > REGION_FILE_PATH_BYTES {
        return refuse("it is too long");
    }
    if path.contains(['\\', ':', '\0']) {
        return refuse("it holds a backslash, colon or NUL");
    }
    if path.split('/').any(|part| part.is_empty() || part == "." || part == "..") {
        return refuse("it is absolute or has an empty, `.` or `..` part");
    }
    Ok(())
}

/// Whether a job's files can be written as one folder: at most [`REGION_JOB_FILES`], each path passes
/// [`check_file_path`], no path twice and no file that is also the folder of another.
///
/// # Errors
/// Why the files are refused.
pub fn check_files(files: &[RegionFile]) -> Result<(), String> {
    if files.len() > REGION_JOB_FILES {
        return Err(format!("{} files are more than the {REGION_JOB_FILES} a region job may write", files.len()));
    }
    let mut paths = std::collections::BTreeSet::new();
    for file in files {
        check_file_path(&file.path)?;
        if !paths.insert(file.path.as_str()) {
            return Err(format!("the file path {:?} is given twice", file.path));
        }
    }
    for path in &paths {
        let mut folders = path.match_indices('/').map(|(at, _)| &path[..at]);
        if let Some(folder) = folders.find(|folder| paths.contains(folder)) {
            return Err(format!("the file path {folder:?} is also the folder of {path:?}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
