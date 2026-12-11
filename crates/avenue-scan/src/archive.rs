//! Archive hygiene: reads a `.citymod` zip (or an unpacked mod folder) into memory entry by entry, refusing
//! everything an installer could be tricked by before any content check runs.
//!
//! Declared sizes are never trusted: every entry is inflated through a byte budget, so a zip bomb stops at the
//! budget instead of exhausting memory. Names are checked as the strictest platform would see them.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Seek};
use std::path::Path;

use unicode_normalization::UnicodeNormalization;
use zip::{CompressionMethod, ZipArchive};

use crate::report::{Findings, ModKind, Severity};
use crate::{Limits, MANIFEST_FILE, ScanError};

/// The largest manifest read to learn a package's kind before the package itself is read.
const MANIFEST_PEEK_BYTES: u64 = 64 << 10;

/// One file of the package, read whole.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    /// The entry's name: a relative path with `/` separators.
    pub path: String,
    pub bytes: Vec<u8>,
    /// Whether the archive or the file system marks the entry executable.
    pub executable: bool,
}

/// The kind the root `mod.toml` of a zip package names, read before anything else so the package is held to the
/// limits of its kind. `None` when the manifest is missing, too large, unreadable or names no known kind: the
/// package then gets the code limits, and the full scan reports what is wrong.
pub(crate) fn peek_kind<R: Read + Seek>(reader: R) -> Option<ModKind> {
    let mut archive = ZipArchive::new(reader).ok()?;
    let file = archive.by_name(MANIFEST_FILE).ok()?;
    if !file.is_file() || file.size() > MANIFEST_PEEK_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MANIFEST_PEEK_BYTES + 1).read_to_end(&mut bytes).ok()?;
    manifest_kind(&bytes)
}

/// The kind the `mod.toml` at the root of a mod folder names, as [`peek_kind`] reads it from a package.
pub(crate) fn peek_directory_kind(root: &Path) -> Option<ModKind> {
    let path = root.join(MANIFEST_FILE);
    let metadata = std::fs::symlink_metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > MANIFEST_PEEK_BYTES {
        return None;
    }
    manifest_kind(&std::fs::read(path).ok()?)
}

fn manifest_kind(bytes: &[u8]) -> Option<ModKind> {
    if bytes.len() as u64 > MANIFEST_PEEK_BYTES {
        return None;
    }
    let table: toml::Table = std::str::from_utf8(bytes).ok()?.parse().ok()?;
    ModKind::parse(table.get("kind")?.as_str()?)
}

/// Reads every file entry of a zip package. Returns `None` when the archive cannot be read at all; the reason is
/// a rejection in `findings`. Entries read before a fatal problem are still returned so their content is checked.
pub(crate) fn read_package(bytes: &[u8], limits: &Limits, findings: &mut Findings) -> Option<Vec<Entry>> {
    let mut archive = match ZipArchive::new(Cursor::new(bytes)) {
        Ok(archive) => archive,
        Err(error) => {
            findings.add("Z001", Severity::Reject, "", format!("not a readable zip archive: {error}"));
            return None;
        }
    };
    if archive.offset() > 0 {
        findings.add(
            "Z010",
            Severity::Reject,
            "",
            format!("{} bytes come before the archive: a polyglot or self-extracting file", archive.offset()),
        );
    }
    if archive.len() > limits.max_entries {
        findings.add(
            "Z002",
            Severity::Reject,
            "",
            format!("{} entries, more than the {} a package may have", archive.len(), limits.max_entries),
        );
        return None;
    }
    // Every reader trusts a different part of a zip: the central directory, the local headers in order, the
    // first or the last of two entries with one name. When they tell different stories, an installer or another
    // tool could unpack content this scan never saw.
    if let Err(error) = archive.validate_header_consistency() {
        findings.add(
            "Z015",
            Severity::Reject,
            "",
            format!("the local headers and the central directory disagree: {error}"),
        );
    }

    let mut entries = Vec::new();
    let mut names = NameSet::default();
    let mut spans = Vec::new();
    let mut total: u64 = 0;
    for index in 0..archive.len() {
        let mut file = match archive.by_index(index) {
            Ok(file) => file,
            Err(error) => {
                findings.add("Z001", Severity::Reject, "", format!("entry {index} cannot be read: {error}"));
                return Some(entries);
            }
        };
        let raw_name = file.name_raw().to_vec();
        let name = match file.name() {
            Ok(name) if !raw_name.contains(&0) => name.into_owned(),
            _ => {
                let shown = String::from_utf8_lossy(&raw_name).replace('\0', "\\0");
                findings.add("Z006", Severity::Reject, &shown, "entry name is not valid text or holds a NUL byte");
                continue;
            }
        };
        let is_dir = file.is_dir();
        let checked = name.strip_suffix('/').unwrap_or(&name);
        if let Some(problem) = path_problem(checked, limits) {
            findings.add("Z006", Severity::Reject, &name, format!("unsafe entry name: {problem}"));
        }
        if let Some(first) = names.insert(checked) {
            findings.add(
                "Z007",
                Severity::Reject,
                &name,
                format!("same name as `{first}` once case and Unicode are folded"),
            );
        }
        if file.is_symlink() {
            findings.add("Z005", Severity::Reject, &name, "symbolic link entry");
            continue;
        }
        if file.encrypted() {
            findings.add("Z003", Severity::Reject, &name, "encrypted entry: its content cannot be checked");
            continue;
        }
        if !matches!(file.compression(), CompressionMethod::Stored | CompressionMethod::Deflated) {
            findings.add(
                "Z004",
                Severity::Reject,
                &name,
                format!("compression method {:?}: only stored and deflate are read", file.compression()),
            );
            continue;
        }
        if is_dir {
            continue;
        }
        let compressed = file.compressed_size();
        if let Some(start) = file.data_start() {
            spans.push((file.header_start(), start.saturating_add(compressed), name.clone()));
        }
        let declared = file.size();
        if declared > limits.ratio_floor && declared / compressed.max(1) > limits.max_ratio {
            findings.add(
                "Z009",
                Severity::Reject,
                &name,
                format!("declares {declared} bytes from {compressed}: over the {}:1 ratio", limits.max_ratio),
            );
            continue;
        }
        let budget = limits.max_total_uncompressed.saturating_sub(total);
        let executable = file.unix_mode().is_some_and(|mode| mode & 0o111 != 0);
        let mut content = Vec::with_capacity(usize::try_from(declared.min(budget).min(1 << 20)).unwrap_or(0));
        if let Err(error) = (&mut file).take(budget.saturating_add(1)).read_to_end(&mut content) {
            findings.add("Z001", Severity::Reject, &name, format!("entry does not inflate: {error}"));
            continue;
        }
        let inflated = content.len() as u64;
        if inflated > budget {
            findings.add(
                "Z008",
                Severity::Reject,
                &name,
                format!("the package unpacks to more than {} bytes", limits.max_total_uncompressed),
            );
            return Some(entries);
        }
        if inflated > limits.ratio_floor && inflated / compressed.max(1) > limits.max_ratio {
            findings.add(
                "Z009",
                Severity::Reject,
                &name,
                format!("inflates {compressed} bytes to {inflated}: over the {}:1 ratio", limits.max_ratio),
            );
        }
        if inflated != declared {
            findings.add("Z012", Severity::Reject, &name, format!("declares {declared} bytes but holds {inflated}"));
        }
        total += inflated;
        entries.push(Entry { path: name, bytes: content, executable });
    }
    if total > limits.ratio_floor && total / (bytes.len() as u64).max(1) > limits.max_ratio {
        findings.add(
            "Z009",
            Severity::Reject,
            "",
            format!("the archive inflates {} bytes to {total}: over the {}:1 ratio", bytes.len(), limits.max_ratio),
        );
    }
    check_overlaps(&mut spans, findings);
    Some(entries)
}

/// Entries whose stored bytes overlap: the shape of the overlapping-file zip bomb, and of archives that show one
/// tool different content than another.
fn check_overlaps(spans: &mut [(u64, u64, String)], findings: &mut Findings) {
    spans.sort_by_key(|span| (span.0, span.1));
    for pair in spans.windows(2) {
        let (first, second) = (&pair[0], &pair[1]);
        if second.0 < first.1 {
            findings.add(
                "Z011",
                Severity::Reject,
                &second.2,
                format!("its data overlaps the data of `{}` (overlapping-entry zip bomb)", first.2),
            );
        }
    }
}

/// Reads every file under an unpacked mod folder. Cargo build output (`target/` with a `CACHEDIR.TAG`) and `.git`
/// are skipped, so a mod's source folder can be checked before it is packed.
pub(crate) fn read_directory(root: &Path, limits: &Limits, findings: &mut Findings) -> Result<Vec<Entry>, ScanError> {
    let mut entries = Vec::new();
    let mut names = NameSet::default();
    let mut total: u64 = 0;
    let mut pending = vec![(root.to_owned(), String::new(), 0usize)];
    while let Some((dir, prefix, depth)) = pending.pop() {
        let mut children: Vec<_> =
            std::fs::read_dir(&dir).map_err(io(&dir))?.collect::<Result<_, _>>().map_err(io(&dir))?;
        children.sort_by_key(std::fs::DirEntry::file_name);
        for child in children {
            let path = child.path();
            let Some(file_name) = child.file_name().to_str().map(str::to_owned) else {
                let shown = format!("{prefix}{}", child.file_name().to_string_lossy());
                findings.add("Z006", Severity::Reject, &shown, "file name is not valid UTF-8");
                continue;
            };
            let relative = format!("{prefix}{file_name}");
            let metadata = std::fs::symlink_metadata(&path).map_err(io(&path))?;
            if metadata.file_type().is_symlink() {
                findings.add("Z005", Severity::Reject, &relative, "symbolic link");
                continue;
            }
            if metadata.is_dir() {
                if file_name == ".git" || (file_name == "target" && path.join("CACHEDIR.TAG").is_file()) {
                    findings.add("Z013", Severity::Info, &relative, "build output or version control folder skipped");
                    continue;
                }
                if depth >= limits.max_depth {
                    findings.add("Z006", Severity::Reject, &relative, "folders nested too deep");
                    continue;
                }
                pending.push((path, format!("{relative}/"), depth + 1));
                continue;
            }
            if let Some(problem) = path_problem(&relative, limits) {
                findings.add("Z006", Severity::Reject, &relative, format!("unsafe file name: {problem}"));
            }
            if let Some(first) = names.insert(&relative) {
                findings.add(
                    "Z007",
                    Severity::Reject,
                    &relative,
                    format!("same name as `{first}` once case and Unicode are folded"),
                );
            }
            if entries.len() >= limits.max_entries {
                findings.add(
                    "Z002",
                    Severity::Reject,
                    "",
                    format!("more than the {} files a package may have", limits.max_entries),
                );
                return Ok(entries);
            }
            let budget = limits.max_total_uncompressed.saturating_sub(total);
            let mut bytes = Vec::new();
            std::fs::File::open(&path)
                .and_then(|file| file.take(budget.saturating_add(1)).read_to_end(&mut bytes))
                .map_err(io(&path))?;
            if bytes.len() as u64 > budget {
                findings.add(
                    "Z008",
                    Severity::Reject,
                    &relative,
                    format!("the folder holds more than {} bytes", limits.max_total_uncompressed),
                );
                return Ok(entries);
            }
            total += bytes.len() as u64;
            entries.push(Entry { path: relative, bytes, executable: is_executable(&metadata) });
        }
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(entries)
}

#[cfg(unix)]
fn is_executable(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_metadata: &std::fs::Metadata) -> bool {
    false
}

/// Names seen so far, keyed the way a case-insensitive, normalizing file system would see them.
#[derive(Default)]
struct NameSet {
    seen: BTreeMap<String, String>,
}

impl NameSet {
    /// Records a name; returns the earlier name it collides with, if any.
    fn insert(&mut self, name: &str) -> Option<String> {
        let key: String = name.nfkc().flat_map(char::to_lowercase).collect();
        if let Some(first) = self.seen.get(&key) {
            return Some(first.clone());
        }
        self.seen.insert(key, name.to_owned());
        None
    }
}

/// Characters that reorder or hide text: a name such as `picture\u{202E}gnp.exe` shows as `pictureexe.png`.
/// Characters that are invisible or reorder text, used to disguise names and URLs.
pub(crate) const INVISIBLE: &[char] = &[
    '\u{200B}', '\u{200C}', '\u{200D}', '\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}',
    '\u{202E}', '\u{2060}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}', '\u{061C}', '\u{FEFF}',
];

/// Why an entry name is unsafe to create on some platform, or `None` when it is a plain relative path.
pub(crate) fn path_problem(name: &str, limits: &Limits) -> Option<&'static str> {
    if name.is_empty() {
        return Some("empty name");
    }
    if name.len() > limits.max_path_bytes {
        return Some("name too long");
    }
    if name.chars().any(char::is_control) {
        return Some("control character or NUL in the name");
    }
    if name.contains('\\') {
        return Some("backslash in the name");
    }
    if name.starts_with('/') {
        return Some("absolute path");
    }
    if name.contains(':') {
        return Some("drive letter or stream separator");
    }
    if name.contains(INVISIBLE) {
        return Some("invisible or text-direction character in the name");
    }
    for segment in name.split('/') {
        let folded: String = segment.nfkc().collect();
        if segment.is_empty() {
            return Some("empty path segment");
        }
        if segment == "." || segment == ".." || folded == "." || folded == ".." {
            return Some("`.` or `..` path segment (path traversal)");
        }
        if folded.contains(['/', '\\', ':']) {
            return Some("a character that folds into a path separator or a drive colon");
        }
        if segment.ends_with(['.', ' ']) {
            return Some("segment ends with a dot or a space");
        }
        if is_windows_reserved(segment) {
            return Some("reserved device name");
        }
    }
    None
}

/// Wraps an I/O error with the path it happened on.
fn io(path: &Path) -> impl FnOnce(std::io::Error) -> ScanError + use<> {
    let path = path.to_owned();
    move |source| ScanError::Io { path, source }
}

/// Whether `segment` is a Windows device name (`CON`, `NUL`, `COM1`, ...) with or without an extension.
fn is_windows_reserved(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or("").trim_end_matches(' ').to_ascii_uppercase();
    let numbered = (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.len() == 4
        && stem.as_bytes()[3].is_ascii_digit()
        && stem.as_bytes()[3] != b'0';
    numbered || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
}

/// SHA-256 of a folder: the sorted `path NUL hash NL` lines of its files, so the same files give the same hash on
/// every platform.
pub(crate) fn tree_hash(files: &BTreeSet<(String, String)>) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for (path, hash) in files {
        hasher.update(path.as_bytes());
        hasher.update([0]);
        hasher.update(hash.as_bytes());
        hasher.update(*b"\n");
    }
    crate::hex(&hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zip_with(files: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in files {
            writer.start_file(*name, zip::write::SimpleFileOptions::default()).expect("entry starts");
            writer.write_all(bytes).expect("entry written");
        }
        writer.finish().expect("zip finishes").into_inner()
    }

    #[test]
    fn the_kind_is_read_from_the_root_manifest_only() {
        let peek = |files: &[(&str, &[u8])]| peek_kind(Cursor::new(zip_with(files)));
        assert_eq!(peek(&[("mod.toml", b"id = \"a\"\nkind = \"content\"\n")]), Some(ModKind::Content));
        assert_eq!(peek(&[("mod.toml", b"kind = \"wasm\"")]), Some(ModKind::Wasm));
        assert_eq!(peek(&[("inner/mod.toml", b"kind = \"content\"")]), None);
        assert_eq!(peek(&[("mod.toml", b"kind = \"textures\"")]), None);
        assert_eq!(peek(&[("mod.toml", b"kind = [")]), None);
        let mut padded = b"kind = \"content\"\n".to_vec();
        padded.resize(usize::try_from(MANIFEST_PEEK_BYTES).expect("small") + 1, b'\n');
        assert_eq!(peek(&[("mod.toml", &padded)]), None);
        assert_eq!(peek_kind(Cursor::new(b"not a zip".to_vec())), None);

        let dir = std::env::temp_dir().join(format!("avenue-scan-peek-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp folder");
        assert_eq!(peek_directory_kind(&dir), None);
        std::fs::write(dir.join(MANIFEST_FILE), "kind = \"content\"\n").expect("manifest written");
        assert_eq!(peek_directory_kind(&dir), Some(ModKind::Content));
        std::fs::remove_dir_all(&dir).expect("temp folder removed");
    }

    #[test]
    fn plain_relative_names_pass() {
        let limits = Limits::default();
        for name in ["mod.toml", "theme/parts/quick.html", "a b/c-d_e.png", "ünïcödé/файл.dat"] {
            assert_eq!(path_problem(name, &limits), None, "{name}");
        }
    }

    #[test]
    fn traversal_and_platform_tricks_are_refused() {
        let limits = Limits::default();
        for name in [
            "../evil",
            "a/../../evil",
            "/etc/passwd",
            "C:/Windows/evil.dll",
            "a\\..\\evil",
            "a//b",
            "con.txt",
            "dir/LPT1",
            "name.",
            "name ",
            "a\0b",
            "picture\u{202E}gnp.exe",
            "\u{2025}/evil",
            "file:stream",
        ] {
            assert!(path_problem(name, &limits).is_some(), "{name:?}");
        }
    }

    #[test]
    fn names_collide_after_case_and_unicode_folding() {
        let mut names = NameSet::default();
        assert_eq!(names.insert("Theme/Logo.png"), None);
        assert_eq!(names.insert("theme/logo.PNG"), Some("Theme/Logo.png".to_owned()));
        // "é" written precomposed and decomposed is one name on macOS.
        assert_eq!(names.insert("caf\u{e9}.txt"), None);
        assert!(names.insert("cafe\u{301}.txt").is_some());
    }
}
