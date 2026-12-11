//! The on-disk cache of compiled wasm modules, so a mod starts by loading machine code instead of compiling its
//! module again on every launch, enable and reload. Play runs only: a deterministic run always compiles.
//!
//! # Layout
//!
//! The cache folder ([`AotCache::dir_for`]) holds `install.key` (32 random bytes made on first use, readable by the
//! player only) and one folder per engine compile setting, named after the first 16 hex digits of the settings'
//! digest. Each entry is `<key>.cwasm`, where the key is the SHA-256 of a domain tag, [`AOT_FORMAT`], the SHA-256 of
//! the module's bytes and the engine settings' digest (compiler target and CPU features, flags, tunables such as
//! fuel and epoch, wasm features and the wasmtime version). An entry is a header followed by the compiled code:
//!
//! | offset | bytes | field |
//! |---|---|---|
//! | 0 | 8 | magic `AVAOT\0\0\x01` |
//! | 8 | 4 | [`AOT_FORMAT`], little-endian |
//! | 12 | 32 | the entry key |
//! | 44 | 8 | the code's length, little-endian |
//! | 52 | 32 | HMAC-SHA256 under the install key of bytes 0..52 and the code |
//! | 84 | | the code, as `wasmtime::Engine::precompile_module` made it |
//!
//! # Why loading an entry is safe
//!
//! Deserializing compiled code runs it as machine code, so the cache is trusted at the level of the game binary and
//! an entry is used only when everything proves this cache wrote it for this exact module and engine:
//!
//! - the key binds the code to the module's bytes and to the engine's settings, and is checked against the header;
//! - the MAC under the per-install random key proves the file was written by this cache on this install: a flipped
//!   bit, a truncated write, a folder synced from another machine, or a file a mod package or another program
//!   dropped there without reading `install.key` is refused before a byte of it is deserialized;
//! - a symlinked or oversized entry is refused, and the file is read whole into memory (never mapped), so another
//!   process rewriting it afterwards cannot change code already loaded;
//! - the folder sits beside the settings folder, outside the mods folder and every folder a package is unpacked
//!   into, and only `.wasm` is ever accepted from a package.
//!
//! An attacker who can already read `install.key` and write the player's profile can also replace the game binary;
//! that is out of scope.
//!
//! A refused entry is deleted, the module compiled again and the entry written again; the outcome says why.
//! Entries are written to a temporary file, flushed and renamed into place, so a reader never sees half an entry.

use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

use crate::paths::ModPaths;
use crate::runtime::limits::{AOT_CACHE_BYTES, CODE_BYTES};

/// Set to `off` (or `0`, `false`, `no`) to turn the cache off.
pub(crate) const AOT_ENV: &str = "AVENUE_WASM_AOT";
/// A folder to keep the cache in instead of the one beside the settings folder.
pub(crate) const AOT_DIR_ENV: &str = "AVENUE_WASM_AOT_DIR";
/// The version of the entry header; a change makes every older entry a miss.
const AOT_FORMAT: u32 = 1;
const MAGIC: [u8; 8] = *b"AVAOT\0\0\x01";
/// Separates the cache's key derivation from any other use of SHA-256 over the same bytes.
const KEY_DOMAIN: &[u8] = b"avenue-aot-v1";
/// The bytes before the compiled code.
pub(crate) const HEADER_BYTES: usize = 84;
/// The bytes of the header the MAC covers (everything before the MAC itself).
const SIGNED_HEADER_BYTES: usize = 52;
const KEY_FILE: &str = "install.key";
const ENTRY_EXTENSION: &str = "cwasm";
/// The largest entry read: compiled code is a few times its module, and a module may be [`CODE_BYTES`].
const MAX_ENTRY_BYTES: u64 = CODE_BYTES * 8;
/// A temporary file this old is left over from a crash, never one being written.
const STALE_TEMPORARY: Duration = Duration::from_secs(10 * 60);
/// The hex digits of the settings digest that name a settings folder.
const COMPAT_DIGITS: usize = 16;

/// The cache folder and the key that signs its entries. Cheap to clone; any thread may use it.
#[derive(Clone)]
pub(crate) struct AotCache {
    root: PathBuf,
    mac_key: [u8; 32],
}

impl fmt::Debug for AotCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The key stays out of logs.
        f.debug_struct("AotCache").field("root", &self.root).finish_non_exhaustive()
    }
}

/// What a load or a precompile found in the cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CacheOutcome {
    /// A valid entry was there: nothing was compiled.
    Hit,
    /// No entry: the module was compiled, and stored unless the write failed (the module loads either way).
    Miss { stored: bool },
    /// An entry was there but refused: it was deleted, the module compiled again and stored again unless the
    /// write failed.
    Rejected { reason: RejectReason, stored: bool },
}

impl fmt::Display for CacheOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let unstored = |stored: bool| if stored { "" } else { " (the entry could not be written)" };
        match self {
            CacheOutcome::Hit => f.write_str("loaded from the compile cache"),
            CacheOutcome::Miss { stored } => write!(f, "compiled{}", unstored(*stored)),
            CacheOutcome::Rejected { reason, stored } => {
                write!(f, "compiled again: the cached entry was refused ({reason}){}", unstored(*stored))
            }
        }
    }
}

/// Why an entry was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RejectReason {
    /// A symlink, a folder or anything else but a regular file.
    NotAFile,
    /// Larger than any entry the cache writes.
    TooLarge,
    /// The file could not be read.
    Unreadable,
    /// Shorter than its header, or than the code length the header gives.
    Truncated,
    BadMagic,
    /// Written by another version of the header.
    HeaderVersion,
    /// The header names another module or engine.
    KeyMismatch,
    /// Not signed by this install: corrupted, copied from elsewhere or planted.
    BadMac,
    /// Signed, but wasmtime refused the code (a wasmtime of another build).
    Deserialize,
}

impl fmt::Display for RejectReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            RejectReason::NotAFile => "not a regular file",
            RejectReason::TooLarge => "too large",
            RejectReason::Unreadable => "unreadable",
            RejectReason::Truncated => "truncated",
            RejectReason::BadMagic => "not a cache entry",
            RejectReason::HeaderVersion => "another header version",
            RejectReason::KeyMismatch => "made for another module or engine",
            RejectReason::BadMac => "not signed by this install",
            RejectReason::Deserialize => "refused by wasmtime",
        })
    }
}

impl AotCache {
    /// The cache folder for `paths`, from the environment: `None` when [`AOT_ENV`] turns the cache off.
    pub(crate) fn dir_for(paths: &ModPaths) -> Option<PathBuf> {
        Self::resolve_dir(paths, std::env::var_os(AOT_ENV), std::env::var_os(AOT_DIR_ENV))
    }

    /// The rule of [`AotCache::dir_for`] with the two variables given (an empty one counts as unset):
    /// `ModCache/wasm-aot` beside the settings folder, or [`AOT_DIR_ENV`]'s folder.
    pub(crate) fn resolve_dir(paths: &ModPaths, switch: Option<OsString>, dir: Option<OsString>) -> Option<PathBuf> {
        let off = switch
            .and_then(|value| value.into_string().ok())
            .is_some_and(|value| ["off", "0", "false", "no"].contains(&value.to_ascii_lowercase().as_str()));
        if off {
            return None;
        }
        match dir.filter(|value| !value.is_empty()) {
            Some(dir) => Some(PathBuf::from(dir)),
            None => {
                let settings = &paths.settings_dir;
                Some(settings.parent().unwrap_or(settings).join("ModCache").join("wasm-aot"))
            }
        }
    }

    /// The cache of `paths` ([`AotCache::dir_for`]), opened; `None` when it is off or its folder is not usable.
    pub(crate) fn for_paths(paths: &ModPaths) -> Option<AotCache> {
        AotCache::open(Self::dir_for(paths)?).ok()
    }

    /// Opens the cache in `root`, making the folder (owner-only on unix) and the install key when missing. A key file
    /// that is not a regular file of 32 bytes is replaced, which turns every entry signed with the old one into a
    /// refusal.
    pub(crate) fn open(root: PathBuf) -> io::Result<AotCache> {
        make_private_dir(&root)?;
        let mac_key = install_key(&root.join(KEY_FILE))?;
        Ok(AotCache { root, mac_key })
    }

    /// The module for `wasm`, from its entry when a valid one is there, else compiled and stored.
    pub(crate) fn load_or_compile(
        &self,
        engine: &wasmtime::Engine,
        wasm: &[u8],
    ) -> wasmtime::Result<(wasmtime::Module, CacheOutcome)> {
        let key = entry_key(engine, wasm);
        let path = self.entry_path(engine, &key);
        let refused = match self.read_entry(&path, &key) {
            Ok(Some(entry)) => match deserialize_cached(engine, &entry[HEADER_BYTES..]) {
                Ok(module) => return Ok((module, CacheOutcome::Hit)),
                Err(_) => Some(RejectReason::Deserialize),
            },
            Ok(None) => None,
            Err(reason) => Some(reason),
        };
        let code = jit(engine, wasm)?;
        let stored = self.replace(engine, &path, &key, &code, refused.is_some());
        // SAFETY: `code` was made by `precompile_module` of this very engine a moment ago and never left memory.
        let module = unsafe { wasmtime::Module::deserialize(engine, &code)? };
        Ok((module, outcome(refused, stored)))
    }

    /// Compiles `wasm` into the cache unless a valid entry is already there, without loading it: used off the game
    /// thread, so the game's own load of the same bytes is a hit.
    pub(crate) fn precompile(&self, engine: &wasmtime::Engine, wasm: &[u8]) -> wasmtime::Result<CacheOutcome> {
        let key = entry_key(engine, wasm);
        let path = self.entry_path(engine, &key);
        let refused = match self.read_entry(&path, &key) {
            Ok(Some(_)) => return Ok(CacheOutcome::Hit),
            Ok(None) => None,
            Err(reason) => Some(reason),
        };
        let code = jit(engine, wasm)?;
        let stored = self.replace(engine, &path, &key, &code, refused.is_some());
        Ok(outcome(refused, stored))
    }

    /// Drops what no engine like `engine` can load (the folders of other settings, temporary files left by a crash)
    /// and keeps the entries under [`AOT_CACHE_BYTES`], oldest first. Only files and folders the cache names itself
    /// are touched.
    pub(crate) fn sweep(&self, engine: &wasmtime::Engine) {
        self.sweep_to(engine, AOT_CACHE_BYTES);
    }

    /// [`AotCache::sweep`] with another byte limit.
    pub(crate) fn sweep_to(&self, engine: &wasmtime::Engine, limit: u64) {
        let current = compat_dir_name(engine);
        let Ok(folders) = fs::read_dir(&self.root) else { return };
        for folder in folders.flatten() {
            let name = folder.file_name();
            let Some(name) = name.to_str() else { continue };
            if name != current && is_hex(name, COMPAT_DIGITS) && folder.file_type().is_ok_and(|kind| kind.is_dir()) {
                for (path, _, _) in own_files(&folder.path()) {
                    let _ = fs::remove_file(path);
                }
                // Fails, and keeps the folder, when something the cache did not make is left in it.
                let _ = fs::remove_dir(folder.path());
            }
        }
        let now = SystemTime::now();
        let mut entries = Vec::new();
        for (path, length, modified) in own_files(&self.root.join(&current)) {
            if is_temporary(&path) {
                if now.duration_since(modified).is_ok_and(|age| age > STALE_TEMPORARY) {
                    let _ = fs::remove_file(path);
                }
            } else {
                entries.push((modified, path, length));
            }
        }
        let mut total: u64 = entries.iter().map(|(_, _, length)| length).sum();
        entries.sort();
        for (_, path, length) in entries {
            if total <= limit {
                break;
            }
            if fs::remove_file(path).is_ok() {
                total -= length;
            }
        }
    }

    fn entry_path(&self, engine: &wasmtime::Engine, key: &[u8; 32]) -> PathBuf {
        self.root.join(compat_dir_name(engine)).join(format!("{}.{ENTRY_EXTENSION}", hex(key)))
    }

    /// The entry at `path`, header included, when it is a regular file this cache signed for `key`; `None` when
    /// there is none.
    fn read_entry(&self, path: &Path, key: &[u8; 32]) -> Result<Option<Vec<u8>>, RejectReason> {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(RejectReason::Unreadable),
        };
        if !metadata.file_type().is_file() {
            return Err(RejectReason::NotAFile);
        }
        if metadata.len() > MAX_ENTRY_BYTES {
            return Err(RejectReason::TooLarge);
        }
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|file| file.take(MAX_ENTRY_BYTES + 1).read_to_end(&mut bytes))
            .map_err(|_| RejectReason::Unreadable)?;
        if u64::try_from(bytes.len()).map_or(true, |length| length > MAX_ENTRY_BYTES) {
            return Err(RejectReason::TooLarge);
        }
        let header = bytes.get(..HEADER_BYTES).ok_or(RejectReason::Truncated)?;
        if header[..8] != MAGIC {
            return Err(RejectReason::BadMagic);
        }
        if header[8..12] != AOT_FORMAT.to_le_bytes() {
            return Err(RejectReason::HeaderVersion);
        }
        if header[12..44] != key[..] {
            return Err(RejectReason::KeyMismatch);
        }
        let length = u64::from_le_bytes(header[44..52].try_into().map_err(|_| RejectReason::Truncated)?);
        let code = &bytes[HEADER_BYTES..];
        if u64::try_from(code.len()).map_or(true, |found| found != length) {
            return Err(RejectReason::Truncated);
        }
        if !same(&hmac_sha256(&self.mac_key, &[&header[..SIGNED_HEADER_BYTES], code]), &header[SIGNED_HEADER_BYTES..]) {
            return Err(RejectReason::BadMac);
        }
        Ok(Some(bytes))
    }

    /// Writes the entry (deleting a refused one first), then sweeps; whether it was stored.
    fn replace(&self, engine: &wasmtime::Engine, path: &Path, key: &[u8; 32], code: &[u8], refused: bool) -> bool {
        if refused {
            let _ = fs::remove_file(path);
        }
        let stored = self.store(path, key, code).is_ok();
        if stored {
            self.sweep(engine);
        }
        stored
    }

    /// Writes an entry atomically: a fresh temporary file beside it, flushed to disk, then renamed into place.
    fn store(&self, path: &Path, key: &[u8; 32], code: &[u8]) -> io::Result<()> {
        let folder = path.parent().ok_or_else(|| io::Error::other("an entry has a folder"))?;
        make_private_dir(folder)?;
        let mut header = Vec::with_capacity(HEADER_BYTES);
        header.extend_from_slice(&MAGIC);
        header.extend_from_slice(&AOT_FORMAT.to_le_bytes());
        header.extend_from_slice(key);
        header.extend_from_slice(&u64::try_from(code.len()).map_err(io::Error::other)?.to_le_bytes());
        let mac = hmac_sha256(&self.mac_key, &[&header, code]);
        header.extend_from_slice(&mac);
        let temporary = temporary_beside(path)?;
        let written = (|| {
            let mut file = create_private(&temporary)?;
            file.write_all(&header)?;
            file.write_all(code)?;
            file.sync_all()
        })();
        #[cfg(test)]
        if probe::STOP_BEFORE_RENAME.with(std::cell::Cell::get) {
            return Err(io::Error::other("stopped before the rename"));
        }
        let renamed = written.and_then(|()| fs::rename(&temporary, path));
        if renamed.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        renamed
    }
}

fn outcome(refused: Option<RejectReason>, stored: bool) -> CacheOutcome {
    match refused {
        Some(reason) => CacheOutcome::Rejected { reason, stored },
        None => CacheOutcome::Miss { stored },
    }
}

/// Compiles `wasm` to the code an entry holds. Every compile of the cache goes through here.
fn jit(engine: &wasmtime::Engine, wasm: &[u8]) -> wasmtime::Result<Vec<u8>> {
    #[cfg(test)]
    count_jit();
    engine.precompile_module(wasm)
}

/// Loads code read from an entry that passed every check of [`AotCache::read_entry`].
fn deserialize_cached(engine: &wasmtime::Engine, code: &[u8]) -> wasmtime::Result<wasmtime::Module> {
    #[cfg(test)]
    probe::CACHED_LOADS.with(|count| count.set(count.get() + 1));
    // SAFETY: the code is trusted only because its MAC under this install's key proves this cache wrote it, from
    // `precompile_module` of an engine with the same settings as `engine` (the entry key binds both), and it is an
    // owned in-memory copy, so no other process can change it while it is loaded. wasmtime also checks its own
    // header (version and settings) and refuses a mismatch with an error.
    unsafe { wasmtime::Module::deserialize(engine, code) }
}

/// The key of the entry for `wasm` compiled by `engine`.
pub(crate) fn entry_key(engine: &wasmtime::Engine, wasm: &[u8]) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(KEY_DOMAIN);
    digest.update(AOT_FORMAT.to_le_bytes());
    digest.update(Sha256::digest(wasm));
    digest.update(compat_digest(engine));
    digest.finalize().into()
}

/// The digest of everything in `engine`'s settings that compiled code depends on.
fn compat_digest(engine: &wasmtime::Engine) -> [u8; 32] {
    let mut hasher = Sha256Hasher(Sha256::new());
    engine.precompile_compatibility_hash().hash(&mut hasher);
    hasher.0.finalize().into()
}

/// The name of the folder of `engine`'s settings.
fn compat_dir_name(engine: &wasmtime::Engine) -> String {
    hex(&compat_digest(engine))[..COMPAT_DIGITS].to_owned()
}

/// Feeds what `Hash` writes into SHA-256, so the settings digest is stable for one build on one machine.
struct Sha256Hasher(Sha256);

impl Hasher for Sha256Hasher {
    fn finish(&self) -> u64 {
        let digest = self.0.clone().finalize();
        let mut first = [0; 8];
        first.copy_from_slice(&digest[..8]);
        u64::from_le_bytes(first)
    }

    fn write(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }
}

/// HMAC-SHA256 (RFC 2104) of the concatenated `parts` under `key`.
pub(crate) fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|byte| byte ^ 0x36));
    for part in parts {
        inner.update(part);
    }
    let mut outer = Sha256::new();
    outer.update(block.map(|byte| byte ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// Compares two MACs in time that does not depend on where they first differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |difference, (x, y)| difference | (x ^ y)) == 0
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    text
}

fn is_hex(name: &str, digits: usize) -> bool {
    name.len() == digits && name.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Whether `path` is one of the cache's temporary files (`<key>.cwasm.tmp.<pid>.<random>`).
fn is_temporary(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.contains(&format!(".{ENTRY_EXTENSION}.tmp.")))
}

/// The regular files in `folder` the cache names itself (entries and their temporary files), with their length and
/// modification time.
fn own_files(folder: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let Ok(read) = fs::read_dir(folder) else { return Vec::new() };
    read.flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            let stem = name.split_once('.').map_or(name, |(stem, _)| stem);
            let ours = is_hex(stem, 64)
                && (name == format!("{stem}.{ENTRY_EXTENSION}")
                    || name.starts_with(&format!("{stem}.{ENTRY_EXTENSION}.tmp.")));
            let metadata = entry.metadata().ok().filter(|metadata| metadata.file_type().is_file())?;
            ours.then(|| (entry.path(), metadata.len(), metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH)))
        })
        .collect()
}

/// A fresh temporary name beside `path`, unique to this process and call.
fn temporary_beside(path: &Path) -> io::Result<PathBuf> {
    let mut random = [0u8; 8];
    getrandom::fill(&mut random).map_err(|error| io::Error::other(error.to_string()))?;
    let name =
        path.file_name().and_then(|name| name.to_str()).ok_or_else(|| io::Error::other("an entry has a name"))?;
    Ok(path.with_file_name(format!("{name}.tmp.{}.{}", std::process::id(), hex(&random))))
}

/// Makes `folder` and its parents; on unix the folder itself is readable by its owner only.
fn make_private_dir(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Creates a new file that must not exist yet; on unix readable by its owner only.
fn create_private(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// The install key at `path`: read when it is a regular file of 32 bytes, else made. Two processes making it at once
/// agree on one: the key is written whole to a temporary file and linked into place only when no key exists, so the
/// loser reads the winner's.
fn install_key(path: &Path) -> io::Result<[u8; 32]> {
    if let Some(key) = read_key(path) {
        return Ok(key);
    }
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).map_err(|error| io::Error::other(error.to_string()))?;
    let temporary = temporary_beside(path)?;
    let made = (|| {
        let mut file = create_private(&temporary)?;
        file.write_all(&key)?;
        file.sync_all()?;
        match fs::hard_link(&temporary, path) {
            Ok(()) => Ok(key),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => match read_key(path) {
                Some(theirs) => Ok(theirs),
                // The file there is no key: it is replaced.
                None => fs::rename(&temporary, path).map(|()| key),
            },
            // A file system without hard links.
            Err(_) => fs::rename(&temporary, path).map(|()| key),
        }
    })();
    let _ = fs::remove_file(&temporary);
    made
}

fn read_key(path: &Path) -> Option<[u8; 32]> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file() || metadata.len() != 32 {
        return None;
    }
    fs::read(path).ok()?.try_into().ok()
}

#[cfg(test)]
fn count_jit() {
    probe::JIT_COMPILES.with(|count| count.set(count.get() + 1));
}

/// Counters and switches the tests read and set, per thread.
#[cfg(test)]
pub(crate) mod probe {
    use std::cell::Cell;

    thread_local! {
        /// Modules this thread compiled from wasm.
        pub(crate) static JIT_COMPILES: Cell<usize> = const { Cell::new(0) };
        /// Entries this thread deserialized from the cache.
        pub(crate) static CACHED_LOADS: Cell<usize> = const { Cell::new(0) };
        /// Makes this thread's next writes stop after the flush, before the rename.
        pub(crate) static STOP_BEFORE_RENAME: Cell<bool> = const { Cell::new(false) };
    }
}

/// Modules this thread compiled from wasm, in the cache or not.
#[cfg(test)]
pub(crate) fn jit_compiles() -> usize {
    probe::JIT_COMPILES.with(Cell::get)
}

/// Entries this thread deserialized from the cache.
#[cfg(test)]
pub(crate) fn cached_loads() -> usize {
    probe::CACHED_LOADS.with(Cell::get)
}

/// Makes this thread's writes stop after the flush and before the rename, as a crash there would.
#[cfg(test)]
pub(crate) fn stop_before_rename(stop: bool) {
    probe::STOP_BEFORE_RENAME.with(|flag| flag.set(stop));
}

#[cfg(test)]
use std::cell::Cell;
