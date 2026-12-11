//! Unpacking a source package without trusting anything in it.
//!
//! A source package is a gzip'd tar holding `avenue-source.toml`, `mod.toml`, `src.tar` (the exact `git archive` of
//! the mod at its commit) and `deps/` (the vendored dependencies). Both tars are unpacked with the same rules:
//! - only regular files and directories; links, devices, FIFOs and sparse files are refused;
//! - every path component must be a plain name that is valid on every platform: no `..`, no root, no `\`, no `:`
//!   (Windows alternate data streams), no control characters, no trailing dot or space, no Windows device name
//!   (`CON`, `COM1.txt`, ...), at most 255 bytes;
//! - two names that differ only by case are refused, since they would overwrite each other on macOS and Windows;
//! - entry count, file size, total size and depth are capped, and so are the decompressed bytes read;
//! - files are created new (never opened through an existing name), with fixed permissions and no stored times.
//!
//! Finally the whole tree is walked once more and refused if anything in it is a link.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::verify::{SourceListing, file_sha256};

/// The `avenue-source.toml` format.
pub const SOURCE_FORMAT: u32 = 1;
/// The package's own description.
pub const SOURCE_MANIFEST: &str = "avenue-source.toml";

/// Caps on what one tar may unpack.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub max_entries: usize,
    pub max_total: u64,
    pub max_file: u64,
    pub max_depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_entries: 50_000, max_total: 512 << 20, max_file: 64 << 20, max_depth: 32 }
    }
}

/// `avenue-source.toml`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
pub struct SourceManifest {
    pub format: u32,
    pub id: String,
    pub version: String,
    pub commit: String,
    #[serde(default)]
    pub repo_path: String,
    pub tree_sha256: String,
    #[serde(default)]
    pub lock_sha256: String,
    pub abi: u32,
    /// The cargo package to build.
    pub package: String,
    /// Its library name (the file is `lib<lib>.dylib`, `lib<lib>.so` or `<lib>.dll`).
    pub lib: String,
    #[serde(default)]
    pub toolchain_min: String,
}

/// An unpacked source package.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Extracted {
    /// The directory both tars were unpacked under.
    pub root: PathBuf,
    /// The outer package (`avenue-source.toml`, `mod.toml`, `src.tar`, `deps/`).
    pub package_dir: PathBuf,
    /// The mod's source tree (the unpacked `src.tar`); its `Cargo.toml` is the crate to build.
    pub src_dir: PathBuf,
    /// `deps/`: `registry/` (a cargo local registry) and `vendor/` (cargo directory sources).
    pub deps_dir: PathBuf,
    pub manifest: SourceManifest,
}

/// Why a package was refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExtractError {
    /// An entry that could write outside the destination, or that is not a plain file or directory.
    Unsafe {
        entry: String,
        why: String,
    },
    /// Too many entries, too many bytes, or too deep.
    Limit(String),
    /// `avenue-source.toml` (or the package layout) is missing or malformed.
    Manifest(String),
    /// The package does not describe what the signed listing says.
    Mismatch(String),
    Io(String),
}

impl fmt::Display for ExtractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsafe { entry, why } => write!(f, "the source package entry {entry:?} is refused: {why}"),
            Self::Limit(why) => write!(f, "the source package is too large: {why}"),
            Self::Manifest(why) => write!(f, "the source package is malformed: {why}"),
            Self::Mismatch(why) => write!(f, "the source package does not match its signed listing: {why}"),
            Self::Io(e) => write!(f, "the source package could not be unpacked: {e}"),
        }
    }
}

impl std::error::Error for ExtractError {}

impl From<io::Error> for ExtractError {
    fn from(e: io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

/// The only names allowed at the top of a source package.
const PACKAGE_MEMBERS: [&str; 4] = [SOURCE_MANIFEST, "mod.toml", "src.tar", "deps"];
/// The largest `avenue-source.toml` read.
const MAX_MANIFEST_BYTES: u64 = 64 << 10;

/// Unpacks the source package `tar_gz` into `dest/pkg` and its `src.tar` into `dest/src`, and checks both against
/// the signed `listing`.
pub fn extract_package(
    tar_gz: &Path,
    dest: &Path,
    listing: &SourceListing,
    limits: &Limits,
) -> Result<Extracted, ExtractError> {
    let package_dir = dest.join("pkg");
    let src_dir = dest.join("src");
    fs::create_dir_all(&package_dir)?;
    let reader = flate2::read::GzDecoder::new(io::BufReader::new(File::open(tar_gz)?));
    unpack(reader, &package_dir, limits, Some(&PACKAGE_MEMBERS))?;
    refuse_links(&package_dir)?;

    let manifest = read_manifest(&package_dir.join(SOURCE_MANIFEST))?;
    check_manifest(&manifest, listing)?;
    if !is_regular_file(&package_dir.join("mod.toml")) {
        return Err(ExtractError::Manifest("mod.toml is missing".into()));
    }
    let src_tar = package_dir.join("src.tar");
    if !is_regular_file(&src_tar) {
        return Err(ExtractError::Manifest("src.tar is missing".into()));
    }
    let tree = file_sha256(&src_tar, limits.max_file).map_err(|e| ExtractError::Limit(e.to_string()))?;
    if tree != manifest.tree_sha256 || tree != listing.tree_sha256 {
        return Err(ExtractError::Mismatch(format!(
            "src.tar has SHA-256 {tree}, the package says {} and the signed listing {}",
            manifest.tree_sha256, listing.tree_sha256
        )));
    }

    let deps_dir = package_dir.join("deps");
    for sub in ["registry/index", "vendor"] {
        create_dirs(&package_dir, &format!("deps/{sub}").split('/').collect::<Vec<_>>())?;
    }
    fs::create_dir_all(&src_dir)?;
    extract_src_tar(&src_tar, &src_dir, limits)?;
    Ok(Extracted { root: dest.to_path_buf(), package_dir, src_dir, deps_dir, manifest })
}

/// Unpacks a plain tar (the mod's `src.tar`) into `dest`.
pub fn extract_src_tar(src_tar: &Path, dest: &Path, limits: &Limits) -> Result<(), ExtractError> {
    unpack(io::BufReader::new(File::open(src_tar)?), dest, limits, None)?;
    refuse_links(dest)
}

/// Unpacks every entry of `reader` into `dest` under the module's rules.
pub fn extract_tar(reader: impl Read, dest: &Path, limits: &Limits) -> Result<(), ExtractError> {
    unpack(reader, dest, limits, None)?;
    refuse_links(dest)
}

fn read_manifest(path: &Path) -> Result<SourceManifest, ExtractError> {
    if !is_regular_file(path) {
        return Err(ExtractError::Manifest(format!("{SOURCE_MANIFEST} is missing")));
    }
    let mut text = String::new();
    File::open(path)?.take(MAX_MANIFEST_BYTES).read_to_string(&mut text)?;
    let manifest: SourceManifest =
        toml::from_str(&text).map_err(|e| ExtractError::Manifest(format!("{SOURCE_MANIFEST}: {e}")))?;
    if manifest.format != SOURCE_FORMAT {
        return Err(ExtractError::Manifest(format!("unknown source package format {}", manifest.format)));
    }
    for (what, name) in [("package", &manifest.package), ("lib", &manifest.lib)] {
        if name.is_empty()
            || name.len() > 64
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(ExtractError::Manifest(format!("{what} {name:?} is not a crate name")));
        }
    }
    Ok(manifest)
}

fn check_manifest(m: &SourceManifest, l: &SourceListing) -> Result<(), ExtractError> {
    for (what, inner, signed) in
        [("id", &m.id, &l.id), ("version", &m.version, &l.version), ("commit", &m.commit, &l.commit)]
    {
        if inner != signed {
            return Err(ExtractError::Mismatch(format!("the package is {what} {inner:?}, the listing {signed:?}")));
        }
    }
    if m.abi != l.abi {
        return Err(ExtractError::Mismatch(format!("the package is native ABI {}, the listing {}", m.abi, l.abi)));
    }
    Ok(())
}

fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

/// Stops reading after a fixed number of bytes and remembers that it did, so the unpacker can tell a cut-off
/// stream (a decompression bomb, a huge GNU long name) from a malformed one.
struct CappedReader<R> {
    inner: R,
    left: u64,
    hit: std::rc::Rc<std::cell::Cell<bool>>,
}

impl<R: Read> Read for CappedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            self.hit.set(true);
            return Err(io::Error::other("the decompressed package is larger than its cap"));
        }
        let want = buf.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        let n = self.inner.read(&mut buf[..want])?;
        self.left -= n as u64;
        Ok(n)
    }
}

fn unsafe_entry(entry: &str, why: impl Into<String>) -> ExtractError {
    ExtractError::Unsafe { entry: entry.to_owned(), why: why.into() }
}

fn unpack(reader: impl Read, dest: &Path, limits: &Limits, members: Option<&[&str]>) -> Result<(), ExtractError> {
    // Headers, padding and extension records on top of the file bytes themselves.
    let cap = limits.max_total.saturating_add((limits.max_entries as u64 + 16).saturating_mul(4096));
    let hit = std::rc::Rc::new(std::cell::Cell::new(false));
    let capped = CappedReader { inner: reader, left: cap, hit: hit.clone() };
    let stream_error = |e: io::Error| {
        if hit.get() {
            ExtractError::Limit(format!("more than {cap} decompressed bytes"))
        } else {
            ExtractError::Io(e.to_string())
        }
    };
    let mut archive = tar::Archive::new(capped);
    // Every name seen, lowercased, with its exact spelling and whether it is a directory.
    let mut names: std::collections::HashMap<String, (String, bool)> = std::collections::HashMap::new();
    let (mut count, mut total) = (0usize, 0u64);
    for entry in archive.entries().map_err(stream_error)? {
        let mut entry = entry.map_err(stream_error)?;
        let raw = entry.path_bytes().into_owned();
        let name =
            String::from_utf8(raw).map_err(|e| unsafe_entry(&String::from_utf8_lossy(e.as_bytes()), "not UTF-8"))?;
        let kind = entry.header().entry_type();
        let is_dir = match kind {
            tar::EntryType::Regular => false,
            tar::EntryType::Directory => true,
            // Archive-wide metadata (a commit id): nothing is written for it.
            tar::EntryType::XGlobalHeader => continue,
            other => return Err(unsafe_entry(&name, format!("{other:?} entries are not allowed"))),
        };
        count += 1;
        if count > limits.max_entries {
            return Err(ExtractError::Limit(format!("more than {} entries", limits.max_entries)));
        }
        let parts = components(&name, is_dir).map_err(|why| unsafe_entry(&name, why))?;
        if parts.len() > limits.max_depth {
            return Err(ExtractError::Limit(format!("{name:?} is deeper than {} levels", limits.max_depth)));
        }
        if let Some(members) = members
            && !members.contains(&parts[0])
        {
            return Err(unsafe_entry(&name, "not part of the source package layout"));
        }
        for depth in 1..parts.len() {
            let prefix = parts[..depth].join("/");
            match names.get(&prefix.to_lowercase()) {
                Some((spelled, true)) if *spelled == prefix => {}
                Some(_) => return Err(unsafe_entry(&name, "collides with another name that differs only by case")),
                None => {
                    names.insert(prefix.to_lowercase(), (prefix, true));
                }
            }
        }
        let path_key = parts.join("/");
        match names.get(&path_key.to_lowercase()) {
            Some((spelled, true)) if is_dir && *spelled == path_key => {}
            Some(_) => return Err(unsafe_entry(&name, "collides with another name that differs only by case")),
            None => {
                names.insert(path_key.to_lowercase(), (path_key, is_dir));
            }
        }

        if is_dir {
            create_dirs(dest, &parts)?;
            continue;
        }
        let size = entry.header().entry_size().map_err(|e| unsafe_entry(&name, e.to_string()))?;
        if size > limits.max_file {
            return Err(ExtractError::Limit(format!("{name:?} is larger than {} bytes", limits.max_file)));
        }
        if total.saturating_add(size) > limits.max_total {
            return Err(ExtractError::Limit(format!("more than {} bytes in all", limits.max_total)));
        }
        create_dirs(dest, &parts[..parts.len() - 1])?;
        let path = parts.iter().fold(dest.to_path_buf(), |p, c| p.join(c));
        let mut out = create_new_file(&path).map_err(|e| unsafe_entry(&name, format!("cannot be created: {e}")))?;
        let written = io::copy(&mut (&mut entry).take(size), &mut out).map_err(stream_error)?;
        total += written;
    }
    Ok(())
}

/// The components of an entry name, each checked by [`safe_component`]. A directory may end in `/`.
fn components(name: &str, is_dir: bool) -> Result<Vec<&str>, String> {
    let trimmed = if is_dir { name.strip_suffix('/').unwrap_or(name) } else { name };
    if trimmed.is_empty() {
        return Err("an empty name".into());
    }
    if trimmed.starts_with('/') {
        return Err("an absolute path".into());
    }
    trimmed.split('/').map(|c| safe_component(c).map(|()| c)).collect()
}

/// One path component that is a plain, portable file name.
fn safe_component(c: &str) -> Result<(), String> {
    if c.is_empty() {
        return Err("an empty path component".into());
    }
    if c == "." || c == ".." {
        return Err("a relative path component".into());
    }
    if c.len() > 255 {
        return Err("a component longer than 255 bytes".into());
    }
    if c.chars().any(|ch| ch.is_control() || matches!(ch, '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')) {
        return Err("a character that is not allowed in file names".into());
    }
    if c.ends_with('.') || c.ends_with(' ') {
        return Err("a name ending in a dot or a space".into());
    }
    if is_windows_device(c) {
        return Err("a Windows device name".into());
    }
    Ok(())
}

/// `CON`, `PRN`, `AUX`, `NUL`, `CONIN$`, `CONOUT$`, `COM0`-`COM9` and `LPT0`-`LPT9` (also with superscript 1-3), with
/// any extension and in any case: Windows opens the device instead of a file.
fn is_windows_device(c: &str) -> bool {
    let stem = c.split('.').next().unwrap_or(c).trim_end_matches(' ').to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    let port = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"));
    port.is_some_and(|n| {
        matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "\u{b9}" | "\u{b2}" | "\u{b3}")
    })
}

/// Creates `dest/<parts...>` one level at a time, refusing any existing level that is not a real directory.
fn create_dirs(dest: &Path, parts: &[&str]) -> Result<(), ExtractError> {
    let mut path = dest.to_path_buf();
    for part in parts {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(m) if m.file_type().is_dir() => {}
            Ok(_) => return Err(unsafe_entry(&path.to_string_lossy(), "a path level is not a directory")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir(&path)?,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// A new file at `path`: never opened through an existing name or link, with fixed permissions.
fn create_new_file(path: &Path) -> io::Result<File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o644).custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path)
}

/// Refuses a tree that holds any link or (on Windows) reparse point.
fn refuse_links(dir: &Path) -> Result<(), ExtractError> {
    for entry in walkdir::WalkDir::new(dir).follow_links(false) {
        let entry = entry.map_err(|e| ExtractError::Io(e.to_string()))?;
        let shown = entry.path().strip_prefix(dir).unwrap_or(entry.path()).to_string_lossy().into_owned();
        if entry.file_type().is_symlink() {
            return Err(unsafe_entry(&shown, "a link in the unpacked tree"));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            let attributes = entry.metadata().map_err(|e| ExtractError::Io(e.to_string()))?.file_attributes();
            if attributes & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(unsafe_entry(&shown, "a reparse point in the unpacked tree"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use sha2::{Digest, Sha256};
    use tar::{EntryType, Header};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("avenue-nb-extract-{name}-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// One tar entry written with raw header bytes, so names a well-behaved tar writer refuses can be made.
    struct Raw<'a> {
        name: &'a [u8],
        kind: EntryType,
        data: &'a [u8],
        link: &'a [u8],
    }

    fn file(name: &str, data: &'static [u8]) -> Raw<'static> {
        Raw { name: name.to_owned().leak().as_bytes(), kind: EntryType::Regular, data, link: b"" }
    }

    fn dir(name: &str) -> Raw<'static> {
        Raw { name: name.to_owned().leak().as_bytes(), kind: EntryType::Directory, data: b"", link: b"" }
    }

    fn tar_bytes(entries: &[Raw<'_>]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for e in entries {
            if e.name.len() > 100 {
                // Names longer than the header field travel in a GNU long-name record before the entry.
                let mut long = Header::new_gnu();
                long.as_gnu_mut().unwrap().name[..13].copy_from_slice(b"././@LongLink");
                long.set_entry_type(EntryType::GNULongName);
                long.set_size(e.name.len() as u64 + 1);
                long.set_cksum();
                builder.append(&long, &[e.name, b"\0"].concat()[..]).unwrap();
            }
            let mut header = Header::new_gnu();
            {
                let gnu = header.as_gnu_mut().unwrap();
                gnu.name = [0; 100];
                let short = e.name.len().min(100);
                gnu.name[..short].copy_from_slice(&e.name[..short]);
                if e.kind == EntryType::GNUSparse {
                    gnu.set_real_size(e.data.len() as u64);
                }
                gnu.linkname = [0; 100];
                gnu.linkname[..e.link.len()].copy_from_slice(e.link);
            }
            header.set_entry_type(e.kind);
            header.set_size(e.data.len() as u64);
            header.set_mode(0o755);
            header.set_mtime(0);
            header.set_cksum();
            builder.append(&header, e.data).unwrap();
        }
        builder.into_inner().unwrap()
    }

    fn gz(bytes: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
        enc.write_all(bytes).unwrap();
        enc.finish().unwrap()
    }

    /// Unpacks `entries` as a plain tar into a fresh `out/` under `root`.
    fn unpack(root: &Path, entries: &[Raw<'_>], limits: &Limits) -> Result<(), ExtractError> {
        let out = root.join("out");
        fs::create_dir_all(&out).unwrap();
        extract_tar(&tar_bytes(entries)[..], &out, limits)
    }

    fn refused(result: Result<(), ExtractError>) -> String {
        match result {
            Err(ExtractError::Unsafe { entry, .. }) => entry,
            other => panic!("expected an unsafe-entry refusal, got {other:?}"),
        }
    }

    const SRC_CARGO: &[u8] = b"[package]\nname = \"hello_native\"\nversion = \"0.1.0\"\n";

    fn src_tar() -> Vec<u8> {
        tar_bytes(&[file("Cargo.toml", SRC_CARGO), dir("src/"), file("src/lib.rs", b"pub fn f() {}\n")])
    }

    fn listing_for(src: &[u8]) -> SourceListing {
        SourceListing {
            id: "hello_native".into(),
            version: "0.1.0".into(),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            tree_sha256: hex::encode(Sha256::digest(src)),
            abi: 1,
            ..SourceListing::default()
        }
    }

    fn manifest_text(l: &SourceListing) -> String {
        format!(
            "format = 1\nid = \"{}\"\nversion = \"{}\"\ncommit = \"{}\"\nrepo_path = \"\"\ntree_sha256 = \"{}\"\n\
             lock_sha256 = \"{}\"\nabi = {}\npackage = \"hello_native\"\nlib = \"hello_native\"\n\
             toolchain_min = \"1.85.0\"\n",
            l.id,
            l.version,
            l.commit,
            l.tree_sha256,
            "00".repeat(32),
            l.abi
        )
    }

    /// Writes a package whose `avenue-source.toml` is `manifest` and whose `src.tar` is `src`.
    fn write_package(root: &Path, manifest: &str, src: &[u8]) -> PathBuf {
        let manifest: &'static [u8] = manifest.to_owned().leak().as_bytes();
        let src: &'static [u8] = src.to_vec().leak();
        let bytes = gz(&tar_bytes(&[
            file(SOURCE_MANIFEST, manifest),
            file("mod.toml", b"id = \"hello_native\"\n"),
            file("src.tar", src),
            dir("deps/"),
            dir("deps/registry/"),
            dir("deps/vendor/"),
        ]));
        let path = root.join("package.tar.gz");
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn a_valid_package_unpacks_both_tars() {
        let root = scratch("valid");
        let src = src_tar();
        let listing = listing_for(&src);
        let pkg = write_package(&root, &manifest_text(&listing), &src);
        let ex = extract_package(&pkg, &root.join("x"), &listing, &Limits::default()).unwrap();
        assert_eq!(ex.package_dir, root.join("x").join("pkg"));
        assert_eq!(ex.src_dir, root.join("x").join("src"));
        assert_eq!(ex.deps_dir, ex.package_dir.join("deps"));
        assert_eq!(fs::read(ex.src_dir.join("Cargo.toml")).unwrap(), SRC_CARGO);
        assert_eq!(fs::read(ex.src_dir.join("src/lib.rs")).unwrap(), b"pub fn f() {}\n");
        assert_eq!(ex.manifest.package, "hello_native");
        assert_eq!(ex.manifest.lib, "hello_native");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(ex.src_dir.join("src/lib.rs")).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode & 0o022, 0, "the tar's 0755 is not applied; files are not group/other writable");
            assert_eq!(mode & 0o111, 0, "files are not made executable");
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_parent_dir_entry_is_refused() {
        let root = scratch("parent");
        fs::create_dir_all(root.join("out")).unwrap();
        for name in ["../evil.txt", "src/../../evil.txt", "/tmp/avenue-evil.txt", "a/./b", "", "a//b"] {
            refused(unpack(&root, &[file(name, b"x")], &Limits::default()));
        }
        assert!(!root.join("evil.txt").exists(), "nothing was written next to the destination");
        assert!(!Path::new("/tmp/avenue-evil.txt").exists());
        // A trailing slash on a directory is fine; on a file it is not a plain name.
        unpack(&root, &[dir("ok/")], &Limits::default()).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_symlink_entry_is_refused() {
        let root = scratch("symlink");
        let link = Raw { name: b"src", kind: EntryType::Symlink, data: b"", link: b"/etc" };
        assert_eq!(refused(unpack(&root, &[link], &Limits::default())), "src");
        assert!(fs::symlink_metadata(root.join("out/src")).is_err(), "no link was created");
        // A file through a link that already exists in the destination is not followed either.
        #[cfg(unix)]
        {
            let fresh = scratch("symlink-planted");
            fs::create_dir_all(fresh.join("out")).unwrap();
            std::os::unix::fs::symlink(fresh.join("elsewhere"), fresh.join("out/planted")).unwrap();
            assert!(unpack(&fresh, &[file("planted", b"through the link")], &Limits::default()).is_err());
            assert!(!fresh.join("elsewhere").exists(), "the write did not follow the planted link");
            fs::remove_dir_all(fresh).unwrap();
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_hardlink_entry_is_refused() {
        let root = scratch("hardlink");
        let entries =
            [file("a.txt", b"x"), Raw { name: b"b.txt", kind: EntryType::Link, data: b"", link: b"/etc/passwd" }];
        assert_eq!(refused(unpack(&root, &entries, &Limits::default())), "b.txt");
        assert!(!root.join("out/b.txt").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_device_entry_is_refused() {
        let root = scratch("device");
        for kind in [EntryType::Char, EntryType::Block, EntryType::Fifo, EntryType::Continuous, EntryType::GNUSparse] {
            let entry = Raw { name: b"dev", kind, data: b"", link: b"" };
            assert_eq!(refused(unpack(&root, &[entry], &Limits::default())), "dev", "{kind:?}");
            assert!(fs::symlink_metadata(root.join("out/dev")).is_err());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_windows_reserved_name_is_refused() {
        let root = scratch("reserved");
        for name in
            ["CON", "con", "src/aux.rs", "Nul.txt", "COM1", "com9.log", "LPT3.tar.gz", "prn", "CONIN$", "COM\u{b9}"]
        {
            refused(unpack(&root, &[file(name, b"x")], &Limits::default()));
        }
        for name in ["trailing.", "trailing ", "back\\slash", "tab\there", "nul\u{1}byte", "q?.rs", "a<b", "p|ipe"] {
            refused(unpack(&root, &[file(name, b"x")], &Limits::default()));
        }
        refused(unpack(&root, &[file(&"n".repeat(256), b"x")], &Limits::default()));
        // Names that only look like device names are fine.
        let fine = [file("console.rs", b"x"), file("com10", b"x"), file("lpt", b"x"), file("auxiliary.rs", b"x")];
        unpack(&root, &fine, &Limits::default()).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn case_colliding_names_are_refused() {
        let root = scratch("case");
        let entries = [dir("src/"), file("src/lib.rs", b"first"), file("src/Lib.rs", b"second")];
        assert_eq!(refused(unpack(&root, &entries, &Limits::default())), "src/Lib.rs");
        let fresh = scratch("case-dirs");
        let entries = [file("Src/a.rs", b"first"), file("src/A.rs", b"second")];
        refused(unpack(&fresh, &entries, &Limits::default()));
        let dup = scratch("case-dup");
        refused(unpack(&dup, &[file("a.rs", b"first"), file("a.rs", b"second")], &Limits::default()));
        for d in [root, fresh, dup] {
            fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn an_ads_name_is_refused() {
        let root = scratch("ads");
        for name in ["src/lib.rs:hidden", "lib.rs::$DATA", "C:evil", "c:/evil"] {
            refused(unpack(&root, &[file(name, b"x")], &Limits::default()));
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_entry_and_size_limits_are_enforced() {
        let root = scratch("limits");
        let limits = Limits { max_entries: 3, max_total: 100, max_file: 50, max_depth: 3 };
        let ok = [file("a", &[1; 50]), file("b", &[1; 50]), dir("c/")];
        unpack(&root, &ok, &limits).expect("exactly at every limit is fine");

        let too_many = [file("a", b"x"), file("b", b"x"), file("c", b"x"), file("d", b"x")];
        assert!(matches!(unpack(&scratch("l1"), &too_many, &limits), Err(ExtractError::Limit(_))));
        assert!(matches!(unpack(&scratch("l2"), &[file("big", &[1; 51])], &limits), Err(ExtractError::Limit(_))));
        let total = [file("a", &[1; 40]), file("b", &[1; 40]), file("c", &[1; 40])];
        assert!(matches!(unpack(&scratch("l3"), &total, &limits), Err(ExtractError::Limit(_))));
        assert!(matches!(unpack(&scratch("l4"), &[file("a/b/c/d", b"x")], &limits), Err(ExtractError::Limit(_))));

        // A whole package over the caps is refused, not partly trusted.
        let src = src_tar();
        let listing = listing_for(&src);
        let pkg = write_package(&root, &manifest_text(&listing), &src);
        let tiny = Limits { max_entries: 2, ..Limits::default() };
        assert!(matches!(extract_package(&pkg, &root.join("x"), &listing, &tiny), Err(ExtractError::Limit(_))));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_gzip_bomb_is_cut_at_the_decompressed_cap() {
        // A GNU long-name record is read whole into memory before the entry it names: 4 MiB of it compress to a few
        // KiB. The cap on decompressed bytes stops the read long before it is buffered.
        let root = scratch("bomb");
        let mut long = Header::new_gnu();
        long.as_gnu_mut().unwrap().name[..13].copy_from_slice(b"././@LongLink");
        long.set_entry_type(EntryType::GNULongName);
        long.set_size(4 << 20);
        long.set_cksum();
        let mut builder = tar::Builder::new(Vec::new());
        builder.append(&long, io::repeat(b'a').take(4 << 20)).unwrap();
        let bytes = tar_bytes(&[file("x", b"x")]);
        let mut bytes = [builder.into_inner().unwrap(), bytes].concat();
        bytes.truncate(bytes.len() - 1024);
        let bomb = gz(&bytes);
        assert!(bomb.len() < 64 << 10);
        let limits = Limits { max_entries: 10, max_total: 1 << 20, max_file: 1 << 20, max_depth: 4 };
        let out = root.join("out");
        fs::create_dir_all(&out).unwrap();
        let result = extract_tar(flate2::read::GzDecoder::new(&bomb[..]), &out, &limits);
        assert!(matches!(result, Err(ExtractError::Limit(_))), "{result:?}");
        assert!(fs::read_dir(&out).unwrap().next().is_none(), "nothing was written");

        // A declared size over the cap is refused before a byte of it is read.
        let big = Raw { name: b"big", kind: EntryType::Regular, data: &[0; 2048], link: b"" };
        let small = Limits { max_file: 1024, ..limits };
        assert!(matches!(unpack(&root.join("declared"), &[big], &small), Err(ExtractError::Limit(_))));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn src_tar_must_hash_to_tree_sha256() {
        let root = scratch("tree");
        let src = src_tar();
        let listing = listing_for(&src);

        // The package's own manifest names another tree than the src.tar it carries.
        let mut lying = listing.clone();
        lying.tree_sha256 = "ee".repeat(32);
        let pkg = write_package(&root, &manifest_text(&lying), &src);
        assert!(matches!(
            extract_package(&pkg, &root.join("a"), &listing, &Limits::default()),
            Err(ExtractError::Mismatch(_))
        ));
        // The package is self-consistent but the signed listing names another tree.
        let pkg = write_package(&root, &manifest_text(&listing), &src);
        assert!(matches!(
            extract_package(&pkg, &root.join("b"), &lying, &Limits::default()),
            Err(ExtractError::Mismatch(_))
        ));
        assert!(!root.join("b/src/Cargo.toml").exists(), "a mismatched src.tar is never unpacked");
        // Both agree with each other but not with the bytes.
        let pkg = write_package(&root, &manifest_text(&lying), &src);
        assert!(matches!(
            extract_package(&pkg, &root.join("c"), &lying, &Limits::default()),
            Err(ExtractError::Mismatch(_))
        ));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_inner_manifest_for_another_version_is_refused() {
        let root = scratch("inner");
        let src = src_tar();
        let listing = listing_for(&src);
        for (field, value) in [("version", "0.2.0"), ("id", "other_mod"), ("commit", &"9".repeat(40)[..])] {
            let mut other = listing.clone();
            match field {
                "version" => other.version = value.into(),
                "id" => other.id = value.into(),
                _ => other.commit = value.into(),
            }
            let pkg = write_package(&root, &manifest_text(&other), &src);
            let result = extract_package(&pkg, &root.join(field), &listing, &Limits::default());
            assert!(matches!(result, Err(ExtractError::Mismatch(_))), "{field}: {result:?}");
        }
        // A missing or unknown-format manifest is malformed.
        let pkg = write_package(&root, "format = 2\n", &src);
        assert!(matches!(
            extract_package(&pkg, &root.join("f"), &listing, &Limits::default()),
            Err(ExtractError::Manifest(_))
        ));
        // Unknown top-level members are refused: the layout is fixed by the format.
        let extra = gz(&tar_bytes(&[file(SOURCE_MANIFEST, b"format = 1\n"), file("run-me.sh", b"#!/bin/sh\n")]));
        fs::write(root.join("extra.tar.gz"), extra).unwrap();
        assert!(extract_package(&root.join("extra.tar.gz"), &root.join("e"), &listing, &Limits::default()).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
