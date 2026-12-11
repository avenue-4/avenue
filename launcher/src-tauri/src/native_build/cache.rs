//! The cache of built native libraries, keyed by what the library was built from and for.
//!
//! Layout under the native-build root:
//! - `cache/<d[0..2]>/<d[2..18]>/` one finished build: the library and `build.toml` (`d` is [`BuildKey::digest`]);
//! - `staging/<8-hex>/` one build in progress, removed when its [`Staging`] guard drops;
//! - `sources/` downloaded source packages, `logs/` build logs.
//!
//! A build is only ever visible in `cache/` complete: it is assembled in its staging directory, flushed to disk, and
//! moved into place with one directory rename. Anything in `cache/` that does not match its record (a missing or
//! changed library, an unreadable `build.toml`) is treated as a miss and removed.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The `build.toml` format.
pub const CACHE_FORMAT: u32 = 1;
/// The record next to each cached library.
pub const RECORD_FILE: &str = "build.toml";

/// What a library was built from and for. Two builds with the same key are interchangeable.
///
/// The toolchain is not part of the key: the library speaks a C ABI, so any supported rustc produces a compatible
/// one. It is recorded in [`BuildRecord`] instead.
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub struct BuildKey {
    /// The SHA-256 of the signed source package.
    pub source_sha256: String,
    /// The installed engine's mod API line (`"1.0"`).
    pub api_line: String,
    /// The engine's native ABI version.
    pub abi: u32,
    /// The rustc target triple the library was built for.
    pub target: String,
}

impl BuildKey {
    /// The key's stable name: the SHA-256 of its fields, one per line.
    pub fn digest(&self) -> String {
        let text = format!(
            "avenue-native-build\nformat={CACHE_FORMAT}\nsource={}\napi={}\nabi={}\ntarget={}\n",
            self.source_sha256, self.api_line, self.abi, self.target
        );
        hex::encode(Sha256::digest(text.as_bytes()))
    }
}

/// The `build.toml` of one cached build.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BuildRecord {
    pub format: u32,
    pub key: BuildKey,
    pub mod_id: String,
    pub version: String,
    /// The first line of `rustc -vV`.
    pub toolchain: String,
    /// Unix seconds.
    pub built_at: u64,
    /// The library's file name inside the entry directory.
    pub library: String,
    pub library_sha256: String,
    /// Unix seconds of the last lookup that used this build.
    pub last_used: u64,
}

/// A valid cache entry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CachedBuild {
    pub digest: String,
    pub dir: PathBuf,
    pub library: PathBuf,
    pub record: BuildRecord,
}

/// A build's private working directory; removed with everything in it when dropped, unless promoted.
#[derive(Debug)]
pub struct Staging {
    dir: PathBuf,
    keep: bool,
}

impl Staging {
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

/// The native-build cache rooted at the `NativeBuilds` directory.
#[derive(Clone, Debug)]
pub struct Cache {
    root: PathBuf,
}

/// Unix seconds now.
pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Cache {
    /// Opens (and creates) the directories under `root`.
    pub fn new(root: &Path) -> io::Result<Self> {
        for sub in ["cache", "staging", "sources", "logs"] {
            fs::create_dir_all(root.join(sub))?;
        }
        Ok(Self { root: root.to_path_buf() })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }

    pub fn staging_dir(&self) -> PathBuf {
        self.root.join("staging")
    }

    pub fn sources_dir(&self) -> PathBuf {
        self.root.join("sources")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }

    /// Where the build named `digest` lives.
    pub fn entry_dir(&self, digest: &str) -> PathBuf {
        self.cache_dir().join(&digest[..2]).join(&digest[2..18])
    }

    /// The finished build for `key`, if there is a valid one.
    pub fn lookup(&self, key: &BuildKey) -> Option<CachedBuild> {
        let digest = key.digest();
        let dir = self.entry_dir(&digest);
        if !dir.exists() {
            return None;
        }
        match read_entry(&dir, &digest).filter(|c| c.record.key == *key) {
            Some(mut found) => {
                touch(&mut found);
                Some(found)
            }
            None => {
                self.discard(&dir);
                None
            }
        }
    }

    /// The valid build named `digest` (no `last_used` refresh).
    pub fn lookup_digest(&self, digest: &str) -> Option<CachedBuild> {
        if !is_digest(digest) {
            return None;
        }
        read_entry(&self.entry_dir(digest), digest)
    }

    /// A fresh staging directory.
    pub fn stage(&self) -> io::Result<Staging> {
        loop {
            let name = uuid::Uuid::new_v4().simple().to_string();
            let dir = self.staging_dir().join(&name[..8]);
            match fs::create_dir(&dir) {
                Ok(()) => return Ok(Staging { dir, keep: false }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir_all(self.staging_dir())?,
                Err(e) => return Err(e),
            }
        }
    }

    /// Moves the library at `built` (inside the staging directory) into the cache as the build for `key`.
    ///
    /// Only the library (and its `.pdb` on Windows) is kept; the rest of the staging directory is removed. If
    /// another build of the same key was promoted first, that valid entry is kept and returned.
    pub fn promote(
        &self,
        staging: Staging,
        key: &BuildKey,
        record: BuildRecord,
        built: &Path,
    ) -> io::Result<CachedBuild> {
        if record.key != *key || !is_plain_file_name(&record.library) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "the build record does not describe this build"));
        }
        let out = staging.dir().join("out");
        fs::create_dir(&out)?;
        copy_synced(built, &out.join(&record.library))?;
        if cfg!(windows) {
            let pdb = built.with_extension("pdb");
            if pdb.is_file() {
                copy_synced(&pdb, &out.join(Path::new(&record.library).with_extension("pdb")))?;
            }
        }
        let text = toml::to_string(&record).map_err(io::Error::other)?;
        write_synced(&out.join(RECORD_FILE), text.as_bytes())?;
        sync_dir(&out);

        let digest = key.digest();
        let dest = self.entry_dir(&digest);
        let parent = dest.parent().expect("an entry has a parent");
        fs::create_dir_all(parent)?;
        let mut attempt = 0u32;
        loop {
            match fs::rename(&out, &dest) {
                Ok(()) => {
                    sync_dir(parent);
                    return read_entry(&dest, &digest)
                        .ok_or_else(|| io::Error::other("the promoted build does not read back"));
                }
                Err(e) if dest.exists() => {
                    // Another build of this key got there first: keep it if it is sound, else replace it.
                    if let Some(existing) = read_entry(&dest, &digest).filter(|c| c.record.key == *key) {
                        return Ok(existing);
                    }
                    self.discard(&dest);
                    attempt += 1;
                    if attempt > 3 {
                        return Err(e);
                    }
                }
                // Windows: an antivirus scanner (e.g. Defender) can hold a just-built DLL open for a few seconds.
                Err(e) if cfg!(windows) && attempt < 15 => {
                    let _ = e;
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(200 + u64::from(attempt) * 100));
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Removes the build for `key`, if any.
    pub fn invalidate(&self, key: &BuildKey) -> io::Result<()> {
        self.remove_digest(&key.digest()).map(|_| ())
    }

    /// Removes the build named `digest`; `false` when there was none.
    pub fn remove_digest(&self, digest: &str) -> io::Result<bool> {
        if !is_digest(digest) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{digest:?} is not a build digest")));
        }
        let dir = self.entry_dir(digest);
        if !dir.exists() {
            return Ok(false);
        }
        self.discard(&dir);
        Ok(true)
    }

    /// Every valid entry.
    pub fn entries(&self) -> Vec<CachedBuild> {
        let mut out = Vec::new();
        for (dir, digest_prefix) in self.entry_dirs() {
            if let Some(found) = read_record(&dir).and_then(|r| {
                let digest = r.key.digest();
                (digest.starts_with(&digest_prefix)).then(|| read_entry(&dir, &digest)).flatten()
            }) {
                out.push(found);
            }
        }
        out.sort_by(|a, b| a.digest.cmp(&b.digest));
        out
    }

    /// The builds made for another mod API line than `api_line`.
    pub fn stale(&self, api_line: &str) -> Vec<BuildRecord> {
        self.entries().into_iter().map(|c| c.record).filter(|r| r.key.api_line != api_line).collect()
    }

    /// Every `cache/<2>/<16>` directory, with the 18 digest characters its path spells.
    fn entry_dirs(&self) -> Vec<(PathBuf, String)> {
        let mut out = Vec::new();
        for shard in read_dir_names(&self.cache_dir()) {
            for name in read_dir_names(&self.cache_dir().join(&shard)) {
                out.push((self.cache_dir().join(&shard).join(&name), format!("{shard}{name}")));
            }
        }
        out
    }

    /// Removes an entry directory: renamed into staging first, so a half-deleted entry is never seen in `cache/`.
    fn discard(&self, dir: &Path) {
        let grave = self.staging_dir().join(format!("dead-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]));
        match fs::rename(dir, &grave) {
            Ok(()) => {
                let _ = fs::remove_dir_all(&grave);
            }
            Err(_) => {
                let _ = fs::remove_dir_all(dir);
            }
        }
    }

    /// Removes unreferenced builds unused for longer than `max_age`, then unreferenced builds from the least
    /// recently used until the cache fits `max_bytes`. Referenced builds (by digest) are always kept. Returns the
    /// bytes freed.
    pub fn gc(&self, referenced: &HashSet<String>, max_bytes: u64, max_age: Duration) -> io::Result<u64> {
        let valid: HashSet<PathBuf> = self.entries().into_iter().map(|c| c.dir).collect();
        let mut freed = 0;
        // Directories that are not valid entries (corrupted, half-written by an older launcher) go first.
        for (dir, _) in self.entry_dirs() {
            if !valid.contains(&dir) {
                freed += dir_size(&dir);
                self.discard(&dir);
            }
        }
        let now = now_secs();
        let mut kept = Vec::new();
        for entry in self.entries() {
            let size = dir_size(&entry.dir);
            let unreferenced = !referenced.contains(&entry.digest);
            if unreferenced && now.saturating_sub(entry.record.last_used) > max_age.as_secs() {
                self.discard(&entry.dir);
                freed += size;
            } else {
                kept.push((entry, size));
            }
        }
        let mut total: u64 = kept.iter().map(|(_, size)| size).sum();
        kept.sort_by_key(|(entry, _)| entry.record.last_used);
        for (entry, size) in kept {
            if total <= max_bytes {
                break;
            }
            if !referenced.contains(&entry.digest) {
                self.discard(&entry.dir);
                total -= size;
                freed += size;
            }
        }
        Ok(freed)
    }

    /// Removes every staging directory. Only safe when no build is running (the launcher calls it at start).
    pub fn clean_staging(&self) -> io::Result<()> {
        for name in read_dir_names(&self.staging_dir()) {
            fs::remove_dir_all(self.staging_dir().join(name))?;
        }
        Ok(())
    }
}

fn is_digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A single path component that names a file in the same directory.
fn is_plain_file_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':', '\0'])
        && Path::new(name).file_name().is_some_and(|f| f == name)
}

fn read_dir_names(dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    rd.filter_map(|e| e.ok()).filter_map(|e| e.file_name().into_string().ok()).collect()
}

fn read_record(dir: &Path) -> Option<BuildRecord> {
    let text = fs::read_to_string(dir.join(RECORD_FILE)).ok()?;
    toml::from_str::<BuildRecord>(&text).ok().filter(|r| r.format == CACHE_FORMAT)
}

/// The entry in `dir` if its record names `digest`'s key and its library is a regular file with the recorded hash.
fn read_entry(dir: &Path, digest: &str) -> Option<CachedBuild> {
    let record = read_record(dir)?;
    if record.key.digest() != digest || !is_plain_file_name(&record.library) {
        return None;
    }
    let library = dir.join(&record.library);
    let meta = fs::symlink_metadata(&library).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    let found = super::verify::file_sha256(&library, u64::MAX - 1).ok()?;
    (found == record.library_sha256).then(|| CachedBuild {
        digest: digest.to_owned(),
        dir: dir.to_path_buf(),
        library,
        record,
    })
}

/// Records a use of `found`, at most once an hour so lookups do not rewrite the record every time.
fn touch(found: &mut CachedBuild) {
    let now = now_secs();
    if now.saturating_sub(found.record.last_used) < 3600 {
        return;
    }
    found.record.last_used = now;
    let Ok(text) = toml::to_string(&found.record) else { return };
    let tmp = found.dir.join(format!("{RECORD_FILE}.tmp"));
    if fs::write(&tmp, text).is_ok() && fs::rename(&tmp, found.dir.join(RECORD_FILE)).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

fn copy_synced(from: &Path, to: &Path) -> io::Result<()> {
    let mut src = fs::File::open(from)?;
    let mut dst = fs::OpenOptions::new().write(true).create_new(true).open(to)?;
    io::copy(&mut src, &mut dst)?;
    dst.sync_all()
}

fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Flushes a directory's entries to disk (a no-op where directories cannot be opened, as on Windows).
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

fn dir_size(dir: &Path) -> u64 {
    walkdir::WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("avenue-nb-cache-{name}-{}", uuid::Uuid::new_v4().simple()))
    }

    fn key(source: &str) -> BuildKey {
        BuildKey {
            source_sha256: source.repeat(32),
            api_line: "1.0".into(),
            abi: 1,
            target: "aarch64-apple-darwin".into(),
        }
    }

    fn record(key: &BuildKey, library: &str, bytes: &[u8], last_used: u64) -> BuildRecord {
        BuildRecord {
            format: CACHE_FORMAT,
            key: key.clone(),
            mod_id: "hello_native".into(),
            version: "0.1.0".into(),
            toolchain: "rustc 1.99.1 (58cf8f9c3 2026-10-13)".into(),
            built_at: last_used,
            library: library.into(),
            library_sha256: hex::encode(Sha256::digest(bytes)),
            last_used,
        }
    }

    /// Stages a fake build output (`bytes` as the library, plus build leftovers) and promotes it.
    fn build(cache: &Cache, key: &BuildKey, bytes: &[u8], last_used: u64) -> CachedBuild {
        let staging = cache.stage().unwrap();
        let release = staging.dir().join("t").join("release");
        fs::create_dir_all(release.join("deps")).unwrap();
        fs::write(release.join("deps").join("leftover.rlib"), b"not cached").unwrap();
        let built = release.join("libhello_native.dylib");
        fs::write(&built, bytes).unwrap();
        cache.promote(staging, key, record(key, "libhello_native.dylib", bytes, last_used), &built).unwrap()
    }

    fn dir_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn the_key_digest_is_stable() {
        // sha256("avenue-native-build\nformat=1\nsource=ab…\napi=1.0\nabi=1\ntarget=aarch64-apple-darwin\n")
        assert_eq!(key("ab").digest(), "a4c45eb039492829e40757c04fed877f28a6220e3e5e824e38c4ba69295a6362");
        let root = scratch("layout");
        let cache = Cache::new(&root).unwrap();
        assert_eq!(cache.entry_dir(&key("ab").digest()), root.join("cache").join("a4").join("c45eb039492829e4"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_different_engine_api_is_a_different_key() {
        let base = key("ab");
        let variants = [
            base.clone(),
            BuildKey { api_line: "2.0".into(), ..base.clone() },
            BuildKey { abi: 2, ..base.clone() },
            BuildKey { target: "x86_64-apple-darwin".into(), ..base.clone() },
            BuildKey { source_sha256: "cd".repeat(32), ..base.clone() },
        ];
        let digests: HashSet<String> = variants.iter().map(BuildKey::digest).collect();
        assert_eq!(digests.len(), variants.len(), "every field changes the digest");

        let root = scratch("keys");
        let cache = Cache::new(&root).unwrap();
        let built = build(&cache, &base, b"library for api 1.0", 1);
        assert_eq!(cache.lookup(&base).map(|c| c.library), Some(built.library.clone()));
        for other in &variants[1..] {
            assert_eq!(cache.lookup(other), None, "a build for {base:?} must not serve {other:?}");
        }
        // The engine moved to API 2.0: the old build is reported stale for the new line only.
        assert_eq!(cache.stale("2.0").iter().map(|r| r.key.clone()).collect::<Vec<_>>(), vec![base.clone()]);
        assert!(cache.stale("1.0").is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_failed_build_leaves_the_cache_untouched() {
        let root = scratch("failed");
        let cache = Cache::new(&root).unwrap();
        {
            let staging = cache.stage().unwrap();
            assert!(staging.dir().starts_with(root.join("staging")));
            fs::create_dir_all(staging.dir().join("t/release/deps")).unwrap();
            fs::write(staging.dir().join("t/release/libhalf.dylib"), b"half written").unwrap();
            fs::create_dir_all(staging.dir().join("src")).unwrap();
            assert_eq!(dir_names(&root.join("staging")).len(), 1);
            // The build fails here: the guard drops without a promotion.
        }
        assert!(dir_names(&root.join("staging")).is_empty(), "nothing is left in staging/");
        assert!(dir_names(&root.join("cache")).is_empty(), "nothing reached cache/");
        assert!(cache.entries().is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_promoted_build_holds_only_the_library_and_its_record() {
        let root = scratch("promoted");
        let cache = Cache::new(&root).unwrap();
        let k = key("ab");
        let built = build(&cache, &k, b"the library", 7);
        assert_eq!(built.dir, cache.entry_dir(&k.digest()));
        assert_eq!(dir_names(&built.dir), vec!["build.toml".to_owned(), "libhello_native.dylib".to_owned()]);
        assert_eq!(fs::read(&built.library).unwrap(), b"the library");
        assert!(dir_names(&root.join("staging")).is_empty(), "the staging directory is gone after promotion");
        let found = cache.lookup(&k).unwrap();
        assert_eq!(found.record.mod_id, "hello_native");
        assert_eq!(found.record.library_sha256, hex::encode(Sha256::digest(b"the library")));
        assert!(found.record.last_used > 7, "a lookup refreshes last_used");
        assert_eq!(cache.entries().len(), 1);

        cache.invalidate(&k).unwrap();
        assert_eq!(cache.lookup(&k), None);
        assert!(!built.dir.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_corrupted_cache_entry_is_a_miss() {
        let root = scratch("corrupt");
        let cache = Cache::new(&root).unwrap();
        let k = key("ab");

        // The library changed after it was built.
        let built = build(&cache, &k, b"good library", 1);
        fs::write(&built.library, b"evil library").unwrap();
        assert_eq!(cache.lookup(&k), None);
        assert!(!built.dir.exists(), "the corrupted entry is removed");

        // The library is gone.
        let built = build(&cache, &k, b"good library", 1);
        fs::remove_file(&built.library).unwrap();
        assert_eq!(cache.lookup(&k), None);

        // build.toml is unreadable.
        let built = build(&cache, &k, b"good library", 1);
        fs::write(built.dir.join(RECORD_FILE), b"format = [").unwrap();
        assert_eq!(cache.lookup(&k), None);

        // build.toml is valid but describes another key, or points outside its directory.
        let built = build(&cache, &k, b"good library", 1);
        let mut rec = built.record.clone();
        rec.key.api_line = "9.9".into();
        fs::write(built.dir.join(RECORD_FILE), toml::to_string(&rec).unwrap()).unwrap();
        assert_eq!(cache.lookup(&k), None);
        let built = build(&cache, &k, b"good library", 1);
        fs::write(root.join("outside.dylib"), b"good library").unwrap();
        let mut rec = built.record.clone();
        rec.library = "../../../outside.dylib".into();
        fs::write(built.dir.join(RECORD_FILE), toml::to_string(&rec).unwrap()).unwrap();
        assert_eq!(cache.lookup(&k), None, "a record cannot point outside its entry");

        // A promotion over a corrupted entry replaces it.
        let built = build(&cache, &k, b"good library", 1);
        fs::write(&built.library, b"bit rot").unwrap();
        let fresh = build(&cache, &k, b"rebuilt library", 1);
        assert_eq!(fs::read(&fresh.library).unwrap(), b"rebuilt library");
        assert_eq!(cache.lookup(&k).map(|c| c.record.library_sha256), Some(fresh.record.library_sha256));
        assert!(dir_names(&root.join("staging")).is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_concurrent_promotion_keeps_one_valid_entry() {
        let root = scratch("concurrent");
        let cache = Cache::new(&root).unwrap();
        let k = key("ab");
        let results: Vec<CachedBuild> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..8).map(|_| s.spawn(|| build(&cache, &k, b"same library", 1))).collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let dir = cache.entry_dir(&k.digest());
        assert!(results.iter().all(|r| r.dir == dir && r.library == dir.join("libhello_native.dylib")));
        assert_eq!(cache.entries().len(), 1);
        assert_eq!(dir_names(&dir), vec!["build.toml".to_owned(), "libhello_native.dylib".to_owned()]);
        assert!(cache.lookup(&k).is_some());
        assert!(dir_names(&root.join("staging")).is_empty(), "every losing staging directory is removed");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn gc_keeps_referenced_entries() {
        let root = scratch("gc");
        let cache = Cache::new(&root).unwrap();
        let (old_used, old_unused, fresh_unused) = (key("aa"), key("bb"), key("cc"));
        let a = build(&cache, &old_used, b"referenced but old", 1);
        let b = build(&cache, &old_unused, b"unreferenced and old", 1);
        let c = build(&cache, &fresh_unused, b"unreferenced but fresh", now_secs());
        let referenced: HashSet<String> = [old_used.digest()].into();

        let freed = cache.gc(&referenced, u64::MAX, Duration::from_secs(30 * 24 * 3600)).unwrap();
        assert!(freed >= b"unreferenced and old".len() as u64);
        assert!(a.library.exists(), "a referenced build is kept however old");
        assert!(!b.dir.exists(), "an old unreferenced build is removed");
        assert!(c.library.exists(), "a recently used build is kept");

        // Over the size cap: unreferenced builds go, referenced ones stay even past the cap.
        cache.gc(&referenced, 0, Duration::from_secs(30 * 24 * 3600)).unwrap();
        assert!(a.library.exists());
        assert!(!c.dir.exists());
        assert_eq!(cache.entries().len(), 1);
        fs::remove_dir_all(root).unwrap();
    }
}
