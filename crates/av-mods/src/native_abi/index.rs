//! The launcher's index of native libraries the game may load: `<mods_dir>/native_index_v1.toml`.
//!
//! ```toml
//! format = 1
//! [[build]]
//! id = "hello_native"
//! version = "0.1.0"
//! source_sha256 = "<64 hex>"
//! dylib_sha256 = "<64 hex>"
//! dylib_path = "/abs/.../libhello_native.dylib"
//! api_line = "1.0"
//! native_abi = 1
//! target_triple = "aarch64-apple-darwin"
//! ```
//!
//! The launcher writes it before it starts the game, listing only builds of enabled mods. The game trusts nothing
//! in it: an index file that is a link is refused whole, and an entry is kept only when it is well formed, names
//! each mod once, is built for this engine's native ABI ([`NATIVE_ABI`]), for this target
//! ([`current_target_triple`]) and for an API line the engine serves, and when its library is a plain file (not a
//! link) whose SHA-256 is the recorded one. Everything else is dropped with the reason.

use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use avenue_mod_api::ApiLine;
use serde::Deserialize;

use crate::bundled::sha256_hex;
use crate::manifest::SERVED;

/// The index file name, beside the mods.
pub const NATIVE_INDEX_FILE: &str = "native_index_v1.toml";
/// The one index format this engine reads.
pub const NATIVE_INDEX_FORMAT: u32 = 1;
/// The native calling convention this engine speaks.
pub const NATIVE_ABI: u32 = 1;
/// The largest index read.
const INDEX_BYTES: u64 = 1 << 20;
/// The largest library hashed.
const DYLIB_BYTES: u64 = 1 << 30;

/// The target this engine was built for, as the launcher names it.
#[must_use]
pub const fn current_target_triple() -> &'static str {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "aarch64-apple-darwin"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "x86_64-apple-darwin"
    } else if cfg!(all(windows, target_arch = "aarch64")) {
        "aarch64-pc-windows-msvc"
    } else if cfg!(windows) {
        "x86_64-pc-windows-msvc"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "aarch64-unknown-linux-gnu"
    } else {
        "x86_64-unknown-linux-gnu"
    }
}

/// One library the launcher built.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IndexEntry {
    pub id: String,
    pub version: String,
    /// The SHA-256 of the signed source package the library was built from.
    pub source_sha256: String,
    pub dylib_sha256: String,
    /// The absolute path of the library in the launcher's build cache.
    pub dylib_path: String,
    /// The mod API line the library was built for.
    pub api_line: String,
    pub native_abi: u32,
    pub target_triple: String,
}

impl IndexEntry {
    /// The library's path.
    #[must_use]
    pub fn dylib(&self) -> PathBuf {
        PathBuf::from(&self.dylib_path)
    }

    /// The API line the entry names, when it is `major.minor`.
    #[must_use]
    pub fn api(&self) -> Option<ApiLine> {
        let (major, minor) = self.api_line.split_once('.')?;
        Some(ApiLine::new(major.parse().ok()?, minor.parse().ok()?))
    }
}

/// Why the whole index was refused.
#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error("{0} is a link, so the native index is not used")]
    Link(PathBuf),
    #[error("the native index is over {INDEX_BYTES} bytes")]
    TooLarge,
    #[error("the native index does not parse: {0}")]
    Parse(String),
    #[error("the native index has format {0}; this game reads format {NATIVE_INDEX_FORMAT}")]
    UnknownFormat(u32),
    #[error("the native index could not be read: {0}")]
    Io(#[from] std::io::Error),
}

/// Why one entry was dropped.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EntryProblem {
    #[error("{0}")]
    Malformed(String),
    #[error("the mod is listed twice")]
    Duplicate,
    #[error("its library {0} is a link")]
    DylibLink(PathBuf),
    #[error("its library {0} is not a plain file")]
    DylibMissing(PathBuf),
    #[error("its library does not match its recorded SHA-256")]
    DylibChanged,
    #[error("it was built for native ABI {found}, not {NATIVE_ABI}")]
    WrongAbi { found: u32 },
    #[error("it was built for {found}, not {}", current_target_triple())]
    WrongTarget { found: String },
    #[error("it was built for API {0}, which this game does not serve")]
    ApiNotServed(String),
}

/// An entry left out, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dropped {
    pub id: String,
    pub why: EntryProblem,
}

/// The usable entries of the index, by mod id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeIndex {
    pub builds: Vec<IndexEntry>,
}

#[derive(Deserialize)]
struct FormatOnly {
    format: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawIndex {
    #[allow(dead_code, reason = "checked through FormatOnly before the entries are read")]
    format: u32,
    #[serde(default)]
    build: Vec<IndexEntry>,
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

fn hex64(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Why `entry`'s fields are not an index entry, when they are not.
fn malformed(entry: &IndexEntry) -> Option<String> {
    let plain = |s: &str| {
        !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
    };
    if !plain(&entry.id) {
        return Some(format!("the id {:?} is not a mod id", entry.id));
    }
    for (what, value) in [("version", &entry.version), ("target_triple", &entry.target_triple)] {
        if !plain(value) {
            return Some(format!("{what} {value:?} is malformed"));
        }
    }
    if entry.api().is_none() {
        return Some(format!("api_line {:?} is not major.minor", entry.api_line));
    }
    for (what, value) in [("source_sha256", &entry.source_sha256), ("dylib_sha256", &entry.dylib_sha256)] {
        if !hex64(value) {
            return Some(format!("{what} is not 64 lowercase hex digits"));
        }
    }
    if entry.dylib_path.contains('\0') || !Path::new(&entry.dylib_path).is_absolute() {
        return Some(format!("dylib_path {:?} is not an absolute path", entry.dylib_path));
    }
    None
}

/// The SHA-256 of the plain file `path`, read at most [`DYLIB_BYTES`].
fn file_sha256(path: &Path) -> std::io::Result<String> {
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(DYLIB_BYTES).read_to_end(&mut bytes)?;
    Ok(sha256_hex(&bytes))
}

/// Why `entry` may not be loaded on this engine, when it may not.
pub(crate) fn check_entry(entry: &IndexEntry) -> Result<(), EntryProblem> {
    if let Some(why) = malformed(entry) {
        return Err(EntryProblem::Malformed(why));
    }
    if entry.native_abi != NATIVE_ABI {
        return Err(EntryProblem::WrongAbi { found: entry.native_abi });
    }
    if entry.target_triple != current_target_triple() {
        return Err(EntryProblem::WrongTarget { found: entry.target_triple.clone() });
    }
    if !entry.api().is_some_and(|line| SERVED.serves(line)) {
        return Err(EntryProblem::ApiNotServed(entry.api_line.clone()));
    }
    let dylib = entry.dylib();
    let meta = fs::symlink_metadata(&dylib).map_err(|_| EntryProblem::DylibMissing(dylib.clone()))?;
    if meta.file_type().is_symlink() {
        return Err(EntryProblem::DylibLink(dylib));
    }
    if !meta.is_file() {
        return Err(EntryProblem::DylibMissing(dylib));
    }
    match file_sha256(&dylib) {
        Ok(found) if found == entry.dylib_sha256 => Ok(()),
        Ok(_) => Err(EntryProblem::DylibChanged),
        Err(_) => Err(EntryProblem::DylibMissing(dylib)),
    }
}

impl NativeIndex {
    /// The index in `mods_dir`; an empty one when there is no index file.
    ///
    /// # Errors
    /// [`IndexError`] when the file is a link, too large, does not parse or has another format.
    pub fn read(mods_dir: &Path) -> Result<(NativeIndex, Vec<Dropped>), IndexError> {
        let path = mods_dir.join(NATIVE_INDEX_FILE);
        if is_link(mods_dir) {
            return Err(IndexError::Link(mods_dir.to_path_buf()));
        }
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok((NativeIndex::default(), Vec::new())),
            _ => NativeIndex::read_file(&path),
        }
    }

    /// The index file at `path`.
    ///
    /// # Errors
    /// As [`NativeIndex::read`], and when the file is missing.
    pub fn read_file(path: &Path) -> Result<(NativeIndex, Vec<Dropped>), IndexError> {
        let meta = fs::symlink_metadata(path)?;
        if meta.file_type().is_symlink() {
            return Err(IndexError::Link(path.to_path_buf()));
        }
        if meta.len() > INDEX_BYTES {
            return Err(IndexError::TooLarge);
        }
        let mut text = String::new();
        fs::File::open(path)?.take(INDEX_BYTES + 1).read_to_string(&mut text)?;
        if u64::try_from(text.len()).unwrap_or(u64::MAX) > INDEX_BYTES {
            return Err(IndexError::TooLarge);
        }
        NativeIndex::parse(&text)
    }

    /// An index from its text, each entry checked (its library is read).
    ///
    /// # Errors
    /// [`IndexError::Parse`] or [`IndexError::UnknownFormat`].
    pub fn parse(text: &str) -> Result<(NativeIndex, Vec<Dropped>), IndexError> {
        let FormatOnly { format } = toml::from_str(text).map_err(|error| IndexError::Parse(error.to_string()))?;
        if format != NATIVE_INDEX_FORMAT {
            return Err(IndexError::UnknownFormat(format));
        }
        let raw: RawIndex = toml::from_str(text).map_err(|error| IndexError::Parse(error.to_string()))?;
        let mut seen = BTreeSet::new();
        let mut index = NativeIndex::default();
        let mut dropped = Vec::new();
        for entry in raw.build {
            if !seen.insert(entry.id.clone()) {
                // A mod listed twice is not loaded at all: which build was meant is unknown.
                index.builds.retain(|kept| kept.id != entry.id);
                dropped.push(Dropped { id: entry.id, why: EntryProblem::Duplicate });
                continue;
            }
            match check_entry(&entry) {
                Ok(()) => index.builds.push(entry),
                Err(why) => dropped.push(Dropped { id: entry.id, why }),
            }
        }
        Ok((index, dropped))
    }

    /// The build of the mod `id`.
    #[must_use]
    pub fn find(&self, id: &str) -> Option<&IndexEntry> {
        self.builds.iter().find(|entry| entry.id == id)
    }
}
