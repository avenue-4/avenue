//! Static verifier for Avenue mod packages.
//!
//! A mod package is a zip archive (or, while it is being written, a folder) with a `mod.toml` at its root. This
//! crate reads one without running anything from it and decides:
//!
//! - [`Verdict::Blocked`] when anything breaks a rule: an unsafe archive, a WebAssembly module outside the host
//!   ABI or the engine limits, markup that runs script or loads remote content, executable content where none
//!   belongs;
//! - [`Verdict::ManualReviewRequired`] for every native mod, which runs with the player's rights and so is never
//!   approved by a static check, and for content a person should look at;
//! - [`Verdict::Clean`] otherwise.
//!
//! Every reason is a [`Finding`] with a stable code. The registry, the launcher and the engine run the same
//! checks, so a package is judged the same everywhere.
//!
//! The one thing the scan runs is the `avenue_describe_settings` export of a wasm module that passed every static
//! check, in the engine's settings sandbox (no host function, capped fuel, memory and output), so the registry can
//! show the settings a mod declares from code. Native code is never run.

#![forbid(unsafe_code)]

mod archive;
mod content;
mod manifest;
mod markup;
mod native;
mod report;
mod settings;
mod wasm;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use sha2::{Digest, Sha256};

pub use av_mods::{
    DESCRIBE_FUEL, DESCRIBE_MEMORY_BYTES, MAX_SCHEMA_JSON_BYTES, SettingsExtract, SettingsExtractError,
    SettingsSchemaError, describe_wasm_settings, extract_wasm_settings, validate_settings_schema,
};
pub use content::FileSummary;
pub use manifest::ManifestSummary;
pub use native::{
    BinaryDossier, EmbeddedStrings, ImportedSymbol, NativeDossier, RiskCategory, SectionInfo, SourceDossier,
};
pub use report::{
    Finding, MAX_FINDINGS, ModKind, REPORT_SCHEMA, SCANNER_VERSION, ScanReport, Severity, SourceKind, Verdict,
};
pub use settings::SettingsSummary;
pub use wasm::{
    AbiFunction, AbiType, GUEST_EXPORTS, GUEST_MEMORY, HOST_IMPORTS, IMPORT_MODULE, OPTIONAL_GUEST_EXPORTS,
    OperatorStats, WasmCustomSection, WasmExport, WasmImport, WasmMemory, WasmPolicy, WasmSummary, WasmTable,
};

use archive::Entry;
use content::Role;
use report::Findings;

/// The manifest every package carries at its root.
pub const MANIFEST_FILE: &str = "mod.toml";
/// The WebAssembly module a wasm mod runs.
pub const WASM_FILE: &str = "mod.wasm";

/// The size limits a package must stay within. They match the registry's: a code or interface package
/// ([`Limits::code`]) and a content package ([`Limits::content`]), whose models, textures and fonts run larger.
#[derive(Clone, Debug)]
pub struct Limits {
    /// The most files a package may hold.
    pub max_entries: usize,
    /// The most bytes a package may unpack to, all files together.
    pub max_total_uncompressed: u64,
    /// The highest compression ratio an entry, or the whole archive, may have.
    pub max_ratio: u64,
    /// Sizes below this are not held to [`Limits::max_ratio`]: small files of zeros compress very well.
    pub ratio_floor: u64,
    /// The longest entry name, in bytes.
    pub max_path_bytes: usize,
    /// The deepest folder nesting.
    pub max_depth: usize,
    /// The largest text file (manifest, readme, script, markup, style sheet).
    pub max_text_bytes: usize,
    /// The largest picture or font file.
    pub max_image_bytes: u64,
    /// The largest package file read at all.
    pub max_package_bytes: u64,
    /// The WebAssembly policy.
    pub wasm: WasmPolicy,
}

impl Limits {
    /// The limits of a code or interface package (`kind = "wasm"` or `"native"`, or no kind at all).
    pub fn code() -> Limits {
        Limits {
            max_entries: 2_000,
            max_total_uncompressed: 512 << 20,
            max_ratio: 100,
            ratio_floor: 64 << 10,
            max_path_bytes: 1_024,
            max_depth: 32,
            max_text_bytes: 8 << 20,
            max_image_bytes: 64 << 20,
            max_package_bytes: 128 << 20,
            wasm: WasmPolicy::default(),
        }
    }

    /// The limits of a content package (`kind = "content"`): a larger package, unpacked size and picture or font.
    /// The entry count, the compression ratio and the text limit stay those of a code package.
    pub fn content() -> Limits {
        Limits {
            max_total_uncompressed: 2_560 << 20,
            max_image_bytes: 128 << 20,
            max_package_bytes: 900 << 20,
            ..Limits::code()
        }
    }

    /// The limits of a package of `kind`: the content limits for content, the code limits otherwise.
    pub fn for_kind(kind: Option<ModKind>) -> Limits {
        match kind {
            Some(ModKind::Content) => Limits::content(),
            Some(ModKind::Wasm | ModKind::Native) | None => Limits::code(),
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Limits::code()
    }
}

/// What the caller knows besides the package itself.
#[derive(Clone, Debug, Default)]
pub struct ScanOptions {
    /// The kind the package was submitted as (the registry form, the launcher listing). A manifest that says
    /// otherwise is refused.
    pub declared_kind: Option<ModKind>,
    /// The limits to hold the package to. `None` picks them from the package's kind ([`ScanOptions::limits_for`]).
    pub limits: Option<Limits>,
}

impl ScanOptions {
    /// The limits a package whose manifest says `manifest_kind` is held to. Limits the caller set are used as they
    /// are; otherwise a package gets the content limits only when its manifest says content and it was not
    /// submitted as another kind.
    pub fn limits_for(&self, manifest_kind: Option<ModKind>) -> Limits {
        if let Some(limits) = &self.limits {
            return limits.clone();
        }
        let content =
            manifest_kind == Some(ModKind::Content) && matches!(self.declared_kind, None | Some(ModKind::Content));
        Limits::for_kind(content.then_some(ModKind::Content))
    }
}

/// A failure to read what was asked to be scanned. Problems inside the package are findings, not errors.
#[derive(Debug)]
pub enum ScanError {
    Io { path: PathBuf, source: std::io::Error },
}

impl std::fmt::Display for ScanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScanError::Io { path, source } => write!(f, "cannot read {}: {source}", path.display()),
        }
    }
}

impl std::error::Error for ScanError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ScanError::Io { source, .. } => Some(source),
        }
    }
}

/// Scans a package file or a mod folder.
pub fn scan_path(path: &Path, options: &ScanOptions) -> Result<ScanReport, ScanError> {
    let io = |source| ScanError::Io { path: path.to_owned(), source };
    let metadata = std::fs::metadata(path).map_err(io)?;
    if metadata.is_dir() {
        return scan_directory(path, options);
    }
    let started = Instant::now();
    let target = path.display().to_string();
    let kind = worth_peeking(metadata.len(), options)
        .then(|| std::fs::File::open(path).ok().and_then(archive::peek_kind))
        .flatten();
    let limits = options.limits_for(kind);
    if metadata.len() > limits.max_package_bytes {
        let mut findings = Findings::default();
        too_large(metadata.len(), &limits, &mut findings);
        return Ok(Scan::new(target, SourceKind::Package, findings).finish(started));
    }
    let bytes = std::fs::read(path).map_err(io)?;
    Ok(scan_package_named(target, &bytes, options, started))
}

/// Scans a package held in memory.
pub fn scan_package(bytes: &[u8], options: &ScanOptions) -> ScanReport {
    scan_package_named("<memory>".to_owned(), bytes, options, Instant::now())
}

fn scan_package_named(target: String, bytes: &[u8], options: &ScanOptions, started: Instant) -> ScanReport {
    let mut scan = Scan::new(target, SourceKind::Package, Findings::default());
    scan.sha256 = Some(hex(&Sha256::digest(bytes)));
    let kind =
        worth_peeking(bytes.len() as u64, options).then(|| archive::peek_kind(std::io::Cursor::new(bytes))).flatten();
    let limits = options.limits_for(kind);
    if bytes.len() as u64 > limits.max_package_bytes {
        too_large(bytes.len() as u64, &limits, &mut scan.findings);
        return scan.finish(started);
    }
    if let Some(entries) = archive::read_package(bytes, &limits, &mut scan.findings) {
        scan.analyze(&entries, options, &limits);
    }
    scan.finish(started)
}

/// Whether the kind a package's manifest names can change its limits: the caller set none, and the file is no
/// larger than a package of any kind may be.
fn worth_peeking(package_bytes: u64, options: &ScanOptions) -> bool {
    options.limits.is_none() && package_bytes <= Limits::content().max_package_bytes
}

/// Refuses a package file larger than its kind may be.
fn too_large(bytes: u64, limits: &Limits, findings: &mut Findings) {
    findings.add(
        "Z014",
        Severity::Reject,
        "",
        format!("{bytes} bytes, over the {} a package file may have", limits.max_package_bytes),
    );
}

/// Scans a mod folder: the files a package of it would hold. Folders a build leaves behind (`target/` with a
/// `CACHEDIR.TAG`) and `.git` are skipped.
pub fn scan_directory(root: &Path, options: &ScanOptions) -> Result<ScanReport, ScanError> {
    let started = Instant::now();
    let mut scan = Scan::new(root.display().to_string(), SourceKind::Directory, Findings::default());
    let limits = options.limits_for(archive::peek_directory_kind(root));
    let entries = archive::read_directory(root, &limits, &mut scan.findings)?;
    scan.analyze(&entries, options, &limits);
    let files: BTreeSet<(String, String)> =
        scan.files.iter().map(|file| (file.path.clone(), file.sha256.clone())).collect();
    scan.sha256 = Some(archive::tree_hash(&files));
    Ok(scan.finish(started))
}

/// Checks one WebAssembly module against the host ABI and the policy, outside of any package.
pub fn check_wasm(path: &str, bytes: &[u8], policy: &WasmPolicy) -> (WasmSummary, Vec<Finding>) {
    let mut findings = Findings::default();
    let summary = wasm::check(path, bytes, policy, &mut findings);
    (summary, findings.into_vec())
}

/// Builds the dossier of one native binary, outside of any package.
pub fn native_dossier(path: &str, bytes: &[u8]) -> (BinaryDossier, Vec<Finding>) {
    let mut findings = Findings::default();
    let dossier = native::inspect(path, bytes, &mut findings);
    (dossier, findings.into_vec())
}

/// Lowercase hexadecimal of a byte string.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// A scan in progress.
struct Scan {
    target: String,
    source: SourceKind,
    findings: Findings,
    kind: Option<ModKind>,
    sha256: Option<String>,
    manifest: Option<ManifestSummary>,
    wasm: Option<WasmSummary>,
    native: Option<NativeDossier>,
    settings: Option<SettingsSummary>,
    files: Vec<FileSummary>,
}

impl Scan {
    fn new(target: String, source: SourceKind, findings: Findings) -> Self {
        Scan {
            target,
            source,
            findings,
            kind: None,
            sha256: None,
            manifest: None,
            wasm: None,
            native: None,
            settings: None,
            files: Vec::new(),
        }
    }

    /// Runs every check over the entries of a package, held to `limits`.
    fn analyze(&mut self, entries: &[Entry], options: &ScanOptions, limits: &Limits) {
        let findings = &mut self.findings;
        let manifest_entry = entries.iter().find(|entry| entry.path == MANIFEST_FILE);
        if let Some(entry) = manifest_entry {
            self.manifest = manifest::parse(&entry.bytes, limits, findings);
        } else {
            let nested = entries.iter().find(|entry| entry.path.ends_with("/mod.toml"));
            let hint = nested.map_or(String::new(), |entry| {
                format!(" (there is one at `{}`: the package must not wrap the mod in a folder)", entry.path)
            });
            findings.add("S001", Severity::Reject, "", format!("no `{MANIFEST_FILE}` at the package root{hint}"));
        }
        let manifest_kind = self.manifest.as_ref().and_then(|summary| summary.kind.as_deref()).and_then(ModKind::parse);
        if let (Some(declared), Some(manifest_kind)) = (options.declared_kind, manifest_kind)
            && declared != manifest_kind
        {
            findings.add(
                "S003",
                Severity::Reject,
                MANIFEST_FILE,
                format!(
                    "submitted as a {} mod, but `{MANIFEST_FILE}` says `kind = \"{}\"`",
                    declared.as_str(),
                    manifest_kind.as_str()
                ),
            );
        }
        let kind = manifest_kind.or(options.declared_kind);
        self.kind = kind;

        let mut binaries = Vec::new();
        let mut wasm_entry = None;
        for entry in entries {
            let (summary, role) = content::inspect(entry, kind, findings);
            content::check_size(entry, limits, findings);
            content::scan_signatures(entry, role, kind, findings);
            match role {
                Role::Wasm if entry.path == WASM_FILE => wasm_entry = Some(entry),
                Role::Wasm if kind == Some(ModKind::Wasm) => findings.add(
                    "W013",
                    Severity::Review,
                    &entry.path,
                    format!("a WebAssembly module besides `{WASM_FILE}`: the engine never loads it"),
                ),
                Role::NativeBinary => binaries.push(native::inspect(&entry.path, &entry.bytes, findings)),
                Role::Markup(markup_kind) => {
                    markup::scan(&entry.path, &entry.bytes, markup_kind, limits, findings);
                }
                Role::Wasm | Role::Manifest | Role::Other => {}
            }
            self.files.push(summary);
        }

        let mut checked_wasm = None;
        let mut wasm_held_back = None;
        if kind == Some(ModKind::Wasm) {
            match wasm_entry {
                Some(entry) => {
                    let rejections = findings.rejections();
                    let summary = wasm::check(&entry.path, &entry.bytes, &limits.wasm, findings);
                    if findings.rejections() == rejections {
                        checked_wasm = Some(entry.bytes.as_slice());
                    } else {
                        wasm_held_back = Some("the module breaks the WebAssembly policy, so it was not run");
                    }
                    if let Some(expected) = self.manifest.as_ref().and_then(|m| m.wasm_sha256.as_deref())
                        && expected != summary.sha256
                    {
                        findings.add(
                            "S005",
                            Severity::Reject,
                            MANIFEST_FILE,
                            format!("`[wasm] sha256` is {expected}, but `{WASM_FILE}` hashes to {}", summary.sha256),
                        );
                    }
                    self.wasm = Some(summary);
                }
                // A mod folder holds the source of the module; only a package must carry the built module.
                None if self.source == SourceKind::Directory => findings.add(
                    "S009",
                    Severity::Info,
                    "",
                    format!("no `{WASM_FILE}` yet: build the module before packaging the mod"),
                ),
                None => findings.add(
                    "S009",
                    Severity::Reject,
                    "",
                    format!("a wasm mod without `{WASM_FILE}` at the package root"),
                ),
            }
        }

        if kind == Some(ModKind::Native) {
            findings.add(
                "N000",
                Severity::Review,
                "",
                "a native mod runs with the player's rights: it is never approved without the owner's review",
            );
            let source = native::source_dossier(
                entries.iter().map(|entry| (entry.path.as_str(), entry.bytes.as_slice())),
                findings,
            );
            self.native = Some(NativeDossier { binaries, source });
        }

        if let Some(summary) = &self.manifest {
            let input = settings::SettingsInput {
                kind,
                manifest: manifest_entry.map(|entry| entry.bytes.as_slice()),
                manifest_has_settings: summary.settings > 0,
                checked_wasm,
                wasm_held_back,
            };
            self.settings = Some(settings::describe(&input, findings));
        }
    }

    fn finish(self, started: Instant) -> ScanReport {
        let blocked = self.findings.any(Severity::Reject);
        let requires_owner_review = self.kind == Some(ModKind::Native) || self.findings.any(Severity::Review);
        let verdict = if blocked {
            Verdict::Blocked
        } else if requires_owner_review {
            Verdict::ManualReviewRequired
        } else {
            Verdict::Clean
        };
        let mut files = self.files;
        files.sort_by(|a, b| a.path.cmp(&b.path));
        ScanReport {
            schema: REPORT_SCHEMA,
            scanner_version: SCANNER_VERSION,
            target: self.target,
            source: self.source,
            verdict,
            requires_owner_review,
            kind: self.kind,
            sha256: self.sha256,
            findings: self.findings.into_vec(),
            manifest_summary: self.manifest,
            wasm_summary: self.wasm,
            native_dossier: self.native,
            settings_schema: self.settings,
            files,
            scan_duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_is_lowercase_and_padded() {
        assert_eq!(hex(&[0x00, 0x0f, 0xab]), "000fab");
    }

    #[test]
    fn limits_match_the_published_policy() {
        let limits = Limits::default();
        assert_eq!(limits.max_entries, 2_000);
        assert_eq!(limits.max_total_uncompressed, 512 * 1024 * 1024);
        assert_eq!(limits.max_package_bytes, 128 * 1024 * 1024);
        assert_eq!(limits.max_ratio, 100);
    }
}
