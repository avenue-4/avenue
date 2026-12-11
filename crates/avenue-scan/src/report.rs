//! The report a scan produces: the verdict, the findings, and the summaries the owner and the review agent read.

use serde::Serialize;

use crate::content::FileSummary;
use crate::manifest::ManifestSummary;
use crate::native::NativeDossier;
use crate::settings::SettingsSummary;
use crate::wasm::WasmSummary;

/// The schema name written into every JSON report, bumped when a field changes meaning.
pub const REPORT_SCHEMA: &str = "avenue-scan/report@1";
/// The version of this scanner.
pub const SCANNER_VERSION: &str = env!("CARGO_PKG_VERSION");
/// The most findings one report keeps; a hostile package cannot grow the report without bound.
pub const MAX_FINDINGS: usize = 2_000;

/// How much a finding weighs in the verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// A fact for the record; it changes nothing.
    Info,
    /// Worth a look, but not enough on its own to hold the package.
    Warn,
    /// The owner must look at the package before it is published.
    Review,
    /// The package is refused.
    Reject,
}

/// What the scan concludes about a package.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// No finding holds the package back: it may be published without a human look.
    Clean,
    /// The package is not refused, but a human must approve it first. Every native mod ends here.
    ManualReviewRequired,
    /// At least one finding refuses the package.
    Blocked,
}

impl Verdict {
    /// The process exit code the command line reports for this verdict.
    pub fn exit_code(self) -> i32 {
        match self {
            Verdict::Clean => 0,
            Verdict::ManualReviewRequired => 2,
            Verdict::Blocked => 3,
        }
    }

    /// The verdict as it is written in the JSON report.
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Clean => "clean",
            Verdict::ManualReviewRequired => "manual_review_required",
            Verdict::Blocked => "blocked",
        }
    }
}

/// The three kinds of mod a manifest may declare.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModKind {
    /// Data files and sandboxed Lua only.
    Content,
    /// A WebAssembly module run by the engine's sandbox.
    Wasm,
    /// A Rust crate linked into the game: full process rights, so always reviewed by the owner.
    Native,
}

impl ModKind {
    /// The kind named by a manifest's `kind` field.
    pub fn parse(text: &str) -> Option<ModKind> {
        match text {
            "content" => Some(ModKind::Content),
            "wasm" => Some(ModKind::Wasm),
            "native" => Some(ModKind::Native),
            _ => None,
        }
    }

    /// The kind as a manifest writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            ModKind::Content => "content",
            ModKind::Wasm => "wasm",
            ModKind::Native => "native",
        }
    }
}

/// What was scanned: a packed `.citymod` archive or an unpacked mod folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Package,
    Directory,
}

/// One thing the scan noticed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// A stable rule code: `Z` archive, `S` manifest and settings, `W` WebAssembly, `T` markup, `X` executable
    /// content, `A` nested archive, `N` native dossier.
    pub code: &'static str,
    pub severity: Severity,
    /// The entry the finding is about, empty for the package as a whole.
    pub path: String,
    pub message: String,
}

/// The findings of one scan, capped at [`MAX_FINDINGS`].
#[derive(Debug, Default)]
pub(crate) struct Findings {
    list: Vec<Finding>,
    dropped: usize,
    /// The highest severity among the dropped findings: a dropped rejection still rejects.
    worst_dropped: Option<Severity>,
}

impl Findings {
    /// Records a finding. Past the cap only the count and the highest severity of the dropped ones are kept.
    pub fn add(&mut self, code: &'static str, severity: Severity, path: &str, message: impl Into<String>) {
        if self.list.len() < MAX_FINDINGS {
            self.list.push(Finding { code, severity, path: path.to_owned(), message: message.into() });
        } else {
            self.dropped += 1;
            self.worst_dropped = Some(self.worst_dropped.map_or(severity, |worst| worst.max(severity)));
        }
    }

    /// Whether any finding, kept or dropped, has this severity.
    pub fn any(&self, severity: Severity) -> bool {
        self.worst_dropped == Some(severity) || self.list.iter().any(|f| f.severity == severity)
    }

    /// How many findings refuse the package; once a dropped one refused, every dropped one counts.
    pub fn rejections(&self) -> usize {
        let dropped = if self.worst_dropped == Some(Severity::Reject) { self.dropped } else { 0 };
        self.list.iter().filter(|f| f.severity == Severity::Reject).count() + dropped
    }

    /// The kept findings, plus one summary of the dropped ones at their highest severity.
    pub fn into_vec(mut self) -> Vec<Finding> {
        if let Some(worst) = self.worst_dropped {
            self.list.push(Finding {
                code: "Z999",
                severity: worst,
                path: String::new(),
                message: format!("{} more findings were not recorded", self.dropped),
            });
        }
        self.list
    }
}

/// The full result of a scan.
#[derive(Clone, Debug, Serialize)]
pub struct ScanReport {
    pub schema: &'static str,
    pub scanner_version: &'static str,
    /// The path that was scanned, as given.
    pub target: String,
    pub source: SourceKind,
    pub verdict: Verdict,
    /// Whether the owner must approve the package: always for a native mod, and whenever a finding asks for it.
    pub requires_owner_review: bool,
    /// The mod kind the manifest declares (or the one the caller declared when the manifest has none).
    pub kind: Option<ModKind>,
    /// SHA-256 of the package file; for a folder, of the sorted list of its files' paths and hashes.
    pub sha256: Option<String>,
    pub findings: Vec<Finding>,
    pub manifest_summary: Option<ManifestSummary>,
    /// The checked `mod.wasm` of a wasm mod.
    pub wasm_summary: Option<WasmSummary>,
    /// The review material of a native mod: its source and every binary it ships.
    pub native_dossier: Option<NativeDossier>,
    /// The settings the package declares, with their translations; `None` without a readable manifest.
    pub settings_schema: Option<SettingsSummary>,
    pub files: Vec<FileSummary>,
    pub scan_duration_ms: u64,
}

impl ScanReport {
    /// Whether a finding with this code was recorded.
    pub fn has(&self, code: &str) -> bool {
        self.findings.iter().any(|f| f.code == code)
    }

    /// The findings with this code.
    pub fn with_code<'a>(&'a self, code: &'a str) -> impl Iterator<Item = &'a Finding> + 'a {
        self.findings.iter().filter(move |f| f.code == code)
    }

    /// The findings at or above a severity.
    pub fn at_least(&self, severity: Severity) -> impl Iterator<Item = &Finding> + '_ {
        self.findings.iter().filter(move |f| f.severity >= severity)
    }
}
