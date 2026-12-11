//! `avenue-scan [--json | --describe-settings] [--kind content|wasm|native] <package.citymod | mod folder>`
//!
//! Prints the scan report, as text or as JSON, and exits with the verdict: 0 clean, 2 manual review required,
//! 3 blocked, 1 when the target cannot be read or the arguments are wrong. `--describe-settings` prints only the
//! report's `settings_schema` section as JSON (the settings the package declares, with their translations), with the
//! same exit code.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use avenue_scan::{ModKind, ScanOptions, ScanReport, Severity};

const USAGE: &str =
    "usage: avenue-scan [--json | --describe-settings] [--kind content|wasm|native] <package.citymod | mod folder>";

struct Args {
    json: bool,
    describe_settings: bool,
    kind: Option<ModKind>,
    target: PathBuf,
}

fn parse_args() -> Result<Args, String> {
    let mut json = false;
    let mut describe_settings = false;
    let mut kind = None;
    let mut target = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--json") => json = true,
            Some("--describe-settings") => describe_settings = true,
            Some("--kind") => {
                let value = args.next().ok_or("--kind needs a value")?;
                let value = value.to_str().ok_or("--kind value is not UTF-8")?;
                kind = Some(ModKind::parse(value).ok_or_else(|| format!("unknown kind `{value}`"))?);
            }
            Some("-h" | "--help") => return Err(String::new()),
            Some(flag) if flag.starts_with("--") => return Err(format!("unknown option `{flag}`")),
            _ if target.is_none() => target = Some(PathBuf::from(arg)),
            _ => return Err("only one target can be scanned at a time".to_owned()),
        }
    }
    let target = target.ok_or("no target given")?;
    if json && describe_settings {
        return Err("--json and --describe-settings print different things: give one".to_owned());
    }
    Ok(Args { json, describe_settings, kind, target })
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            if !message.is_empty() {
                eprintln!("avenue-scan: {message}");
            }
            eprintln!("{USAGE}");
            return ExitCode::from(1);
        }
    };
    let options = ScanOptions { declared_kind: args.kind, ..ScanOptions::default() };
    let report = match avenue_scan::scan_path(&args.target, &options) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("avenue-scan: {error}");
            return ExitCode::from(1);
        }
    };
    let mut stdout = std::io::stdout().lock();
    let written = if args.describe_settings {
        serde_json::to_writer_pretty(&mut stdout, &report.settings_schema)
            .map_err(std::io::Error::from)
            .and_then(|()| writeln!(stdout))
    } else if args.json {
        serde_json::to_writer_pretty(&mut stdout, &report).map_err(std::io::Error::from).and_then(|()| writeln!(stdout))
    } else {
        write_text(&mut stdout, &report)
    };
    if let Err(error) = written
        && error.kind() != std::io::ErrorKind::BrokenPipe
    {
        eprintln!("avenue-scan: cannot write the report: {error}");
        return ExitCode::from(1);
    }
    ExitCode::from(u8::try_from(report.verdict.exit_code()).unwrap_or(1))
}

/// Whether a character would act on the terminal instead of being shown: control characters drive it, and
/// invisible or text-direction characters hide or reorder what is printed around them.
fn drives_terminal(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{061C}' | '\u{FEFF}')
}

/// Text from the package, safe to print: every character that would act on the terminal is written as an
/// escape instead.
fn shown(text: &str) -> Cow<'_, str> {
    if !text.chars().any(drives_terminal) {
        return Cow::Borrowed(text);
    }
    Cow::Owned(text.chars().fold(String::with_capacity(text.len()), |mut out, c| {
        if drives_terminal(c) {
            let _ = write!(out, "{}", c.escape_unicode());
        } else {
            out.push(c);
        }
        out
    }))
}

fn write_text(out: &mut impl Write, report: &ScanReport) -> std::io::Result<()> {
    writeln!(out, "{}: {}", shown(&report.target), report.verdict.as_str())?;
    if let Some(kind) = report.kind {
        writeln!(out, "  kind: {}", kind.as_str())?;
    }
    if let Some(sha256) = &report.sha256 {
        writeln!(out, "  sha256: {sha256}")?;
    }
    if report.requires_owner_review {
        writeln!(out, "  requires the owner's review")?;
    }
    writeln!(out, "  {} files, scanned in {} ms", report.files.len(), report.scan_duration_ms)?;
    if let Some(wasm) = &report.wasm_summary {
        writeln!(
            out,
            "  wasm: {} imports, {} exports, {} functions, {} code bytes",
            wasm.imports.len(),
            wasm.exports.len(),
            wasm.defined_functions,
            wasm.code_bytes
        )?;
    }
    if let Some(dossier) = &report.native_dossier {
        for binary in &dossier.binaries {
            writeln!(
                out,
                "  native: {} {} {} {} ({} imports, {} exports)",
                shown(&binary.path),
                binary.format,
                binary.architecture,
                binary.object_kind,
                binary.imports_total,
                binary.exports_total
            )?;
        }
        if let Some(source) = &dossier.source {
            writeln!(
                out,
                "  source: {} files, {} lines, {} build scripts, {} dependencies",
                source.files,
                source.lines,
                source.build_scripts.len(),
                source.dependencies.len()
            )?;
        }
    }
    if let Some(settings) = &report.settings_schema
        && (!settings.settings.is_empty() || settings.error.is_some())
    {
        let ran = if settings.executed { ", read in the settings sandbox" } else { "" };
        writeln!(out, "  settings: {} from {}{ran}", settings.settings.len(), settings.source)?;
        if let Some(error) = &settings.error {
            writeln!(out, "  settings not shown: {}", shown(error))?;
        }
    }
    let mut findings: Vec<_> = report.findings.iter().collect();
    findings.sort_by(|a, b| b.severity.cmp(&a.severity).then_with(|| a.code.cmp(b.code)));
    for finding in findings {
        let level = match finding.severity {
            Severity::Reject => "REJECT",
            Severity::Review => "REVIEW",
            Severity::Warn => "warn",
            Severity::Info => "info",
        };
        let place = if finding.path.is_empty() { String::new() } else { format!(" {}:", shown(&finding.path)) };
        writeln!(out, "  [{level}] {}{place} {}", finding.code, shown(&finding.message))?;
    }
    Ok(())
}
