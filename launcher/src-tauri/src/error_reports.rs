//! Error reports: strictly opt-in, fail-closed.
//!
//! The owner's rule: if the player does not confirm, nothing is sent, not even by accident or because of a bug.
//! How the code keeps it:
//!
//! - **One consent value per kind.** Two kinds ([`ConsentKind`]): crash reports (the engine crashed or panicked)
//!   in `[crashReports]` and launcher error reports in `[launcherReports]` of `avenue-launcher.toml`
//!   ([`ConsentRecord`]). Only a record with `consent = "granted"`, a timestamp, the current [`NOTICE_VERSION`]
//!   and an install id counts as consent ([`state_of`]). Missing, "denied", a typo, an older notice: all off.
//!   Only [`grant`] writes "granted"; the config defaults, the JSON migration and serde defaults all give `None`.
//!   The two kinds are independent: a grant for one never lets a report of the other kind out.
//! - **A token to send.** [`GrantedConsent`] has a private field, so only [`granted_now`] can make one, and it
//!   does so only after reading the config file from disk at that moment, for one kind. Building a report
//!   ([`engine_report`], [`launcher_report`]), queueing it ([`enqueue`]) and posting it ([`Transport::post`]) all
//!   take one of the report's own kind, so code that sends without consent does not compile.
//! - **Checked again at send time.** [`flush`] asks for a fresh token of the report's kind before every request,
//!   and drops (never sends) a queued report whose kind has no consent now or that was made under another
//!   install id (a consent given earlier and revoked since).
//! - **Deleting.** Each report carries `delete_key_sha256`, the SHA-256 of a random secret kept in the local
//!   store for its install id ([`Store::keys`]); the secret itself is sent only by [`delete_my_data`], which
//!   asks the registry to delete every report of that install, then clears the local queue, history and keys.
//!   The caller then gives each grant a new install id ([`rotate`], which keeps the consent as it is).
//! - **No collection while off.** The engine's output is kept for a report only when the consent was granted at
//!   launch; with no consent at exit no report is built at all, so nothing from before a consent is sent later.
//! - **Revoking** ([`revoke`]) deletes the unsent queue first, then writes "denied". A later grant gets a new
//!   install id.
//! - **Never stuck.** A report the registry refuses for good (a 4xx such as 422) is dropped, so it cannot block
//!   the reports behind it; a busy or unreachable registry (408, 429, 5xx, no answer) keeps the queue for the
//!   next start ([`SendError`]).
//! - **Encrypted.** A release build posts only to `https://`; debug and test builds may use a loopback registry.

use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// The version of the consent notice (the dialog and Settings > Privacy text, and the report's fields). A consent
/// given for another version is not a consent: the player is asked again. Raise it when a report carries more.
/// Version 2: two separate consents, and reports carry `delete_key_sha256`.
pub const NOTICE_VERSION: u32 = 2;
pub const GRANTED: &str = "granted";
pub const DENIED: &str = "denied";
/// Path on the registry (`registry::registry_url`).
pub const ENDPOINT: &str = "/api/v1/error-reports";
/// Deletes every report of one install, given its delete secret (`website/app/error_reports.py`).
pub const DELETE_ENDPOINT: &str = "/api/v1/error-reports/delete";
/// Unsent reports kept for the next start; the oldest are dropped first.
pub const MAX_QUEUE: usize = 20;
/// Sent reports listed in Settings > Privacy.
pub const MAX_SENT_LOG: usize = 100;
/// Lines of engine output a report carries.
pub const LOG_TAIL: usize = 200;
/// The longest message a report carries, in characters (the website's `ErrorReportIn.message` limit).
pub const MAX_MESSAGE_CHARS: usize = 4000;
/// A report is small; a registry that does not answer quickly is tried again at the next start.
pub const SEND_TIMEOUT: Duration = Duration::from_secs(5);
/// Plain `http://` (a local registry) is reachable only in debug builds, unit tests and builds with the opt-in
/// `test-http` feature; a shipped release binary posts strictly to `https://`.
const ALLOW_PLAIN_HTTP: bool = cfg!(any(debug_assertions, test, feature = "test-http"));
/// The queue and the sent list, next to the config. Internal state (not settings), so JSON like the wire format.
pub const STORE_FILE: &str = "avenue-error-reports.json";
/// Emitted with a [`SentEntry`] after each report the registry accepted (the window shows a toast).
pub const SENT_EVENT: &str = "avenue://error-report-sent";

/// Build-time switch: a launcher built with `AVENUE_ERROR_REPORTS=off` can never send, whatever the config says.
pub const COMPILED_IN: bool = match option_env!("AVENUE_ERROR_REPORTS") {
    Some(v) => !matches!(v.as_bytes(), b"off"),
    None => true,
};

/// The two things a player can allow separately.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConsentKind {
    /// The engine crashed or panicked (`engine_crash`, `engine_panic`).
    Crash,
    /// A failure of the launcher itself (`launcher_error`).
    Launcher,
}

impl ConsentKind {
    pub const ALL: [ConsentKind; 2] = [ConsentKind::Crash, ConsentKind::Launcher];

    /// This kind's record in a config.
    pub fn of(self, cfg: &crate::config::LauncherConfig) -> Option<&ConsentRecord> {
        match self {
            ConsentKind::Crash => cfg.crash_reports.as_ref(),
            ConsentKind::Launcher => cfg.launcher_reports.as_ref(),
        }
    }

    pub fn slot(self, cfg: &mut crate::config::LauncherConfig) -> &mut Option<ConsentRecord> {
        match self {
            ConsentKind::Crash => &mut cfg.crash_reports,
            ConsentKind::Launcher => &mut cfg.launcher_reports,
        }
    }

    pub fn other(self) -> ConsentKind {
        match self {
            ConsentKind::Crash => ConsentKind::Launcher,
            ConsentKind::Launcher => ConsentKind::Crash,
        }
    }
}

/// `[crashReports]` or `[launcherReports]` in the config file.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct ConsentRecord {
    /// "granted" or "denied". Anything else counts as never answered.
    pub consent: String,
    /// When the player chose, RFC 3339 UTC.
    pub answered_at: String,
    /// The [`NOTICE_VERSION`] the player saw.
    pub notice_version: u32,
    /// Random, made at a grant (shared with the other kind's grant when there is one), cleared on revoke,
    /// replaced after "Delete my data". Lets reports from one install be grouped.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub install_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ConsentState {
    /// Never answered, or answered for an older notice: the window asks.
    Unanswered,
    Denied,
    Granted,
}

/// What a record means. Fail-closed: only an exact, complete grant for the current notice is [`ConsentState::Granted`].
pub fn state_of(rec: Option<&ConsentRecord>) -> ConsentState {
    match rec {
        Some(r)
            if r.consent == GRANTED
                && r.notice_version == NOTICE_VERSION
                && !r.answered_at.is_empty()
                && valid_install_id(&r.install_id) =>
        {
            ConsentState::Granted
        }
        Some(r) if r.consent == DENIED => ConsentState::Denied,
        _ => ConsentState::Unanswered,
    }
}

fn valid_install_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Proof that the config file on disk held a valid grant when it was read. The private field keeps every other
/// module from making one.
#[derive(Debug)]
pub struct GrantedConsent {
    kind: ConsentKind,
    install_id: String,
}

impl GrantedConsent {
    pub fn install_id(&self) -> &str {
        &self.install_id
    }
}

/// Only the consent tables of the config file (the rest is not needed and must not make the check fail).
#[derive(Deserialize)]
struct ConsentOnly {
    #[serde(rename = "crashReports")]
    crash_reports: Option<ConsentRecord>,
    #[serde(rename = "launcherReports")]
    launcher_reports: Option<ConsentRecord>,
}

/// Reads `config_path` now and gives a token for `kind` only if the file holds a grant of that kind. A missing
/// file, a file that does not parse, an older notice or a build with [`COMPILED_IN`] off: `None`.
pub fn granted_now(config_path: &Path, kind: ConsentKind) -> Option<GrantedConsent> {
    if !COMPILED_IN {
        return None;
    }
    let text = std::fs::read_to_string(config_path).ok()?;
    let both = toml::from_str::<ConsentOnly>(&text).ok()?;
    let rec = match kind {
        ConsentKind::Crash => both.crash_reports,
        ConsentKind::Launcher => both.launcher_reports,
    }?;
    (state_of(Some(&rec)) == ConsentState::Granted).then(|| GrantedConsent { kind, install_id: rec.install_id })
}

/// The record of a grant of `kind`: the only place "granted" is written. The install id is the one of `other`
/// (the other kind's record) when that is a grant, so one install has one id; else a new one.
/// (`_kind` names the kind at the call sites; the record is the same for both.)
pub fn grant(
    _kind: ConsentKind,
    notice_version_seen: u32,
    other: Option<&ConsentRecord>,
) -> Result<ConsentRecord, String> {
    if notice_version_seen != NOTICE_VERSION {
        return Err(format!("the notice shown was version {notice_version_seen}, the current one is {NOTICE_VERSION}"));
    }
    let install_id = other
        .filter(|o| state_of(Some(o)) == ConsentState::Granted)
        .map(|o| o.install_id.clone())
        .unwrap_or_else(random_hex);
    Ok(ConsentRecord {
        consent: GRANTED.into(),
        answered_at: rfc3339(now_secs()),
        notice_version: NOTICE_VERSION,
        install_id,
    })
}

/// The same record with a new install id, after "Delete my data". A grant stays a grant (with the same time
/// and notice); anything else is returned unchanged, so this never turns a record into a grant.
pub fn rotate(rec: &ConsentRecord, new_install_id: &str) -> ConsentRecord {
    if state_of(Some(rec)) == ConsentState::Granted && valid_install_id(new_install_id) {
        ConsentRecord { install_id: new_install_id.to_owned(), ..rec.clone() }
    } else {
        rec.clone()
    }
}

/// A new install id for [`rotate`].
pub fn new_install_id() -> String {
    random_hex()
}

/// The record of "Don't send" (and of a revoke).
pub fn deny() -> ConsentRecord {
    ConsentRecord {
        consent: DENIED.into(),
        answered_at: rfc3339(now_secs()),
        notice_version: NOTICE_VERSION,
        install_id: String::new(),
    }
}

/// Revoking one kind: its unsent reports are deleted first, so even if writing the config fails nothing of that
/// kind is left to send. The caller then saves [`deny`] to the config.
pub fn revoke(store_path: &Path, kind: ConsentKind) -> Result<ConsentRecord, String> {
    retain_queue(store_path, |r| r.kind.consent() != kind)?;
    Ok(deny())
}

// --- Reports ----------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportKind {
    /// The engine exited with a non-zero code or was killed by a signal.
    EngineCrash,
    /// A Rust panic in the engine's output.
    EnginePanic,
    /// A real failure in the launcher itself (not a cancel).
    LauncherError,
}

impl ReportKind {
    /// The consent a report of this kind needs.
    pub fn consent(self) -> ConsentKind {
        match self {
            ReportKind::EngineCrash | ReportKind::EnginePanic => ConsentKind::Crash,
            ReportKind::LauncherError => ConsentKind::Launcher,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModRef {
    pub id: String,
    pub version: String,
}

/// One report, as `POST /api/v1/error-reports` takes it (`website/app/error_reports.py`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    /// Random; lets the registry ignore a report sent twice (a retry after a lost answer).
    pub report_id: String,
    pub install_id: String,
    pub created_at: String,
    pub launcher_version: String,
    pub engine_version: Option<String>,
    pub os: String,
    pub arch: String,
    pub kind: ReportKind,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    /// The panic message, the exit, or the launcher's error, with paths scrubbed.
    pub message: String,
    /// The last [`LOG_TAIL`] lines of engine output, scrubbed.
    pub log_tail: Vec<String>,
    /// The mods enabled for that launch.
    pub mods: Vec<ModRef>,
    /// SHA-256 (hex) of this install's delete secret ([`Store::keys`]), set by [`enqueue`]. The secret itself
    /// never leaves the machine except in [`delete_my_data`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete_key_sha256: Option<String>,
}

impl Report {
    /// One line for the Privacy list and the toast.
    pub fn summary(&self) -> String {
        let what = match self.kind {
            ReportKind::EngineCrash => "Engine crash",
            ReportKind::EnginePanic => "Engine panic",
            ReportKind::LauncherError => "Launcher error",
        };
        let first = self.message.lines().next().unwrap_or("").trim();
        let first: String = first.chars().take(140).collect();
        if first.is_empty() { what.to_owned() } else { format!("{what}: {first}") }
    }
}

/// What the launcher knows about this machine and launch, without anything about the player.
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub engine_version: Option<String>,
    pub mods: Vec<ModRef>,
}

/// How a run of the engine ended, as `launch::Runner` saw it.
#[derive(Debug, Clone, Default)]
pub struct EngineExit {
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    /// The player pressed Stop: never reported.
    pub stopped_by_user: bool,
    /// The first panic seen in the output ("panicked at ...", plus its message line).
    pub panic: Option<String>,
    /// The last lines of output (empty unless the consent was granted at launch).
    pub tail: Vec<String>,
}

/// SIGHUP, SIGINT, SIGTERM: someone asked the engine to stop; not a crash.
const STOP_SIGNALS: [i32; 3] = [1, 2, 15];

/// The kind and message of an engine run worth reporting, or `None`.
pub fn classify(exit: &EngineExit) -> Option<(ReportKind, String)> {
    if exit.stopped_by_user {
        return None;
    }
    if let Some(p) = &exit.panic {
        return Some((ReportKind::EnginePanic, p.clone()));
    }
    if let Some(sig) = exit.signal {
        if STOP_SIGNALS.contains(&sig) {
            return None;
        }
        return Some((ReportKind::EngineCrash, format!("terminated by signal {sig}{}", signal_name(sig))));
    }
    match exit.exit_code {
        Some(code) if code != 0 => Some((ReportKind::EngineCrash, format!("exited with {}", describe_exit_code(code)))),
        _ => None,
    }
}

/// An exit code as a player reads it: a Windows NTSTATUS (`0xC0000005`, which the OS reports as a negative
/// number) by its hex value and name, any other code as a number.
pub fn describe_exit_code(code: i32) -> String {
    let status = code as u32;
    // Error (0xC...) and warning (0x8...) severities of NTSTATUS; ordinary exit codes are small.
    if status < 0x8000_0000 {
        return format!("code {code}");
    }
    let name = match status {
        0xC000_0005 => " (access violation)",
        0xC000_0409 => " (stack buffer overrun)",
        0xC000_00FD => " (stack overflow)",
        0xC000_001D => " (illegal instruction)",
        0xC000_0094 => " (integer divide by zero)",
        0xC000_0374 => " (heap corruption)",
        0xC000_0135 => " (a required DLL was not found)",
        0xC000_0142 => " (a DLL failed to initialize)",
        0xC000_013A => " (stopped with Ctrl+C)",
        0xC000_0017 => " (not enough memory)",
        0x8000_0003 => " (breakpoint)",
        _ => "",
    };
    format!("code 0x{status:08X}{name}")
}

fn signal_name(sig: i32) -> &'static str {
    match sig {
        4 => " (SIGILL)",
        5 => " (SIGTRAP)",
        6 => " (SIGABRT)",
        7 | 10 => " (SIGBUS)",
        8 => " (SIGFPE)",
        9 => " (SIGKILL)",
        11 => " (SIGSEGV)",
        _ => "",
    }
}

/// Watches engine output for a panic and keeps the last lines. Fed only when the consent was granted at launch.
#[derive(Debug, Default)]
pub struct OutputWatch {
    tail: VecDeque<String>,
    panic: Option<String>,
    /// The header line of a panic whose message is on the next line (Rust 1.73+: "panicked at file:line:col:").
    pending: Option<String>,
}

impl OutputWatch {
    pub fn push(&mut self, line: &str) {
        if self.tail.len() == LOG_TAIL {
            self.tail.pop_front();
        }
        self.tail.push_back(line.to_owned());
        if self.panic.is_some() {
            return;
        }
        if let Some(head) = self.pending.take() {
            self.panic = Some(format!("{head} {}", line.trim()));
        } else if let Some(at) = line.find("panicked at ") {
            let head = line[at..].trim().to_owned();
            if head.ends_with(':') {
                self.pending = Some(head);
            } else {
                self.panic = Some(head);
            }
        }
    }

    pub fn finish(mut self) -> (Option<String>, Vec<String>) {
        let panic = self.panic.take().or(self.pending.take());
        (panic, self.tail.into_iter().collect())
    }
}

/// A report of an engine run, or `None` when the run is not one to report. Needs the consent token.
pub fn engine_report(consent: &GrantedConsent, ctx: &Context, exit: &EngineExit) -> Option<Report> {
    if consent.kind != ConsentKind::Crash {
        return None;
    }
    let (kind, message) = classify(exit)?;
    let scrub = Scrubber::for_this_user();
    Some(Report {
        report_id: random_hex(),
        install_id: consent.install_id.clone(),
        created_at: rfc3339(now_secs()),
        launcher_version: env!("CARGO_PKG_VERSION").into(),
        engine_version: ctx.engine_version.clone(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        kind,
        exit_code: exit.exit_code,
        signal: exit.signal,
        message: capped(scrub.line(&message)),
        log_tail: exit.tail.iter().map(|l| scrub.line(l)).collect(),
        mods: ctx.mods.clone(),
        delete_key_sha256: None,
    })
}

/// A report of a launcher failure. Needs a launcher consent token.
pub fn launcher_report(consent: &GrantedConsent, ctx: &Context, message: &str) -> Option<Report> {
    if consent.kind != ConsentKind::Launcher {
        return None;
    }
    let scrub = Scrubber::for_this_user();
    Some(Report {
        report_id: random_hex(),
        install_id: consent.install_id.clone(),
        created_at: rfc3339(now_secs()),
        launcher_version: env!("CARGO_PKG_VERSION").into(),
        engine_version: ctx.engine_version.clone(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        kind: ReportKind::LauncherError,
        exit_code: None,
        signal: None,
        message: capped(scrub.line(message)),
        log_tail: Vec::new(),
        mods: ctx.mods.clone(),
        delete_key_sha256: None,
    })
}

/// `message` cut to [`MAX_MESSAGE_CHARS`] characters.
fn capped(message: String) -> String {
    match message.char_indices().nth(MAX_MESSAGE_CHARS) {
        Some((end, _)) => message[..end].to_owned(),
        None => message,
    }
}

/// The example shown in the consent dialog and Settings > Privacy: the real fields, made-up values.
pub fn example_report() -> Report {
    Report {
        report_id: "5f0c9a7e3b2d4c18a6e1f09b7d3c2a41".into(),
        install_id: "c41d2e9a0b7f4e6d8a3c5b1f2e9d7a60".into(),
        created_at: "2026-12-01T18:42:07Z".into(),
        launcher_version: env!("CARGO_PKG_VERSION").into(),
        engine_version: Some("0.1.0".into()),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        kind: ReportKind::EnginePanic,
        exit_code: Some(101),
        signal: None,
        message: "panicked at crates/avenue/src/app/city.rs:812:14: called `Option::unwrap()` on a `None` value".into(),
        log_tail: vec![
            "[mods] loaded giant_city 0.1.0 (native)".into(),
            "[region] loading region \"Timbuktu\" (16 cities)".into(),
            "avenue: AVENUE_GAMEDATA=~/Library/Application Support/Steam/steamapps/common/SimCity 4 Deluxe/...".into(),
            "thread 'main' panicked at crates/avenue/src/app/city.rs:812:14:".into(),
            "called `Option::unwrap()` on a `None` value".into(),
        ],
        mods: vec![ModRef { id: "giant_city".into(), version: "0.1.0".into() }],
        delete_key_sha256: Some("9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08".into()),
    }
}

/// Replaces the home folder with `~` and the user name with `<user>` (as a whole word, any case).
pub struct Scrubber {
    homes: Vec<String>,
    user: Option<String>,
}

impl Scrubber {
    pub fn new(home: Option<&str>, user: Option<&str>) -> Scrubber {
        let mut homes = Vec::new();
        if let Some(h) = home.map(|h| h.trim_end_matches(['/', '\\'])).filter(|h| h.len() > 1) {
            homes.push(h.to_owned());
            homes.push(h.replace('\\', "/"));
            homes.push(h.replace('/', "\\"));
        }
        homes.dedup();
        let user = user.map(str::trim).filter(|u| u.chars().count() >= 2).map(str::to_owned);
        Scrubber { homes, user }
    }

    pub fn for_this_user() -> Scrubber {
        let home = dirs::home_dir().map(|h| h.display().to_string());
        let user = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .ok()
            .or_else(|| dirs::home_dir().and_then(|h| h.file_name().map(|n| n.to_string_lossy().into_owned())));
        Scrubber::new(home.as_deref(), user.as_deref())
    }

    pub fn line(&self, text: &str) -> String {
        let mut out = text.to_owned();
        for h in &self.homes {
            out = out.replace(h.as_str(), "~");
        }
        if let Some(u) = &self.user {
            out = replace_word_ci(&out, u, "<user>");
        }
        out
    }
}

/// Replaces `word` (ASCII case-insensitive) where it is not part of a longer alphanumeric run.
fn replace_word_ci(text: &str, word: &str, with: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let w = word.to_ascii_lowercase();
    if w.is_empty() || lower.len() != text.len() {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while let Some(off) = lower[i..].find(&w) {
        let start = i + off;
        let end = start + w.len();
        let before = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
        let after = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        out.push_str(&text[i..start]);
        if before && after {
            out.push_str(with);
        } else {
            out.push_str(&text[start..end]);
        }
        i = end;
    }
    out.push_str(&text[i..]);
    out
}

// --- The local store (queue + sent list) --------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SentEntry {
    pub report_id: String,
    pub sent_at: String,
    pub kind: ReportKind,
    pub summary: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub queue: Vec<Report>,
    pub sent: Vec<SentEntry>,
    /// The delete secret of each install id this machine sent reports under (64 hex digits each). Only its
    /// SHA-256 goes out with a report.
    pub keys: std::collections::BTreeMap<String, String>,
}

pub fn store_path() -> Option<PathBuf> {
    crate::config::LauncherConfig::path().map(|p| p.with_file_name(STORE_FILE))
}

pub fn load_store(path: &Path) -> Store {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_store(path: &Path, store: &Store) -> Result<(), String> {
    let text = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
    crate::config::write_atomic(path, &text)
}

/// Adds a report to the unsent queue (at most [`MAX_QUEUE`], oldest dropped), with its install's delete key.
/// Needs a consent token of the report's kind, for the report's install id.
pub fn enqueue(path: &Path, consent: &GrantedConsent, mut report: Report) -> Result<(), String> {
    if report.kind.consent() != consent.kind || report.install_id != consent.install_id {
        return Err("a report needs the consent of its own kind".into());
    }
    let mut store = load_store(path);
    let secret =
        store.keys.entry(consent.install_id.clone()).or_insert_with(|| format!("{}{}", random_hex(), random_hex()));
    report.delete_key_sha256 = Some(crate::registry::sha256_hex(secret.as_bytes()));
    store.queue.push(report);
    let extra = store.queue.len().saturating_sub(MAX_QUEUE);
    store.queue.drain(..extra);
    save_store(path, &store)
}

/// Deletes every unsent report. The sent list stays (it is the player's record of what left the machine).
pub fn clear_queue(path: &Path) -> Result<(), String> {
    retain_queue(path, |_| false)
}

/// Keeps only the unsent reports `keep` accepts.
pub fn retain_queue(path: &Path, keep: impl Fn(&Report) -> bool) -> Result<(), String> {
    let mut store = load_store(path);
    let before = store.queue.len();
    store.queue.retain(|r| keep(r));
    if store.queue.len() == before {
        return Ok(());
    }
    save_store(path, &store)
}

// --- Sending ------------------------------------------------------------------------------------------------

/// Why a request did not go through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendError {
    /// Not answered, or busy (no connection, a timeout, 408, 429, 5xx): worth another try later.
    Retry(String),
    /// Refused for good (any other 4xx, such as 422 for a report the registry cannot take): never retried.
    Rejected(String),
}

/// Posts one report body. The consent token is part of the signature, so nothing can call it without one.
pub trait Transport {
    fn post(
        &self,
        consent: &GrantedConsent,
        url: &str,
        body: Vec<u8>,
    ) -> impl Future<Output = Result<(), SendError>> + Send;
    /// The "Delete my data" request: the install id and its delete secret, nothing else. Needs no consent (it
    /// sends no report); only [`delete_my_data`] calls it, on the player's click.
    fn delete(&self, url: &str, body: Vec<u8>) -> impl Future<Output = Result<(), String>> + Send;
}

/// The real one: reqwest, `https://` only in release builds. The client is built only inside `post`, after the
/// token.
pub struct HttpTransport;

fn report_client(https_only: bool, timeout: Duration) -> Result<reqwest::Client, String> {
    crate::registry::client_builder(https_only)
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(5).min(timeout))
        .build()
        .map_err(|e| e.to_string())
}

/// Posts `body` as JSON. A 2xx is a success; a 408, 429 or 5xx, or no answer, is worth another try; any other
/// 4xx is a refusal.
async fn post_json(client: &reqwest::Client, url: &str, body: Vec<u8>) -> Result<(), SendError> {
    let resp = client
        .post(url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| SendError::Retry(format!("{url}: {e}")))?;
    let status = resp.status();
    if status.is_success() {
        return Ok(());
    }
    let why = format!("{url}: {status}");
    let busy = matches!(status, reqwest::StatusCode::REQUEST_TIMEOUT | reqwest::StatusCode::TOO_MANY_REQUESTS);
    if status.is_client_error() && !busy { Err(SendError::Rejected(why)) } else { Err(SendError::Retry(why)) }
}

impl Transport for HttpTransport {
    fn post(
        &self,
        _consent: &GrantedConsent,
        url: &str,
        body: Vec<u8>,
    ) -> impl Future<Output = Result<(), SendError>> + Send {
        let url = url.to_owned();
        async move {
            let client = report_client(!ALLOW_PLAIN_HTTP, SEND_TIMEOUT).map_err(SendError::Retry)?;
            post_json(&client, &url, body).await
        }
    }

    fn delete(&self, url: &str, body: Vec<u8>) -> impl Future<Output = Result<(), String>> + Send {
        let url = url.to_owned();
        async move {
            let client = report_client(!ALLOW_PLAIN_HTTP, Duration::from_secs(15))?;
            post_json(&client, &url, body).await.map_err(|(SendError::Retry(e) | SendError::Rejected(e))| e)
        }
    }
}

/// Sends the queue, oldest first. Before every request `consent` is asked for a token of the next report's kind
/// (it reads the config file); a report whose kind has no consent now, or that was made under another install
/// id (an earlier consent that was revoked), is dropped, never sent. A report the registry refuses for good is
/// dropped too; a request worth another try ([`SendError::Retry`]) stops the run and keeps the rest for the next
/// start.
pub async fn flush<T: Transport>(
    transport: &T,
    base_url: &str,
    store_path: &Path,
    consent: impl Fn(ConsentKind) -> Option<GrantedConsent>,
) -> Vec<SentEntry> {
    let mut sent = Vec::new();
    let url = format!("{}{ENDPOINT}", base_url.trim_end_matches('/'));
    loop {
        let mut store = load_store(store_path);
        let Some(next) = store.queue.first().cloned() else { break };
        let token =
            consent(next.kind.consent()).filter(|t| t.install_id == next.install_id && t.kind == next.kind.consent());
        let Some(token) = token else {
            // No consent for this report now: it can never be sent, so it goes.
            store.queue.retain(|r| r.report_id != next.report_id);
            if save_store(store_path, &store).is_err() {
                break;
            }
            continue;
        };
        let report = next;
        let Ok(body) = serde_json::to_vec(&report) else { break };
        match transport.post(&token, &url, body).await {
            Ok(()) => {}
            Err(SendError::Retry(_)) => break,
            Err(SendError::Rejected(_)) => {
                // Sending it again can only be refused again: it goes, so the reports behind it can go out.
                let mut store = load_store(store_path);
                store.queue.retain(|r| r.report_id != report.report_id);
                if save_store(store_path, &store).is_err() {
                    break;
                }
                continue;
            }
        }
        // Re-read: a revoke may have cleared the queue meanwhile; never put reports back.
        let mut store = load_store(store_path);
        store.queue.retain(|r| r.report_id != report.report_id);
        let entry = SentEntry {
            report_id: report.report_id.clone(),
            sent_at: rfc3339(now_secs()),
            kind: report.kind,
            summary: report.summary(),
        };
        store.sent.push(entry.clone());
        let extra = store.sent.len().saturating_sub(MAX_SENT_LOG);
        store.sent.drain(..extra);
        if save_store(store_path, &store).is_err() {
            break;
        }
        sent.push(entry);
    }
    sent
}

// --- Deleting ---------------------------------------------------------------------------------------------------

/// What "Delete my data" did.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteOutcome {
    /// Install ids whose reports the registry deleted.
    pub deleted_remote: usize,
    /// Install ids the registry could not be asked about (kept, so the next try can still prove ownership).
    pub failed_remote: usize,
    pub error: Option<String>,
}

#[derive(Serialize)]
struct DeleteBody<'a> {
    install_id: &'a str,
    delete_secret: &'a str,
}

/// "Delete my data": asks the registry to delete every report of each install id this machine used (with its
/// secret), then deletes the local queue and history, and the keys the registry confirmed. A key whose request
/// failed is kept so a later try can still prove ownership. The caller then [`rotate`]s the install id.
pub async fn delete_my_data<T: Transport>(transport: &T, base_url: &str, store_path: &Path) -> DeleteOutcome {
    let url = format!("{}{DELETE_ENDPOINT}", base_url.trim_end_matches('/'));
    let mut out = DeleteOutcome::default();
    // The local copies go first, so a flush running now finds nothing more to send.
    let keys = load_store(store_path).keys;
    if let Err(e) = save_store(store_path, &Store { queue: Vec::new(), sent: Vec::new(), keys: keys.clone() }) {
        out.error = Some(e);
    }
    let mut deleted = Vec::new();
    for (install_id, secret) in keys {
        let body =
            serde_json::to_vec(&DeleteBody { install_id: &install_id, delete_secret: &secret }).unwrap_or_default();
        match transport.delete(&url, body).await {
            Ok(()) => {
                out.deleted_remote += 1;
                deleted.push(install_id);
            }
            Err(e) => {
                out.failed_remote += 1;
                out.error = Some(e);
            }
        }
    }
    let mut store = load_store(store_path);
    store.keys.retain(|id, _| !deleted.contains(id));
    if let Err(e) = save_store(store_path, &store) {
        out.error.get_or_insert(e);
    }
    out
}

// --- Small helpers ------------------------------------------------------------------------------------------

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// `YYYY-MM-DDTHH:MM:SSZ` (Howard Hinnant's days-to-civil).
pub fn rfc3339(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// 128 random bits as 32 hex digits, from the OS (`getrandom`, through uuid v4).
fn random_hex() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::LauncherConfig;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Answers each post with the next of `answers` (the last one repeats) and each delete with `ok`; records
    /// every post's `(url, body)` and every delete's body.
    struct Fake {
        calls: AtomicUsize,
        ok: bool,
        answers: Vec<Result<(), SendError>>,
        posts: std::sync::Mutex<Vec<(String, String)>>,
        bodies: std::sync::Mutex<Vec<String>>,
    }

    impl Fake {
        fn new(ok: bool) -> Fake {
            let answer = if ok { Ok(()) } else { Err(SendError::Retry("offline".into())) };
            Fake::answering(ok, vec![answer])
        }
        fn answering(ok: bool, answers: Vec<Result<(), SendError>>) -> Fake {
            Fake { calls: AtomicUsize::new(0), ok, answers, posts: Default::default(), bodies: Default::default() }
        }
        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl Transport for Fake {
        fn post(
            &self,
            _c: &GrantedConsent,
            url: &str,
            body: Vec<u8>,
        ) -> impl Future<Output = Result<(), SendError>> + Send {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let mut posts = self.posts.lock().unwrap();
            let answer = self.answers[posts.len().min(self.answers.len() - 1)].clone();
            posts.push((url.to_owned(), String::from_utf8(body).unwrap()));
            async move { answer }
        }
        fn delete(&self, _url: &str, body: Vec<u8>) -> impl Future<Output = Result<(), String>> + Send {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.bodies.lock().unwrap().push(String::from_utf8(body).unwrap());
            let ok = self.ok;
            async move { if ok { Ok(()) } else { Err("offline".into()) } }
        }
    }

    /// One request a [`registry_server`] received.
    struct Seen {
        request_line: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl Seen {
        fn header(&self, name: &str) -> Option<&str> {
            self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
        }
    }

    /// A loopback HTTP server that answers the `n`-th request with `statuses[n]` (then stops listening) and
    /// records each request.
    fn registry_server(statuses: Vec<u16>) -> (String, std::sync::Arc<std::sync::Mutex<Vec<Seen>>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for (stream, status) in listener.incoming().zip(statuses) {
                let Ok(mut stream) = stream else { return };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                let (mut headers, mut len) = (Vec::new(), 0);
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let Some((k, v)) = line.trim_end().split_once(':') else { break };
                    let (k, v) = (k.trim().to_ascii_lowercase(), v.trim().to_owned());
                    if k == "content-length" {
                        len = v.parse().unwrap();
                    }
                    headers.push((k, v));
                }
                let mut body = vec![0; len];
                reader.read_exact(&mut body).unwrap();
                log.lock().unwrap().push(Seen { request_line: request_line.trim_end().to_owned(), headers, body });
                let _ = write!(stream, "HTTP/1.1 {status} Answer\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        (base, seen)
    }

    fn token(kind: ConsentKind, install_id: &str) -> GrantedConsent {
        GrantedConsent { kind, install_id: install_id.to_owned() }
    }

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("avenue-er-{name}-{}", random_hex()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn block<F: Future>(f: F) -> F::Output {
        tauri::async_runtime::block_on(f)
    }

    fn report_for(install_id: &str) -> Report {
        Report { install_id: install_id.into(), report_id: random_hex(), delete_key_sha256: None, ..example_report() }
    }

    fn launcher_report_for(install_id: &str) -> Report {
        Report { kind: ReportKind::LauncherError, ..report_for(install_id) }
    }

    fn crash_grant() -> ConsentRecord {
        grant(ConsentKind::Crash, NOTICE_VERSION, None).unwrap()
    }

    fn save_consent(cfg_path: &Path, kind: ConsentKind, rec: Option<ConsentRecord>) {
        let mut cfg = LauncherConfig::load_from(cfg_path);
        *kind.slot(&mut cfg) = rec;
        cfg.save_to(cfg_path).unwrap();
    }

    /// Writes a config with `rec` as the crash reports consent, and a queue of two crash reports made under
    /// `rec`'s install id (or a made-up one).
    fn setup(dir: &Path, rec: Option<ConsentRecord>) -> (PathBuf, PathBuf) {
        let cfg_path = dir.join(crate::config::CONFIG_FILE);
        let store = dir.join(STORE_FILE);
        let id = rec.as_ref().map(|r| r.install_id.clone()).filter(|i| !i.is_empty()).unwrap_or_else(random_hex);
        let mut cfg = LauncherConfig::default();
        cfg.crash_reports = rec;
        cfg.save_to(&cfg_path).unwrap();
        save_store(&store, &Store { queue: vec![report_for(&id), report_for(&id)], ..Store::default() }).unwrap();
        (cfg_path, store)
    }

    #[test]
    fn no_request_without_consent() {
        let dir = tmp("none");
        for rec in [
            None,
            Some(deny()),
            Some(ConsentRecord { consent: "Granted".into(), ..crash_grant() }),
            Some(ConsentRecord { consent: "grant".into(), ..crash_grant() }),
            Some(ConsentRecord { notice_version: NOTICE_VERSION + 1, ..crash_grant() }),
            Some(ConsentRecord { notice_version: 1, ..crash_grant() }),
            Some(ConsentRecord { notice_version: 0, ..crash_grant() }),
            Some(ConsentRecord { answered_at: String::new(), ..crash_grant() }),
            Some(ConsentRecord { install_id: String::new(), ..crash_grant() }),
            Some(ConsentRecord::default()),
        ] {
            let (cfg_path, store) = setup(&dir, rec.clone());
            assert!(granted_now(&cfg_path, ConsentKind::Crash).is_none(), "{rec:?}");
            let fake = Fake::new(true);
            let sent = block(flush(&fake, "http://r.example", &store, |k| granted_now(&cfg_path, k)));
            assert_eq!(fake.calls(), 0, "{rec:?}");
            assert!(sent.is_empty());
            assert!(load_store(&store).queue.is_empty(), "reports with no consent are dropped, never kept for later");
        }
        // No config file, a broken one: no token.
        let cfg_path = dir.join("missing.toml");
        assert!(granted_now(&cfg_path, ConsentKind::Crash).is_none());
        std::fs::write(&cfg_path, "crashReports = [").unwrap();
        assert!(granted_now(&cfg_path, ConsentKind::Crash).is_none());
        // The pre-split table, even a complete grant of the current notice, is not consent.
        let old = toml::to_string(&crash_grant()).unwrap();
        std::fs::write(&cfg_path, format!("version = 3\n[errorReports]\n{old}")).unwrap();
        assert!(ConsentKind::ALL.iter().all(|&k| granted_now(&cfg_path, k).is_none()));
    }

    #[test]
    fn one_kind_never_lets_the_other_out() {
        let dir = tmp("split");
        let (cfg_path, store) = setup(&dir, None);
        let launcher = grant(ConsentKind::Launcher, NOTICE_VERSION, None).unwrap();
        save_consent(&cfg_path, ConsentKind::Launcher, Some(launcher.clone()));
        // A launcher grant: no crash token, and a launcher token cannot build or queue a crash report.
        assert!(granted_now(&cfg_path, ConsentKind::Crash).is_none());
        let token = granted_now(&cfg_path, ConsentKind::Launcher).unwrap();
        let exit = EngineExit { signal: Some(11), ..EngineExit::default() };
        assert!(engine_report(&token, &Context::default(), &exit).is_none());
        assert!(enqueue(&store, &token, report_for(&launcher.install_id)).is_err());
        // Queued crash reports (from the setup) are dropped, the launcher one goes out.
        enqueue(&store, &token, launcher_report_for(&launcher.install_id)).unwrap();
        let fake = Fake::new(true);
        let sent = block(flush(&fake, "http://r.example", &store, |k| granted_now(&cfg_path, k)));
        assert_eq!((fake.calls(), sent.len()), (1, 1));
        assert_eq!(sent[0].kind, ReportKind::LauncherError);
        assert!(load_store(&store).queue.is_empty());
        // And the other way round.
        save_consent(&cfg_path, ConsentKind::Launcher, Some(deny()));
        let crash = grant(ConsentKind::Crash, NOTICE_VERSION, None).unwrap();
        save_consent(&cfg_path, ConsentKind::Crash, Some(crash.clone()));
        let token = granted_now(&cfg_path, ConsentKind::Crash).unwrap();
        assert!(launcher_report(&token, &Context::default(), "boom").is_none());
        assert!(enqueue(&store, &token, launcher_report_for(&crash.install_id)).is_err());
    }

    #[test]
    fn a_second_grant_shares_the_install_id() {
        let a = crash_grant();
        let b = grant(ConsentKind::Launcher, NOTICE_VERSION, Some(&a)).unwrap();
        assert_eq!(a.install_id, b.install_id);
        let c = grant(ConsentKind::Launcher, NOTICE_VERSION, Some(&deny())).unwrap();
        assert_ne!(c.install_id, a.install_id);
    }

    #[test]
    fn sends_only_with_a_fresh_grant_and_stops_on_revoke() {
        let dir = tmp("grant");
        let rec = crash_grant();
        let (cfg_path, store) = setup(&dir, Some(rec.clone()));
        assert!(granted_now(&cfg_path, ConsentKind::Crash).is_some());
        let fake = Fake::new(true);
        let sent = block(flush(&fake, "http://r.example", &store, |k| granted_now(&cfg_path, k)));
        assert_eq!((fake.calls(), sent.len()), (2, 2));
        assert!(load_store(&store).queue.is_empty());
        assert_eq!(load_store(&store).sent.len(), 2);

        // Two more reports, then the player revokes: the queue is gone and nothing more is sent.
        let token = granted_now(&cfg_path, ConsentKind::Crash).unwrap();
        enqueue(&store, &token, report_for(&rec.install_id)).unwrap();
        enqueue(&store, &token, report_for(&rec.install_id)).unwrap();
        let denied = revoke(&store, ConsentKind::Crash).unwrap();
        save_consent(&cfg_path, ConsentKind::Crash, Some(denied));
        assert!(load_store(&store).queue.is_empty());
        let fake = Fake::new(true);
        block(flush(&fake, "http://r.example", &store, |k| granted_now(&cfg_path, k)));
        assert_eq!(fake.calls(), 0);
    }

    #[test]
    fn revoking_one_kind_keeps_the_other_kinds_queue() {
        let dir = tmp("revoke-one");
        let rec = crash_grant();
        let (cfg_path, store) = setup(&dir, Some(rec.clone()));
        save_consent(
            &cfg_path,
            ConsentKind::Launcher,
            Some(grant(ConsentKind::Launcher, NOTICE_VERSION, Some(&rec)).unwrap()),
        );
        let token = granted_now(&cfg_path, ConsentKind::Launcher).unwrap();
        enqueue(&store, &token, launcher_report_for(&rec.install_id)).unwrap();
        revoke(&store, ConsentKind::Launcher).unwrap();
        let queue = load_store(&store).queue;
        assert_eq!(queue.len(), 2);
        assert!(queue.iter().all(|r| r.kind.consent() == ConsentKind::Crash));
    }

    #[test]
    fn a_revoke_during_a_flush_stops_it() {
        let dir = tmp("mid");
        let (cfg_path, store) = setup(&dir, Some(crash_grant()));
        let fake = Fake::new(true);
        // The consent check revokes after the first report went out.
        let asked = AtomicUsize::new(0);
        let sent = block(flush(&fake, "http://r.example", &store, |k| {
            if asked.fetch_add(1, Ordering::SeqCst) == 1 {
                save_consent(&cfg_path, ConsentKind::Crash, Some(revoke(&store, ConsentKind::Crash).unwrap()));
            }
            granted_now(&cfg_path, k)
        }));
        assert_eq!((fake.calls(), sent.len()), (1, 1));
        assert!(load_store(&store).queue.is_empty());
    }

    #[test]
    fn reports_from_an_earlier_consent_are_never_sent() {
        let dir = tmp("old");
        // The queue holds reports of an install id that is not the current grant's.
        let (cfg_path, store) = setup(&dir, Some(crash_grant()));
        save_consent(&cfg_path, ConsentKind::Crash, Some(crash_grant()));
        let fake = Fake::new(true);
        block(flush(&fake, "http://r.example", &store, |k| granted_now(&cfg_path, k)));
        assert_eq!(fake.calls(), 0);
        assert!(load_store(&store).queue.is_empty());
    }

    #[test]
    fn a_failed_send_keeps_the_queue() {
        let dir = tmp("fail");
        let (cfg_path, store) = setup(&dir, Some(crash_grant()));
        let fake = Fake::new(false);
        let sent = block(flush(&fake, "http://r.example", &store, |k| granted_now(&cfg_path, k)));
        assert_eq!((fake.calls(), sent.len(), load_store(&store).queue.len()), (1, 0, 2));
    }

    #[test]
    fn the_queue_keeps_the_newest_twenty_and_each_report_has_the_delete_key_hash() {
        let dir = tmp("cap");
        let rec = crash_grant();
        let (cfg_path, store) = setup(&dir, Some(rec.clone()));
        let token = granted_now(&cfg_path, ConsentKind::Crash).unwrap();
        for _ in 0..30 {
            enqueue(&store, &token, report_for(&rec.install_id)).unwrap();
        }
        let s = load_store(&store);
        assert_eq!(s.queue.len(), MAX_QUEUE);
        let secret = &s.keys[&rec.install_id];
        assert_eq!(secret.len(), 64);
        let hash = crate::registry::sha256_hex(secret.as_bytes());
        assert!(
            s.queue.iter().rev().take(MAX_QUEUE - 2).all(|r| r.delete_key_sha256.as_deref() == Some(hash.as_str()))
        );
        // The wire body carries the hash, never the secret.
        let body = serde_json::to_string(s.queue.last().unwrap()).unwrap();
        assert!(body.contains(&hash) && !body.contains(secret.as_str()));
    }

    #[test]
    fn delete_my_data_sends_the_secret_and_clears_everything_it_could() {
        let dir = tmp("delete");
        let rec = crash_grant();
        let (cfg_path, store) = setup(&dir, Some(rec.clone()));
        let token = granted_now(&cfg_path, ConsentKind::Crash).unwrap();
        enqueue(&store, &token, report_for(&rec.install_id)).unwrap();
        let secret = load_store(&store).keys[&rec.install_id].clone();
        // Offline: the queue and history go, the key stays for a later try.
        let fake = Fake::new(false);
        let out = block(delete_my_data(&fake, "http://r.example", &store));
        assert_eq!((out.deleted_remote, out.failed_remote), (0, 1));
        let s = load_store(&store);
        assert!(s.queue.is_empty() && s.sent.is_empty());
        assert_eq!(s.keys.len(), 1);
        // Online: the request has the id and the secret, and everything is gone.
        let fake = Fake::new(true);
        let out = block(delete_my_data(&fake, "http://r.example", &store));
        assert_eq!((out.deleted_remote, out.failed_remote), (1, 0));
        let body = &fake.bodies.lock().unwrap()[0];
        assert!(body.contains(&rec.install_id) && body.contains(&secret));
        assert!(load_store(&store).keys.is_empty());
        // Rotating keeps a grant a grant under a new id, and never makes one.
        let new = new_install_id();
        let rotated = rotate(&rec, &new);
        assert_eq!((rotated.install_id.as_str(), state_of(Some(&rotated))), (new.as_str(), ConsentState::Granted));
        assert_eq!(rotate(&deny(), &new), deny());
        assert_eq!(rotate(&ConsentRecord::default(), &new), ConsentRecord::default());
    }

    #[test]
    fn defaults_and_migrations_have_no_consent() {
        let d = LauncherConfig::default();
        assert_eq!((d.crash_reports.as_ref(), d.launcher_reports.as_ref()), (None, None));
        assert_eq!(state_of(d.crash_reports.as_ref()), ConsentState::Unanswered);
        let dir = tmp("migrate");
        // A hand-edited JSON file that claims a grant: the migration drops it.
        let json = r#"{"version":1,"activeProfile":"enhanced","display":{"width":1920,"height":1080},
            "errorReports":{"consent":"granted","answeredAt":"2026-01-01T00:00:00Z","noticeVersion":2,
            "installId":"0123456789abcdef0123456789abcdef"},
            "crashReports":{"consent":"granted","answeredAt":"2026-01-01T00:00:00Z","noticeVersion":2,
            "installId":"0123456789abcdef0123456789abcdef"}}"#;
        std::fs::write(dir.join(crate::config::LEGACY_CONFIG_FILE), json).unwrap();
        let path = dir.join(crate::config::CONFIG_FILE);
        let cfg = LauncherConfig::load_from(&path);
        assert_eq!((cfg.crash_reports, cfg.launcher_reports), (None, None));
        assert!(ConsentKind::ALL.iter().all(|&k| granted_now(&path, k).is_none()));
        assert!(!std::fs::read_to_string(&path).unwrap().contains("granted"));
        let cfg = LauncherConfig::from_toml("version = 3\n").unwrap();
        assert_eq!((cfg.crash_reports, cfg.launcher_reports), (None, None));
    }

    #[test]
    fn a_grant_is_complete_and_new_each_time() {
        let a = crash_grant();
        let b = crash_grant();
        assert_eq!(state_of(Some(&a)), ConsentState::Granted);
        assert_ne!(a.install_id, b.install_id);
        assert!(grant(ConsentKind::Crash, NOTICE_VERSION + 1, None).is_err());
        assert!(grant(ConsentKind::Launcher, 1, None).is_err());
        assert_eq!(state_of(Some(&deny())), ConsentState::Denied);
        assert!(deny().install_id.is_empty());
    }

    /// Behaviour: the real transport posts the body as `application/json` to the URL it is given; a 2xx is a
    /// success, a 408, 429 or 5xx is worth another try, and any other 4xx (422: a report the registry cannot
    /// take, 413: too large) is a refusal.
    /// Why: a refusal retried forever stays first in the queue and blocks every report behind it.
    #[test]
    fn the_real_transport_posts_json_and_tells_a_refusal_from_a_retry() {
        let statuses = vec![201, 422, 413, 400, 429, 503, 408];
        let (base, seen) = registry_server(statuses.clone());
        let url = format!("{base}{ENDPOINT}");
        let t = token(ConsentKind::Crash, "c41d2e9a0b7f4e6d8a3c5b1f2e9d7a60");
        let answers: Vec<_> = (0..statuses.len())
            .map(|i| block(HttpTransport.post(&t, &url, format!("{{\"n\":{i}}}").into_bytes())))
            .collect();
        assert_eq!(answers[0], Ok(()));
        for a in &answers[1..4] {
            assert!(matches!(a, Err(SendError::Rejected(_))), "{a:?}");
        }
        for a in &answers[4..] {
            assert!(matches!(a, Err(SendError::Retry(_))), "{a:?}");
        }
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), statuses.len());
        for (i, s) in seen.iter().enumerate() {
            assert_eq!(s.request_line, "POST /api/v1/error-reports HTTP/1.1");
            assert_eq!(s.header("content-type"), Some("application/json"));
            assert_eq!(s.body, format!("{{\"n\":{i}}}").into_bytes());
        }
    }

    /// Behaviour: the client of a release build (`https_only`) refuses a plain `http://` registry before it
    /// connects; debug and test builds may use a local plain-HTTP registry.
    /// Why: a report carries the engine's output; it never crosses the network in clear text.
    #[test]
    fn the_release_transport_refuses_plain_http_before_connecting() {
        assert!(ALLOW_PLAIN_HTTP, "test builds talk to loopback registries");
        let (base, seen) = registry_server(vec![201]);
        let client = report_client(true, SEND_TIMEOUT).unwrap();
        let err = block(post_json(&client, &format!("{base}{ENDPOINT}"), b"{}".to_vec())).unwrap_err();
        assert!(matches!(err, SendError::Retry(_)), "{err:?}");
        assert!(seen.lock().unwrap().is_empty(), "nothing reached the server");
    }

    /// Behaviour: a flush through the real transport drops a report the registry refuses (422) and goes on with
    /// the next one, which is sent and listed.
    /// Why: before, any failure stopped the flush, so one report the registry could never take blocked the queue
    /// on every start.
    #[test]
    fn a_flush_drops_a_refused_report_and_sends_the_next() {
        let dir = tmp("loopback");
        let (cfg_path, store) = setup(&dir, Some(crash_grant()));
        let queued = load_store(&store).queue;
        let (base, seen) = registry_server(vec![422, 201]);
        let sent = block(flush(&HttpTransport, &base, &store, |k| granted_now(&cfg_path, k)));
        assert_eq!(sent.iter().map(|e| e.report_id.as_str()).collect::<Vec<_>>(), [queued[1].report_id.as_str()]);
        let after = load_store(&store);
        assert!(after.queue.is_empty(), "the refused report is not kept");
        assert_eq!(after.sent.len(), 1, "only the accepted report is listed as sent");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        let bodies: Vec<Report> = seen.iter().map(|s| serde_json::from_slice(&s.body).unwrap()).collect();
        assert_eq!(bodies, queued);
    }

    /// Behaviour: with the scripted [`Fake`], a refused report is dropped and the queue empties; a report that is
    /// worth another try stops the flush and stays, with the rest.
    #[test]
    fn a_refusal_never_sticks_in_the_queue_but_a_retry_keeps_it() {
        let dir = tmp("refused");
        let (cfg_path, store) = setup(&dir, Some(crash_grant()));
        let fake = Fake::answering(true, vec![Err(SendError::Rejected("422".into())), Ok(())]);
        let sent = block(flush(&fake, "http://r.example", &store, |k| granted_now(&cfg_path, k)));
        assert_eq!((fake.calls(), sent.len(), load_store(&store).queue.len()), (2, 1, 0));
        let (cfg_path, store) = setup(&dir, Some(crash_grant()));
        let fake = Fake::answering(true, vec![Err(SendError::Retry("503".into()))]);
        let sent = block(flush(&fake, "http://r.example", &store, |k| granted_now(&cfg_path, k)));
        assert_eq!((fake.calls(), sent.len(), load_store(&store).queue.len()), (1, 0, 2));
    }

    /// Behaviour: a flush posts each report to `<registry>/api/v1/error-reports` as its own JSON, which carries
    /// the delete key's hash but never the delete secret, nor the home folder.
    #[test]
    fn flush_posts_each_report_to_the_error_reports_endpoint() {
        let dir = tmp("wire");
        let rec = crash_grant();
        let (cfg_path, store) = setup(&dir, Some(rec.clone()));
        let t = granted_now(&cfg_path, ConsentKind::Crash).unwrap();
        enqueue(&store, &t, report_for(&rec.install_id)).unwrap();
        let secret = load_store(&store).keys[&rec.install_id].clone();
        let home = dirs::home_dir().unwrap().display().to_string();
        let fake = Fake::new(true);
        block(flush(&fake, "https://registry.example/", &store, |k| granted_now(&cfg_path, k)));
        let posts = fake.posts.lock().unwrap();
        assert_eq!(posts.len(), 3);
        for (url, body) in posts.iter() {
            assert_eq!(url, "https://registry.example/api/v1/error-reports");
            let value: serde_json::Value = serde_json::from_str(body).unwrap();
            assert_eq!(value.get("delete_secret"), None);
            assert!(!body.contains(&secret), "{body}");
            assert!(!body.contains(&home), "{body}");
        }
        let last: serde_json::Value = serde_json::from_str(&posts[2].1).unwrap();
        assert_eq!(last["delete_key_sha256"], crate::registry::sha256_hex(secret.as_bytes()));
    }

    /// Behaviour: an engine report is exactly these fields, with the home folder shown as `~` and the user name as
    /// `<user>` in the panic message and in every output line.
    /// Why: the report leaves the machine; a path or a name left in it identifies the player.
    #[test]
    fn an_engine_report_carries_exactly_the_scrubbed_fields() {
        let home = dirs::home_dir().unwrap().display().to_string();
        let user = Scrubber::for_this_user().user.expect("a user name to scrub");
        let consent = token(ConsentKind::Crash, "c41d2e9a0b7f4e6d8a3c5b1f2e9d7a60");
        let ctx = Context {
            engine_version: Some("0.2.0".into()),
            mods: vec![ModRef { id: "giant_city".into(), version: "0.1.0".into() }],
        };
        let exit = EngineExit {
            exit_code: Some(101),
            signal: None,
            stopped_by_user: false,
            panic: Some(format!("panicked at {home}/avenue/src/city.rs:3:9: no save for {user}")),
            tail: vec![format!("loading {home}/Documents/SimCity 4/Regions/{user}.sc4"), "plain line".into()],
        };
        let report = engine_report(&consent, &ctx, &exit).unwrap();
        assert!(report.report_id.len() == 32 && report.report_id.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(report.created_at.len(), "2026-12-01T18:42:07Z".len());
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            serde_json::json!({
                "report_id": report.report_id,
                "install_id": "c41d2e9a0b7f4e6d8a3c5b1f2e9d7a60",
                "created_at": report.created_at,
                "launcher_version": env!("CARGO_PKG_VERSION"),
                "engine_version": "0.2.0",
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "kind": "engine_panic",
                "exit_code": 101,
                "signal": null,
                "message": "panicked at ~/avenue/src/city.rs:3:9: no save for <user>",
                "log_tail": ["loading ~/Documents/SimCity 4/Regions/<user>.sc4", "plain line"],
                "mods": [{ "id": "giant_city", "version": "0.1.0" }],
            })
        );
    }

    /// Behaviour: a launcher report scrubs its message the same way and carries no engine output.
    #[test]
    fn a_launcher_report_carries_exactly_the_scrubbed_fields() {
        let home = dirs::home_dir().unwrap().display().to_string();
        let user = Scrubber::for_this_user().user.expect("a user name to scrub");
        let consent = token(ConsentKind::Launcher, "c41d2e9a0b7f4e6d8a3c5b1f2e9d7a60");
        let message = format!("could not read {home}/Library/avenue.toml for {user}");
        let report = launcher_report(&consent, &Context::default(), &message).unwrap();
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            serde_json::json!({
                "report_id": report.report_id,
                "install_id": "c41d2e9a0b7f4e6d8a3c5b1f2e9d7a60",
                "created_at": report.created_at,
                "launcher_version": env!("CARGO_PKG_VERSION"),
                "engine_version": null,
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "kind": "launcher_error",
                "exit_code": null,
                "signal": null,
                "message": "could not read ~/Library/avenue.toml for <user>",
                "log_tail": [],
                "mods": [],
            })
        );
    }

    /// Behaviour: a message is cut to [`MAX_MESSAGE_CHARS`] characters (the website's `ErrorReportIn.message`
    /// limit, counted in characters), after scrubbing; one of exactly that length is kept whole.
    /// Why: the website answers 422 to a longer message, so the report could never be sent.
    #[test]
    fn a_message_longer_than_the_website_limit_is_cut_to_it() {
        assert_eq!(MAX_MESSAGE_CHARS, 4000);
        let crash = token(ConsentKind::Crash, "c41d2e9a0b7f4e6d8a3c5b1f2e9d7a60");
        let launcher = token(ConsentKind::Launcher, "c41d2e9a0b7f4e6d8a3c5b1f2e9d7a60");
        let long = "é".repeat(MAX_MESSAGE_CHARS + 500);
        let exit = EngineExit { panic: Some(long.clone()), ..EngineExit::default() };
        let engine = engine_report(&crash, &Context::default(), &exit).unwrap();
        assert_eq!(engine.message, "é".repeat(MAX_MESSAGE_CHARS));
        let own = launcher_report(&launcher, &Context::default(), &long).unwrap();
        assert_eq!(own.message, "é".repeat(MAX_MESSAGE_CHARS));
        let exact = "x".repeat(MAX_MESSAGE_CHARS);
        assert_eq!(launcher_report(&launcher, &Context::default(), &exact).unwrap().message, exact);
    }

    /// Behaviour: a report and a delete request serialize to exactly the fields the website's `ErrorReportIn`
    /// and `DeleteIn` accept (`website_contract.json`, made by the website), with every required one present.
    /// Why: both refuse unknown fields; a renamed field makes every report fail with 422.
    #[test]
    fn the_wire_bodies_have_exactly_the_fields_the_website_accepts() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/website_contract.json")).unwrap();
        let names = |v: &serde_json::Value| -> std::collections::BTreeSet<String> {
            v.as_array().unwrap().iter().map(|n| n.as_str().unwrap().to_owned()).collect()
        };
        let keys = |v: serde_json::Value| -> std::collections::BTreeSet<String> {
            v.as_object().unwrap().keys().cloned().collect()
        };
        let full = keys(serde_json::to_value(example_report()).unwrap());
        assert_eq!(full, names(&fixture["error_report_in"]["fields"]));
        let bare = keys(serde_json::to_value(Report { delete_key_sha256: None, ..example_report() }).unwrap());
        assert!(names(&fixture["error_report_in"]["required"]).is_subset(&bare));
        let delete = keys(serde_json::to_value(DeleteBody { install_id: "a", delete_secret: "b" }).unwrap());
        assert_eq!(delete, names(&fixture["delete_in"]["fields"]));
        assert_eq!(delete, names(&fixture["delete_in"]["required"]));
    }

    #[test]
    fn classify_skips_stops_and_clean_exits() {
        let e = |code, signal, stopped, panic: Option<&str>| EngineExit {
            exit_code: code,
            signal,
            stopped_by_user: stopped,
            panic: panic.map(str::to_owned),
            tail: vec![],
        };
        assert_eq!(classify(&e(Some(0), None, false, None)), None);
        assert_eq!(classify(&e(None, Some(9), true, None)), None);
        assert_eq!(classify(&e(None, Some(15), false, None)), None);
        assert_eq!(classify(&e(Some(1), None, true, Some("panicked at x"))), None);
        assert_eq!(classify(&e(Some(3), None, false, None)).unwrap().0, ReportKind::EngineCrash);
        assert_eq!(classify(&e(None, Some(11), false, None)).unwrap().1, "terminated by signal 11 (SIGSEGV)");
        assert_eq!(classify(&e(Some(3), None, false, None)).unwrap().1, "exited with code 3");
        assert_eq!(
            classify(&e(Some(0xC000_0005_u32 as i32), None, false, None)).unwrap().1,
            "exited with code 0xC0000005 (access violation)"
        );
        assert_eq!(
            classify(&e(Some(0), None, false, Some("panicked at a.rs:1:1: boom"))).unwrap().0,
            ReportKind::EnginePanic
        );
    }

    #[test]
    fn windows_exit_codes_are_named() {
        assert_eq!(describe_exit_code(0xC000_00FD_u32 as i32), "code 0xC00000FD (stack overflow)");
        assert_eq!(describe_exit_code(-1073741819), "code 0xC0000005 (access violation)");
        assert_eq!(describe_exit_code(0xC123_4567_u32 as i32), "code 0xC1234567");
        assert_eq!(describe_exit_code(101), "code 101");
        assert_eq!(describe_exit_code(-1), "code 0xFFFFFFFF");
    }

    #[test]
    fn output_watch_finds_the_panic_and_keeps_the_tail() {
        let mut w = OutputWatch::default();
        for i in 0..250 {
            w.push(&format!("line {i}"));
        }
        w.push("thread 'main' panicked at crates/a/src/b.rs:3:9:");
        w.push("index out of bounds");
        w.push("note: run with `RUST_BACKTRACE=1`");
        let (panic, tail) = w.finish();
        assert_eq!(panic.as_deref(), Some("panicked at crates/a/src/b.rs:3:9: index out of bounds"));
        assert_eq!(tail.len(), LOG_TAIL);
        assert_eq!(tail.last().map(String::as_str), Some("note: run with `RUST_BACKTRACE=1`"));
    }

    #[test]
    fn scrubber_hides_home_and_user() {
        let s = Scrubber::new(Some("/Users/maria"), Some("maria"));
        assert_eq!(s.line("open /Users/maria/Documents/x.sc4"), "open ~/Documents/x.sc4");
        assert_eq!(s.line("user Maria, mariachi, maria."), "user <user>, mariachi, <user>.");
        let w = Scrubber::new(Some(r"C:\Users\Jo Ann"), Some("Jo Ann"));
        assert_eq!(w.line(r"C:\Users\Jo Ann\AppData\x and C:/Users/Jo Ann/y"), r"~\AppData\x and ~/y");
    }

    #[test]
    fn rfc3339_dates() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(1_796_150_527), "2026-12-01T18:42:07Z");
    }
}
