//! The index of built native libraries the game may load: `<mods_dir>/native_index_v1.toml`.
//!
//! The launcher writes it before starting the game, listing only the builds of mods that are enabled and built for
//! the installed engine; the game loads nothing else. The file is replaced atomically (a new temporary file, flushed,
//! then renamed over the old one), so the game never reads half of it. Reading refuses a linked index file and drops
//! any entry that is malformed or whose library is not a plain file with the recorded hash.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::cache::CachedBuild;
use super::verify::file_sha256;

/// The index file name, next to the mods.
pub const INDEX_FILE: &str = "native_index_v1.toml";
/// The index format.
pub const INDEX_FORMAT: u32 = 1;
/// The largest index read.
const MAX_INDEX_BYTES: u64 = 1 << 20;

/// One library the game may load.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IndexEntry {
    pub id: String,
    pub version: String,
    /// The SHA-256 of the signed source package the library was built from.
    pub source_sha256: String,
    pub dylib_sha256: String,
    /// The absolute path of the library in the build cache.
    pub dylib_path: String,
    /// The engine mod API line the library was built for.
    pub api_line: String,
    pub native_abi: u32,
    pub target_triple: String,
}

impl IndexEntry {
    /// The entry for a cached build.
    pub fn for_build(build: &CachedBuild) -> Self {
        Self {
            id: build.record.mod_id.clone(),
            version: build.record.version.clone(),
            source_sha256: build.record.key.source_sha256.clone(),
            dylib_sha256: build.record.library_sha256.clone(),
            dylib_path: build.library.to_string_lossy().into_owned(),
            api_line: build.record.key.api_line.clone(),
            native_abi: build.record.key.abi,
            target_triple: build.record.key.target.clone(),
        }
    }

    /// Why the entry's fields cannot be in an index, if they cannot.
    fn problem(&self) -> Option<String> {
        let plain = |s: &str| {
            !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
        };
        if !plain(&self.id) {
            return Some(format!("the id {:?} is not a mod id", self.id));
        }
        for (what, value) in
            [("version", &self.version), ("api_line", &self.api_line), ("target_triple", &self.target_triple)]
        {
            if !plain(value) {
                return Some(format!("{what} {value:?} is malformed"));
            }
        }
        for (what, value) in [("source_sha256", &self.source_sha256), ("dylib_sha256", &self.dylib_sha256)] {
            if value.len() != 64 || !value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                return Some(format!("{what} is not 64 lowercase hex digits"));
            }
        }
        if self.native_abi == 0 {
            return Some("native_abi 0 is not an ABI".into());
        }
        let path = Path::new(&self.dylib_path);
        if !path.is_absolute() || self.dylib_path.contains('\0') {
            return Some(format!("dylib_path {:?} is not an absolute path", self.dylib_path));
        }
        None
    }
}

/// `native_index_v1.toml`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct NativeIndex {
    pub format: u32,
    #[serde(default, rename = "build")]
    pub builds: Vec<IndexEntry>,
}

/// Why the index could not be written or read.
#[derive(Debug)]
pub enum IndexError {
    /// The index file (or the folder it goes in) is a link.
    Link(PathBuf),
    /// The file is not an index of a known format.
    Corrupt(String),
    /// An entry the caller asked to write is malformed or repeats a mod.
    BadEntry {
        id: String,
        why: String,
    },
    Io(io::Error),
}

impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Link(path) => write!(f, "{} is a link, so the native index is not used", path.display()),
            Self::Corrupt(why) => write!(f, "the native index is unreadable: {why}"),
            Self::BadEntry { id, why } => write!(f, "the native build of {id:?} cannot be indexed: {why}"),
            Self::Io(e) => write!(f, "the native index could not be written: {e}"),
        }
    }
}

impl std::error::Error for IndexError {}

impl From<io::Error> for IndexError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// An entry left out of a read index, and why.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Dropped {
    pub id: String,
    pub why: String,
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// Replaces `<mods_dir>/native_index_v1.toml` with exactly `entries`, sorted by id.
///
/// Every entry is checked first; one malformed entry or a mod listed twice writes nothing.
pub fn write_index(mods_dir: &Path, entries: &[IndexEntry]) -> Result<PathBuf, IndexError> {
    let mut seen = HashSet::new();
    for entry in entries {
        if let Some(why) = entry.problem() {
            return Err(IndexError::BadEntry { id: entry.id.clone(), why });
        }
        if !seen.insert(entry.id.as_str()) {
            return Err(IndexError::BadEntry { id: entry.id.clone(), why: "the mod is listed twice".into() });
        }
    }
    if is_link(mods_dir) {
        return Err(IndexError::Link(mods_dir.to_path_buf()));
    }
    fs::create_dir_all(mods_dir)?;
    let path = mods_dir.join(INDEX_FILE);
    if is_link(&path) {
        return Err(IndexError::Link(path));
    }
    let mut builds = entries.to_vec();
    builds.sort_by(|a, b| a.id.cmp(&b.id));
    let text = toml::to_string(&NativeIndex { format: INDEX_FORMAT, builds }).map_err(io::Error::other)?;

    let tmp = mods_dir.join(format!(".{INDEX_FILE}.{}.tmp", &uuid::Uuid::new_v4().simple().to_string()[..8]));
    let written = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o644).custom_flags(libc::O_NOFOLLOW);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, &path)
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    #[cfg(unix)]
    if let Ok(dir) = fs::File::open(mods_dir) {
        let _ = dir.sync_all();
    }
    Ok(path)
}

/// The index for the cached `builds` of the `enabled` mods (`(id, version)`); other builds are left out.
pub fn write_index_for(
    mods_dir: &Path,
    builds: &[CachedBuild],
    enabled: &[(String, String)],
) -> Result<PathBuf, IndexError> {
    let entries: Vec<IndexEntry> = builds
        .iter()
        .filter(|b| enabled.iter().any(|(id, version)| *id == b.record.mod_id && *version == b.record.version))
        .map(IndexEntry::for_build)
        .collect();
    write_index(mods_dir, &entries)
}

/// Reads `<mods_dir>/native_index_v1.toml`. A missing file is an empty index. Entries that are malformed, repeat a
/// mod, or whose library is missing, a link, or does not have the recorded hash are dropped and reported.
pub fn read_index(mods_dir: &Path) -> Result<(NativeIndex, Vec<Dropped>), IndexError> {
    let path = mods_dir.join(INDEX_FILE);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok((NativeIndex { format: INDEX_FORMAT, builds: Vec::new() }, Vec::new()));
        }
        Err(e) => return Err(e.into()),
    };
    if meta.file_type().is_symlink() {
        return Err(IndexError::Link(path));
    }
    if !meta.is_file() {
        return Err(IndexError::Corrupt(format!("{} is not a file", path.display())));
    }
    let mut text = String::new();
    fs::File::open(&path)?.take(MAX_INDEX_BYTES).read_to_string(&mut text)?;
    let index: NativeIndex = toml::from_str(&text).map_err(|e| IndexError::Corrupt(e.to_string()))?;
    if index.format != INDEX_FORMAT {
        return Err(IndexError::Corrupt(format!("unknown index format {}", index.format)));
    }
    let mut kept = Vec::new();
    let mut dropped = Vec::new();
    let mut seen = HashSet::new();
    for entry in index.builds {
        let why = entry.problem().or_else(|| {
            if !seen.insert(entry.id.clone()) {
                return Some("the mod is listed twice".into());
            }
            let library = Path::new(&entry.dylib_path);
            match fs::symlink_metadata(library) {
                Ok(m) if m.file_type().is_file() => {}
                Ok(_) => return Some("the library is not a plain file".into()),
                Err(e) => return Some(format!("the library cannot be read: {e}")),
            }
            match file_sha256(library, u64::MAX - 1) {
                Ok(found) if found == entry.dylib_sha256 => None,
                Ok(found) => Some(format!("the library has SHA-256 {found}, the index says {}", entry.dylib_sha256)),
                Err(e) => Some(e.to_string()),
            }
        });
        match why {
            None => kept.push(entry),
            Some(why) => dropped.push(Dropped { id: entry.id, why }),
        }
    }
    Ok((NativeIndex { format: INDEX_FORMAT, builds: kept }, dropped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("avenue-nb-index-{name}-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// An entry whose library is a real file under `dir` holding `bytes`.
    fn entry(dir: &Path, id: &str, bytes: &[u8]) -> IndexEntry {
        let lib = dir.join(format!("lib{id}.dylib"));
        fs::write(&lib, bytes).unwrap();
        IndexEntry {
            id: id.into(),
            version: "0.1.0".into(),
            source_sha256: "ab".repeat(32),
            dylib_sha256: hex::encode(Sha256::digest(bytes)),
            dylib_path: lib.to_string_lossy().into_owned(),
            api_line: "1.0".into(),
            native_abi: 1,
            target_triple: "aarch64-apple-darwin".into(),
        }
    }

    #[test]
    fn a_written_index_reads_back_sorted_with_every_field() {
        let dir = scratch("roundtrip");
        let b = entry(&dir, "zeta", b"z");
        let a = entry(&dir, "alpha", b"a");
        let path = write_index(&dir.join("mods"), &[b.clone(), a.clone()]).unwrap();
        assert_eq!(path, dir.join("mods").join(INDEX_FILE));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("format = 1\n"), "{text}");
        for key in [
            "[[build]]",
            "id = \"alpha\"",
            "version = \"0.1.0\"",
            "source_sha256 = ",
            "dylib_sha256 = ",
            "dylib_path = ",
            "api_line = \"1.0\"",
            "native_abi = 1",
            "target_triple = \"aarch64-apple-darwin\"",
        ] {
            assert!(text.contains(key), "{key} missing from\n{text}");
        }
        let (index, dropped) = read_index(&dir.join("mods")).unwrap();
        assert_eq!(dropped, vec![]);
        assert_eq!(index, NativeIndex { format: 1, builds: vec![a, b] });
        // No temporary file is left next to it.
        let names: Vec<_> = fs::read_dir(dir.join("mods")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, vec![std::ffi::OsString::from(INDEX_FILE)]);
    }

    #[test]
    fn a_rewrite_replaces_the_whole_index() {
        let dir = scratch("rewrite");
        write_index(&dir, &[entry(&dir, "one", b"1"), entry(&dir, "two", b"2")]).unwrap();
        write_index(&dir, &[entry(&dir, "three", b"3")]).unwrap();
        let (index, _) = read_index(&dir).unwrap();
        assert_eq!(index.builds.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["three"]);
        write_index(&dir, &[]).unwrap();
        assert_eq!(read_index(&dir).unwrap().0.builds, vec![]);
    }

    #[test]
    fn a_missing_index_is_empty() {
        let dir = scratch("missing");
        let (index, dropped) = read_index(&dir).unwrap();
        assert_eq!((index.format, index.builds.len(), dropped.len()), (INDEX_FORMAT, 0, 0));
    }

    #[test]
    fn malformed_or_repeated_entries_write_nothing() {
        let dir = scratch("bad-write");
        let good = entry(&dir, "good", b"g");
        let cases: Vec<(IndexEntry, &str)> = vec![
            (IndexEntry { id: "../evil".into(), ..good.clone() }, "../evil"),
            (IndexEntry { dylib_sha256: "AB".repeat(32), ..good.clone() }, "good"),
            (IndexEntry { source_sha256: "ab".into(), ..good.clone() }, "good"),
            (IndexEntry { dylib_path: "relative/libx.dylib".into(), ..good.clone() }, "good"),
            (IndexEntry { native_abi: 0, ..good.clone() }, "good"),
            (IndexEntry { target_triple: "x\ny".into(), ..good.clone() }, "good"),
            (good.clone(), "good"),
        ];
        for (bad, id) in cases {
            let err = write_index(&dir.join("mods"), &[good.clone(), bad.clone()]).unwrap_err();
            match err {
                IndexError::BadEntry { id: found, .. } => assert_eq!(found, id),
                other => panic!("{bad:?}: expected BadEntry, got {other:?}"),
            }
            assert!(!dir.join("mods").join(INDEX_FILE).exists());
        }
    }

    #[test]
    fn a_corrupt_or_unknown_index_is_refused() {
        let dir = scratch("corrupt");
        fs::write(dir.join(INDEX_FILE), "format = 1\n[[build]\n").unwrap();
        assert!(matches!(read_index(&dir), Err(IndexError::Corrupt(_))));
        fs::write(dir.join(INDEX_FILE), "format = 2\n").unwrap();
        assert!(matches!(read_index(&dir), Err(IndexError::Corrupt(_))));
        fs::write(dir.join(INDEX_FILE), "format = 1\n[[build]]\nid = \"x\"\n").unwrap();
        assert!(matches!(read_index(&dir), Err(IndexError::Corrupt(_))));
    }

    #[test]
    fn entries_with_a_bad_library_are_dropped_on_read() {
        let dir = scratch("drop");
        let good = entry(&dir, "good", b"good");
        let changed = entry(&dir, "changed", b"before");
        let gone = entry(&dir, "gone", b"gone");
        write_index(&dir.join("mods"), &[good.clone(), changed.clone(), gone.clone()]).unwrap();
        fs::write(&changed.dylib_path, b"after").unwrap();
        fs::remove_file(&gone.dylib_path).unwrap();
        let (index, dropped) = read_index(&dir.join("mods")).unwrap();
        assert_eq!(index.builds, vec![good]);
        let mut ids: Vec<_> = dropped.iter().map(|d| d.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, ["changed", "gone"]);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_refused() {
        let dir = scratch("links");
        let real = entry(&dir, "real", b"lib");
        // A library reached through a link is dropped.
        let link = dir.join("liblinked.dylib");
        std::os::unix::fs::symlink(&real.dylib_path, &link).unwrap();
        let linked =
            IndexEntry { id: "linked".into(), dylib_path: link.to_string_lossy().into_owned(), ..real.clone() };
        write_index(&dir.join("mods"), &[real.clone(), linked]).unwrap();
        let (index, dropped) = read_index(&dir.join("mods")).unwrap();
        assert_eq!(index.builds, vec![real.clone()]);
        assert_eq!(dropped.len(), 1);
        assert_eq!(dropped[0].id, "linked");

        // An index file that is a link is neither read nor written through.
        let other = scratch("links-other");
        fs::write(other.join("target.toml"), "format = 1\n").unwrap();
        let mods = dir.join("mods2");
        fs::create_dir_all(&mods).unwrap();
        std::os::unix::fs::symlink(other.join("target.toml"), mods.join(INDEX_FILE)).unwrap();
        assert!(matches!(read_index(&mods), Err(IndexError::Link(_))));
        assert!(matches!(write_index(&mods, &[real.clone()]), Err(IndexError::Link(_))));
        assert_eq!(fs::read_to_string(other.join("target.toml")).unwrap(), "format = 1\n");

        // A mods folder that is a link is refused too.
        let mods_link = dir.join("mods-link");
        std::os::unix::fs::symlink(&other, &mods_link).unwrap();
        assert!(matches!(write_index(&mods_link, &[real]), Err(IndexError::Link(_))));
    }

    #[test]
    fn only_enabled_builds_are_indexed() {
        use super::super::cache::{BuildKey, BuildRecord, CachedBuild};
        let dir = scratch("enabled");
        let build = |id: &str, version: &str| {
            let lib = dir.join(format!("lib{id}.dylib"));
            fs::write(&lib, id.as_bytes()).unwrap();
            let key = BuildKey {
                source_sha256: "cd".repeat(32),
                api_line: "1.0".into(),
                abi: 1,
                target: "x86_64-pc-windows-msvc".into(),
            };
            CachedBuild {
                digest: key.digest(),
                dir: dir.clone(),
                library: lib,
                record: BuildRecord {
                    format: 1,
                    key,
                    mod_id: id.into(),
                    version: version.into(),
                    toolchain: "rustc 1.99.1".into(),
                    built_at: 0,
                    library: format!("lib{id}.dylib"),
                    library_sha256: hex::encode(Sha256::digest(id.as_bytes())),
                    last_used: 0,
                },
            }
        };
        let builds = [build("on", "1.0.0"), build("off", "1.0.0"), build("old", "0.9.0")];
        let enabled = [("on".to_owned(), "1.0.0".to_owned()), ("old".to_owned(), "1.0.0".to_owned())];
        write_index_for(&dir.join("mods"), &builds, &enabled).unwrap();
        let (index, dropped) = read_index(&dir.join("mods")).unwrap();
        assert!(dropped.is_empty());
        assert_eq!(index.builds, vec![IndexEntry::for_build(&builds[0])]);
        assert_eq!(index.builds[0].target_triple, "x86_64-pc-windows-msvc");
        assert_eq!(index.builds[0].source_sha256, "cd".repeat(32));
    }
}
