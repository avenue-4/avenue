//! A package: a zip archive with the manifest, optionally the wasm code, and the mod's content files.
//!
//! Opening reads and checks the manifest and its `locales/<tag>.toml` translations and lists the entries; the other entries are read on demand,
//! each time from the file. An entry's name is only ever a key into the archive, never a path.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use zip::ZipArchive;
use zip::result::ZipError;

use crate::error::{ModError, PackageError};
use crate::file_name::is_unsafe_segment;
use crate::locales::entry_tag;
use crate::manifest::{Manifest, ModKind};
use crate::names::{MANIFEST_FILE, WASM_FILE};
use crate::runtime::limits::CODE_BYTES;

/// The largest entry read into memory, and the largest content entry of a code or UI mod that is neither a
/// picture, a font nor text; a larger one is `PackageError::TooLarge`.
pub const ENTRY_LIMIT: u64 = 64 << 20;
/// The largest `mod.toml`.
pub const MANIFEST_LIMIT: u64 = 64 << 10;
/// The most entries a package may have, whatever its kind.
pub const MAX_ENTRIES: usize = 4096;

/// Pictures and fonts, held to [`PackageLimits::image_bytes`].
const IMAGE_EXTENSIONS: &[&str] =
    &["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "ttf", "otf", "ttc", "woff", "woff2"];
/// Text files (documents, data, scripts, markup and stylesheets), held to [`PackageLimits::text_bytes`].
const TEXT_EXTENSIONS: &[&str] = &[
    "toml", "md", "markdown", "txt", "lua", "json", "html", "htm", "xhtml", "xht", "shtml", "svg", "xml", "xsl",
    "xslt", "css", "scss", "sass", "less",
];

/// The size limits of a package, by the kind its manifest declares. They are the registry's: a content mod
/// (plugin files and textures, no code) may be larger than a code or UI mod. The entry count ([`MAX_ENTRIES`])
/// is the same for every kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackageLimits {
    /// The most bytes the package file may have, compressed.
    pub package_bytes: u64,
    /// The most bytes the content may unpack to, all entries together.
    pub total_uncompressed: u64,
    /// The largest picture or font.
    pub image_bytes: u64,
    /// The largest text file.
    pub text_bytes: u64,
    /// The largest entry of any other type.
    pub entry_bytes: u64,
}

impl PackageLimits {
    /// A wasm or native mod: 128 MiB packed, 512 MiB unpacked, pictures and fonts up to 64 MiB, text up to 8 MiB.
    /// Its `mod.wasm` is held to [`CODE_BYTES`].
    pub const CODE: PackageLimits = PackageLimits {
        package_bytes: 128 << 20,
        total_uncompressed: 512 << 20,
        image_bytes: 64 << 20,
        text_bytes: 8 << 20,
        entry_bytes: ENTRY_LIMIT,
    };
    /// A content mod: 900 MiB packed, 2.5 GiB unpacked, pictures and fonts up to 128 MiB, text up to 8 MiB. A
    /// plugin file is held only to the unpacked total.
    pub const CONTENT: PackageLimits = PackageLimits {
        package_bytes: 900 << 20,
        total_uncompressed: 2560 << 20,
        image_bytes: 128 << 20,
        text_bytes: 8 << 20,
        entry_bytes: 2560 << 20,
    };

    /// The limits of a package of `kind`.
    #[must_use]
    pub fn for_kind(kind: ModKind) -> PackageLimits {
        match kind {
            ModKind::Content => PackageLimits::CONTENT,
            ModKind::Wasm | ModKind::Native => PackageLimits::CODE,
        }
    }

    /// The most bytes the entry `name` may unpack to, by its file type.
    #[must_use]
    pub fn entry_limit(&self, name: &str) -> u64 {
        let file = name.rsplit('/').next().unwrap_or(name);
        let ext = file.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).unwrap_or_default();
        if IMAGE_EXTENSIONS.contains(&ext.as_str()) {
            self.image_bytes
        } else if TEXT_EXTENSIONS.contains(&ext.as_str()) {
            self.text_bytes
        } else {
            self.entry_bytes
        }
    }
}

/// An opened package.
#[derive(Debug, Clone)]
pub struct Package {
    path: PathBuf,
    manifest: Manifest,
    content: Vec<String>,
}

impl Package {
    /// Reads and parses the manifest and lists the entries. A package file larger than its kind may be
    /// ([`PackageLimits::package_bytes`]) is refused.
    pub fn open(path: &Path) -> Result<Package, ModError> {
        Package::open_with(path, PackageLimits::for_kind)
    }

    fn open_with(path: &Path, limits_for: impl Fn(ModKind) -> PackageLimits) -> Result<Package, ModError> {
        let wrap = |source: PackageError| ModError::Package { path: path.to_owned(), source };
        let mut archive = open_archive(path).map_err(wrap)?;
        if archive.len() > MAX_ENTRIES {
            return Err(wrap(PackageError::TooManyEntries(archive.len())));
        }
        let text = read_entry(&mut archive, MANIFEST_FILE, MANIFEST_LIMIT)
            .map_err(wrap)?
            .ok_or_else(|| wrap(PackageError::MissingManifest))?;
        let text = String::from_utf8(text).map_err(|utf8_err| ModError::Manifest {
            origin: path.display().to_string(),
            source: crate::error::ManifestError::Syntax(utf8_err.to_string()),
        })?;
        let mut manifest = Manifest::parse(&text)
            .map_err(|source| ModError::Manifest { origin: path.display().to_string(), source })?;
        let limit = limits_for(manifest.kind).package_bytes;
        let bytes = std::fs::metadata(path).map_err(|error| wrap(PackageError::Io(error)))?.len();
        if bytes > limit {
            return Err(wrap(PackageError::PackageTooLarge { bytes, limit }));
        }
        let mut content = Vec::new();
        let mut locale_entries = Vec::new();
        for i in 0..archive.len() {
            let entry = archive.by_index(i).map_err(|error| wrap(zip_error(error)))?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().map_err(|error| wrap(zip_error(error)))?.into_owned();
            if entry_tag(&name).is_some() {
                locale_entries.push(name);
            } else if name != MANIFEST_FILE && name != WASM_FILE {
                content.push(name);
            }
        }
        content.sort();
        content.dedup();
        locale_entries.sort();
        locale_entries.dedup();
        let mut locales = Vec::new();
        for name in &locale_entries {
            let bytes = read_entry(&mut archive, name, MANIFEST_LIMIT).map_err(wrap)?.unwrap_or_default();
            let tag = entry_tag(name).unwrap_or_default().to_owned();
            let text = String::from_utf8(bytes).map_err(|utf8_err| ModError::Manifest {
                origin: path.display().to_string(),
                source: crate::error::ManifestError::Locale { tag: tag.clone(), message: utf8_err.to_string() },
            })?;
            locales.push((tag, text));
        }
        let files: Vec<(&str, &str)> = locales.iter().map(|(tag, text)| (tag.as_str(), text.as_str())).collect();
        manifest
            .apply_locales(&files)
            .map_err(|source| ModError::Manifest { origin: path.display().to_string(), source })?;
        Ok(Package { path: path.to_owned(), manifest, content })
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The size limits of this package's kind.
    #[must_use]
    pub fn limits(&self) -> PackageLimits {
        PackageLimits::for_kind(self.manifest.kind)
    }

    /// Every file entry but the manifest, the code and the `locales/<tag>.toml` translations (already applied to
    /// [`Package::manifest`]), in byte order.
    #[must_use]
    pub fn content_names(&self) -> &[String] {
        &self.content
    }

    /// One entry's bytes.
    pub fn read(&self, name: &str) -> Result<Vec<u8>, PackageError> {
        let mut archive = open_archive(&self.path)?;
        read_entry(&mut archive, name, ENTRY_LIMIT)?.ok_or_else(|| {
            PackageError::Io(std::io::Error::new(std::io::ErrorKind::NotFound, format!("no entry {name:?}")))
        })
    }

    /// One entry's bytes, refusing (before it is inflated past `max_bytes`) an entry larger than `max_bytes`.
    pub fn read_limited(&self, name: &str, max_bytes: u64) -> Result<Vec<u8>, PackageError> {
        let mut archive = open_archive(&self.path)?;
        read_entry(&mut archive, name, max_bytes.min(ENTRY_LIMIT))?.ok_or_else(|| {
            PackageError::Io(std::io::Error::new(std::io::ErrorKind::NotFound, format!("no entry {name:?}")))
        })
    }

    /// Unpacks every content entry under `dir` (made empty first), keeping the entries' folders. An entry whose
    /// name is not a relative path of plain names (`..`, a root, a drive) is refused before anything is written.
    /// A package over [`MAX_ENTRIES`], or over a limit of its kind ([`Package::limits`]: an entry larger than its
    /// file type may be, or more content than the unpacked total), is refused and what was written of it is removed.
    pub fn extract_to(&self, dir: &Path) -> Result<(), PackageError> {
        self.extract_within(dir, &self.limits())
    }

    fn extract_within(&self, dir: &Path, limits: &PackageLimits) -> Result<(), PackageError> {
        let mut targets = Vec::new();
        for name in &self.content {
            let relative = Path::new(name);
            if !is_plain_relative(name, relative) {
                return Err(PackageError::UnsafeEntry(name.clone()));
            }
            targets.push((name, dir.join(relative)));
        }
        // The file may have changed since it was opened, so the count is checked again.
        let mut archive = open_archive(&self.path)?;
        if archive.len() > MAX_ENTRIES {
            return Err(PackageError::TooManyEntries(archive.len()));
        }
        remove_folder(dir)?;
        std::fs::create_dir_all(dir).map_err(PackageError::Io)?;
        let written = write_entries(&mut archive, targets, limits);
        if written.is_err() {
            // Best effort: the error to report is the one that stopped the unpacking.
            let _ = std::fs::remove_dir_all(dir);
        }
        written
    }

    /// The wasm code; its hash is checked when the manifest has one.
    pub fn read_code(&self) -> Result<Vec<u8>, PackageError> {
        let mut archive = open_archive(&self.path)?;
        let code = read_entry(&mut archive, WASM_FILE, CODE_BYTES)?.ok_or(PackageError::MissingCode)?;
        if let Some(expected) = &self.manifest.wasm_sha256 {
            let found = hex(&Sha256::digest(&code));
            if &found != expected {
                return Err(PackageError::HashMismatch { expected: expected.clone(), found });
            }
        }
        Ok(code)
    }
}

/// Whether `name` is a relative path of plain names that is safe to create on every platform: no `..`, root or
/// drive, no `\\`, `:` or NUL, no device name and no part ending in a dot or a space.
fn is_plain_relative(name: &str, relative: &Path) -> bool {
    !name.contains(['\\', ':', '\0'])
        && relative.components().all(|part| match part {
            std::path::Component::Normal(part) => !is_unsafe_segment(&part.to_string_lossy()),
            _ => false,
        })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |acc, b| acc + &format!("{b:02x}"))
}

fn zip_error(e: ZipError) -> PackageError {
    match e {
        ZipError::Io(io) => PackageError::Io(io),
        other => PackageError::NotAZip(other.to_string()),
    }
}

fn open_archive(path: &Path) -> Result<ZipArchive<File>, PackageError> {
    let file = File::open(path).map_err(PackageError::Io)?;
    ZipArchive::new(file).map_err(zip_error)
}

fn remove_folder(dir: &Path) -> Result<(), PackageError> {
    match std::fs::remove_dir_all(dir) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(PackageError::Io(error)),
        _ => Ok(()),
    }
}

/// Streams each entry to its file. The declared sizes are not trusted: the bytes actually inflated are counted.
fn write_entries(
    archive: &mut ZipArchive<File>,
    targets: Vec<(&String, PathBuf)>,
    limits: &PackageLimits,
) -> Result<(), PackageError> {
    let total_limit = limits.total_uncompressed;
    let mut total = 0u64;
    for (name, target) in targets {
        let entry = archive.by_name(name).map_err(zip_error)?;
        let entry_limit = limits.entry_limit(name);
        let limit = entry_limit.min(total_limit - total);
        let too_large = |bytes: u64| {
            if bytes > entry_limit {
                PackageError::TooLarge { entry: name.clone(), bytes }
            } else {
                PackageError::ContentTooLarge { limit: total_limit }
            }
        };
        if entry.size() > limit {
            return Err(too_large(entry.size()));
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(PackageError::Io)?;
        }
        let mut file = File::create(&target).map_err(PackageError::Io)?;
        let copied = std::io::copy(&mut entry.take(limit + 1), &mut file).map_err(PackageError::Io)?;
        if copied > limit {
            return Err(too_large(copied));
        }
        total += copied;
    }
    Ok(())
}

/// The bytes of one entry, `None` when the archive has no such entry.
fn read_entry(archive: &mut ZipArchive<File>, name: &str, limit: u64) -> Result<Option<Vec<u8>>, PackageError> {
    let mut entry = match archive.by_name(name) {
        Ok(entry) => entry,
        Err(ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(zip_error(e)),
    };
    if entry.size() > limit {
        return Err(PackageError::TooLarge { entry: name.to_owned(), bytes: entry.size() });
    }
    // The declared size is not trusted: read one byte past the limit to catch an entry that lies.
    let mut bytes = Vec::with_capacity(usize::try_from(entry.size().min(limit)).unwrap_or(0));
    (&mut entry).take(limit + 1).read_to_end(&mut bytes).map_err(PackageError::Io)?;
    if bytes.len() as u64 > limit {
        return Err(PackageError::TooLarge { entry: name.to_owned(), bytes: bytes.len() as u64 });
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use zip::write::SimpleFileOptions;

    use super::*;

    const MANIFEST: &str = "id = \"m\"\nname = \"m\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"content\"\n";

    fn pack(dir: &Path, manifest: &str, entries: &[(String, usize)]) -> PathBuf {
        let path = dir.join("m.citymod");
        let mut zip = zip::ZipWriter::new(File::create(&path).expect("file"));
        let options = SimpleFileOptions::default();
        zip.start_file(MANIFEST_FILE, options).expect("start");
        zip.write_all(manifest.as_bytes()).expect("write");
        for (name, size) in entries {
            zip.start_file(name.as_str(), options).expect("start");
            zip.write_all(&vec![0; *size]).expect("write");
        }
        zip.finish().expect("finish");
        path
    }

    fn package_error(result: Result<Package, ModError>) -> PackageError {
        match result {
            Err(ModError::Package { source, .. }) => source,
            other => panic!("not a package error: {other:?}"),
        }
    }

    #[test]
    fn read_limited_refuses_an_entry_over_the_limit_without_inflating_it() {
        let dir = tempfile::tempdir().expect("folder");
        let path = pack(dir.path(), MANIFEST, &[("big".to_owned(), 8 << 20), ("small".to_owned(), 10)]);
        let package = Package::open(&path).expect("opens");
        let big = package.read_limited("big", 1000);
        assert!(matches!(big, Err(PackageError::TooLarge { .. })), "{big:?}");
        assert_eq!(package.read_limited("small", 1000).expect("fits").len(), 10);
        assert!(package.read_limited("missing", 1000).is_err());
    }

    #[test]
    fn a_manifest_over_64_kib_is_refused() {
        let dir = tempfile::tempdir().expect("folder");
        let manifest = format!("{MANIFEST}# {}\n", "x".repeat(64 << 10));
        let path = pack(dir.path(), &manifest, &[]);
        assert!(matches!(package_error(Package::open(&path)), PackageError::TooLarge { .. }));
    }

    #[test]
    fn a_package_with_too_many_entries_is_refused() {
        let dir = tempfile::tempdir().expect("folder");
        let entries: Vec<_> = (0..MAX_ENTRIES).map(|n| (format!("f{n}"), 0)).collect();
        let path = pack(dir.path(), MANIFEST, &entries);
        assert!(matches!(package_error(Package::open(&path)), PackageError::TooManyEntries(n) if n == MAX_ENTRIES + 1));
    }

    #[test]
    fn windows_device_streams_and_trailing_dots_are_refused_when_extracting() {
        for name in ["CON", "sub/nul.txt", "file:stream", "trail.", "a /b"] {
            let dir = tempfile::tempdir().expect("folder");
            let path = pack(dir.path(), MANIFEST, &[(name.to_owned(), 1)]);
            let package = Package::open(&path).expect("opens");
            let out = dir.path().join("out");
            let result = package.extract_to(&out);
            assert!(matches!(result, Err(PackageError::UnsafeEntry(_))), "{name}: {result:?}");
            assert!(!out.exists(), "{name}");
        }
    }

    /// Limits small enough to hit in a test: 100-byte pictures, 50-byte text, 1000-byte other entries.
    const SMALL: PackageLimits = PackageLimits {
        package_bytes: 1 << 20,
        total_uncompressed: 10_000,
        image_bytes: 100,
        text_bytes: 50,
        entry_bytes: 1000,
    };

    #[test]
    fn extraction_stops_at_the_entry_and_total_limits_and_leaves_nothing() {
        let dir = tempfile::tempdir().expect("folder");
        let path = pack(dir.path(), MANIFEST, &[("a".to_owned(), 600), ("b".to_owned(), 600)]);
        let package = Package::open(&path).expect("opens");
        let out = dir.path().join("out");
        let entry = package.extract_within(&out, &PackageLimits { entry_bytes: 500, ..SMALL });
        assert!(matches!(entry, Err(PackageError::TooLarge { bytes: 600, .. })), "{entry:?}");
        assert!(!out.exists());
        let total = package.extract_within(&out, &PackageLimits { total_uncompressed: 1000, ..SMALL });
        assert!(matches!(total, Err(PackageError::ContentTooLarge { limit: 1000 })), "{total:?}");
        assert!(!out.exists());
        package
            .extract_within(&out, &PackageLimits { entry_bytes: 600, total_uncompressed: 1200, ..SMALL })
            .expect("exactly the limits");
        assert_eq!(std::fs::read(out.join("b")).expect("written").len(), 600);
    }

    #[test]
    fn the_limits_are_the_registry_ones_for_each_kind() {
        let code = PackageLimits::CODE;
        assert_eq!(
            (code.package_bytes, code.total_uncompressed, code.image_bytes, code.text_bytes),
            (128 << 20, 512 << 20, 64 << 20, 8 << 20)
        );
        let content = PackageLimits::CONTENT;
        assert_eq!(
            (content.package_bytes, content.total_uncompressed, content.image_bytes, content.text_bytes),
            (900 << 20, 2560 << 20, 128 << 20, 8 << 20)
        );
        assert_eq!(PackageLimits::for_kind(ModKind::Content), PackageLimits::CONTENT);
        assert_eq!(PackageLimits::for_kind(ModKind::Wasm), PackageLimits::CODE);
        assert_eq!(PackageLimits::for_kind(ModKind::Native), PackageLimits::CODE);
    }

    #[test]
    fn a_package_takes_the_limits_of_its_kind() {
        let dir = tempfile::tempdir().expect("folder");
        let content = Package::open(&pack(dir.path(), MANIFEST, &[])).expect("opens");
        assert_eq!(content.limits(), PackageLimits::CONTENT);
        let wasm = MANIFEST.replace("kind = \"content\"", "kind = \"wasm\"");
        let code = Package::open(&pack(dir.path(), &wasm, &[])).expect("opens");
        assert_eq!(code.limits(), PackageLimits::CODE);
    }

    #[test]
    fn pictures_fonts_and_text_have_their_own_entry_limits() {
        for (name, size) in
            [("textures/road.PNG", 101), ("fonts/sign.woff2", 101), ("ui/theme.css", 51), ("README.md", 51)]
        {
            let dir = tempfile::tempdir().expect("folder");
            let package = Package::open(&pack(dir.path(), MANIFEST, &[(name.to_owned(), size)])).expect("opens");
            let out = dir.path().join("out");
            let result = package.extract_within(&out, &SMALL);
            assert!(
                matches!(&result, Err(PackageError::TooLarge { entry, .. }) if entry == name),
                "{name}: {result:?}"
            );
        }
        let dir = tempfile::tempdir().expect("folder");
        let entries =
            [("road.png", 100), ("theme.css", 50), ("plugins/network.dat", 1000)].map(|(n, s)| (n.to_owned(), s));
        let package = Package::open(&pack(dir.path(), MANIFEST, &entries)).expect("opens");
        package.extract_within(&dir.path().join("out"), &SMALL).expect("each entry at its own limit");
    }

    #[test]
    fn a_package_file_over_its_kind_limit_is_refused() {
        let dir = tempfile::tempdir().expect("folder");
        let path = pack(dir.path(), MANIFEST, &[("a.dat".to_owned(), 10)]);
        let size = std::fs::metadata(&path).expect("written").len();
        let tight = |_: ModKind| PackageLimits { package_bytes: size - 1, ..SMALL };
        let refused = package_error(Package::open_with(&path, tight));
        assert!(
            matches!(refused, PackageError::PackageTooLarge { bytes, limit } if bytes == size && limit == size - 1)
        );
        let exact = |_: ModKind| PackageLimits { package_bytes: size, ..SMALL };
        Package::open_with(&path, exact).expect("exactly the limit");
    }
}
