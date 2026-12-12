//! Updates of the engine and of the launcher (Settings > Updates).
//!
//! **The engine** comes from a manifest on the Avenue site (`AVENUE_ENGINE_MANIFEST_URL`, fixed at build time),
//! format 1:
//!
//! ```json
//! { "format": 1, "version": "0.2.0", "notes": "…", "pub_date": "2026-12-01T00:00:00Z",
//!   "platforms": { "macos-aarch64": { "url": "https://…/avenue-0.2.0-macos-aarch64.zip",
//!                                     "sha256": "<64 hex>", "size": 12345678, "signature": "<128 hex>" } } }
//! ```
//!
//! `signature` is the ed25519 signature of [`signed_message`] (version, target and SHA-256 of the zip) by the
//! Avenue release key; its public half is compiled in (`AVENUE_ENGINE_PUBKEY`, 64 hex digits). An update is
//! offered only when that signature checks, and installed only when the downloaded bytes have that SHA-256 (and
//! the signature checks again). Since the version is signed, an old signed release cannot be passed off as a
//! newer one. The zip holds the engine binary (`avenue`, `.exe` on Windows) at its root.
//!
//! A manifest may also carry what a release changes for the player, all optional:
//!
//! ```json
//! { "mod_api_line": "2.0", "min_launcher_version": "0.3.0",
//!   "breaking_changes": ["New save format"], "required_capabilities": ["shaders"] }
//! ```
//!
//! When any of them is present the signature covers them too ([`signed_message_for`]): removing a breaking change
//! or adding a fake one makes the signature fail, so the gate cannot be bypassed with a valid release. A release
//! with a breaking change, another mod API line or new capabilities is never installed on its own
//! ([`engine_gate`]); one that needs a newer launcher is not installed at all until the launcher is updated.
//!
//! Installing extracts into a folder of its own, `<data>/dev.avenue4.launcher/Engine/.staging-<version>-<random>`, renames that to
//! `Engine/<version>`, writes the version a failed start falls back to in `Engine/previous` (the version it
//! replaces, or, when that one never started, the last one that did), then rewrites `Engine/current` (one line: the
//! version) with a rename, so the active version switches at once and a failed install leaves the previous one
//! active. A newer version only: an older signed release is never installed over a newer one, nor over the newest
//! installed one when `Engine/current` cannot be read.
//! `launch::binary_candidates` starts `Engine/<current>/avenue` before the repository builds.
//!
//! The new version is unproven until it starts once: `Engine/unverified` names it until a launch survives
//! [`BOOT_GRACE`] (or exits cleanly). A launch of it that fails within that time rolls `Engine/current` back to
//! `Engine/previous` ([`record_engine_boot_failure`]); the player can also roll back by hand
//! ([`rollback_engine`]). Pruning keeps exactly the active and the previous version.
//!
//! **The launcher** updates itself with `tauri-plugin-updater` (minisign-signed bundles checked with
//! [`RELEASE_UPDATER_PUBKEY`], or a build's own `AVENUE_UPDATER_PUBKEY`; the endpoint from
//! `AVENUE_LAUNCHER_UPDATE_URL`).
//!
//! A build without an engine key or an update URL has no updates of that side ("not set up in this build"):
//! nothing unsigned is ever run.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};

pub const ENGINE_MANIFEST_URL: Option<&str> = option_env!("AVENUE_ENGINE_MANIFEST_URL");
/// The engine release key's public half: 64 hex digits (32 bytes).
pub const ENGINE_PUBKEY: Option<&str> = option_env!("AVENUE_ENGINE_PUBKEY");
/// The Tauri updater endpoint (`{{target}}`, `{{arch}}` and `{{current_version}}` are filled in by the plugin).
pub const LAUNCHER_UPDATE_URL: Option<&str> = option_env!("AVENUE_LAUNCHER_UPDATE_URL");
/// A build's own minisign public key (the base64 text of the `.pub` file from `pnpm tauri signer generate`);
/// unset, the launcher checks its updates with [`RELEASE_UPDATER_PUBKEY`].
pub const UPDATER_PUBKEY: Option<&str> = option_env!("AVENUE_UPDATER_PUBKEY");
/// The minisign public key of the Avenue 4 launcher releases, also `plugins.updater.pubkey` in `tauri.conf.json`.
pub const RELEASE_UPDATER_PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDRGQjA2REZEMTA2NEM4RjgKUldUNHlHUVEvVzJ3VHpwN3pTWGFzVkE3cTRsakpuSzc5NkpKYSswU28zN1JZbWl5UGxWaVBuakgK";

pub const MANIFEST_FORMAT: u32 = 1;
/// `Engine/` in the data folder.
pub const ENGINE_FOLDER: &str = "Engine";
/// `Engine/current`: the active version.
pub const CURRENT_FILE: &str = "current";
/// `Engine/previous`: the version an update replaced, kept for a rollback.
pub const PREVIOUS_FILE: &str = "previous";
/// `Engine/unverified`: the active version until it has started once without failing.
pub const UNVERIFIED_FILE: &str = "unverified";
/// A launch of an unverified engine that fails sooner than this is a failed start: the engine rolls back.
pub const BOOT_GRACE: Duration = Duration::from_secs(20);
/// This launcher's version, compared with a release's `min_launcher_version`.
pub const LAUNCHER_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Largest update manifest accepted.
pub const MAX_MANIFEST_BYTES: usize = 1 << 20;
/// Largest engine archive accepted.
pub const MAX_ENGINE_BYTES: u64 = 1 << 30;

const NOT_SET_UP: &str = "updates are not set up in this build";

/// Both build-time values of the engine updates, or why not.
pub fn engine_source() -> Result<(&'static str, &'static str), String> {
    match (ENGINE_MANIFEST_URL.filter(|s| !s.trim().is_empty()), ENGINE_PUBKEY.filter(|s| !s.trim().is_empty())) {
        (Some(url), Some(key)) => Ok((url.trim(), key.trim())),
        _ => Err(NOT_SET_UP.into()),
    }
}

/// The key launcher updates are checked with: the build's own [`UPDATER_PUBKEY`], else the release key.
pub fn updater_pubkey() -> &'static str {
    UPDATER_PUBKEY.map(str::trim).filter(|k| !k.is_empty()).unwrap_or(RELEASE_UPDATER_PUBKEY)
}

/// The launcher's update endpoint (fixed at build time) and [`updater_pubkey`], or why updates are off.
pub fn launcher_source() -> Result<(&'static str, &'static str), String> {
    match LAUNCHER_UPDATE_URL.map(str::trim).filter(|s| !s.is_empty()) {
        Some(url) => Ok((url, updater_pubkey())),
        None => Err(NOT_SET_UP.into()),
    }
}

/// This machine in the manifest's `platforms`: `macos-aarch64`, `windows-x86_64`, `linux-x86_64`, ...
pub fn target() -> String {
    let os = match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        other => other,
    };
    format!("{os}-{}", std::env::consts::ARCH)
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct EngineManifest {
    pub format: u32,
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub pub_date: Option<String>,
    pub platforms: BTreeMap<String, EnginePlatform>,
    #[serde(flatten)]
    pub gate: ReleaseGate,
}

/// What a release changes for the player (all optional, signed when present: [`signed_message_for`]).
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct ReleaseGate {
    /// The mod API line the engine serves (`"1.0"`); another line than this launcher's breaks installed mods.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mod_api_line: Option<String>,
    /// The oldest launcher that can manage this engine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_launcher_version: Option<String>,
    /// What stops working or changes for good (a save format, a removed feature), one line each.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub breaking_changes: Vec<String>,
    /// Capabilities the engine newly requires or grants.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub required_capabilities: Vec<String>,
}

impl ReleaseGate {
    /// No field set: the release only carries the format-1 fields.
    pub fn is_empty(&self) -> bool {
        self.mod_api_line.as_deref().is_none_or(|s| s.trim().is_empty())
            && self.min_launcher_version.as_deref().is_none_or(|s| s.trim().is_empty())
            && self.breaking_changes.iter().all(|s| s.trim().is_empty())
            && self.required_capabilities.iter().all(|s| s.trim().is_empty())
    }

    /// The same fields, trimmed, without blanks or repeats, and with control characters dropped.
    fn cleaned(&self) -> ReleaseGate {
        let text = |s: &str| s.chars().filter(|c| !c.is_control()).take(300).collect::<String>().trim().to_owned();
        let opt = |o: &Option<String>| o.as_deref().map(text).filter(|s| !s.is_empty());
        let list = |v: &[String]| {
            let mut seen = BTreeSet::new();
            v.iter().map(|s| text(s)).filter(|s| !s.is_empty() && seen.insert(s.clone())).take(50).collect()
        };
        ReleaseGate {
            mod_api_line: opt(&self.mod_api_line),
            min_launcher_version: opt(&self.min_launcher_version),
            breaking_changes: list(&self.breaking_changes),
            required_capabilities: list(&self.required_capabilities),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct EnginePlatform {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub signature: String,
}

/// A signed, newer engine for this machine.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EngineOffer {
    pub version: String,
    pub notes: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub signature: String,
    /// The release's own gate fields, checked by its signature.
    pub gate: ReleaseGate,
}

/// What the release key signs for one archive of a release without gate fields.
pub fn signed_message(version: &str, target: &str, sha256: &str) -> String {
    format!("avenue-engine-update\nversion={version}\ntarget={target}\nsha256={sha256}\n")
}

/// What the release key signs for one archive: [`signed_message`], then, when the release has gate fields, one
/// line per field (`mod_api_line=`, `min_launcher_version=`, then one `breaking_change=` and one
/// `required_capability=` per item, in manifest order).
pub fn signed_message_for(version: &str, target: &str, sha256: &str, gate: &ReleaseGate) -> String {
    let mut out = signed_message(version, target, sha256);
    let gate = gate.cleaned();
    if gate.is_empty() {
        return out;
    }
    out.push_str(&format!("mod_api_line={}\n", gate.mod_api_line.unwrap_or_default()));
    out.push_str(&format!("min_launcher_version={}\n", gate.min_launcher_version.unwrap_or_default()));
    for b in &gate.breaking_changes {
        out.push_str(&format!("breaking_change={b}\n"));
    }
    for c in &gate.required_capabilities {
        out.push_str(&format!("required_capability={c}\n"));
    }
    out
}

/// Why an engine release cannot be installed on its own.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EngineBreak {
    /// One line of the release's `breaking_changes`.
    BreakingChange { text: String },
    /// The release serves another mod API line than this launcher's.
    ApiLineChanged { from: String, to: String },
    /// The release asks for capabilities.
    NewCapabilities { capabilities: Vec<String> },
}

/// What the player must know about an engine release before it is installed.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EngineGate {
    /// Each reason the release needs the player's explicit yes. Empty: a plain update.
    pub reasons: Vec<EngineBreak>,
    /// Set when the release cannot be installed by this launcher at all ("Update the Launcher first").
    pub blocked: Option<String>,
}

impl EngineGate {
    /// The release may be installed without asking.
    pub fn silent_ok(&self) -> bool {
        self.reasons.is_empty() && self.blocked.is_none()
    }
}

/// The message of a release that needs a newer launcher.
pub fn launcher_too_old(min: &str) -> String {
    format!("Update the Launcher first: this engine needs Avenue 4 Launcher {min} or newer")
}

/// `Some(message)` when `gate.min_launcher_version` is newer than `launcher_version`. A requirement that is not a
/// version blocks too: a launcher cannot tell it is new enough.
pub fn launcher_requirement(gate: &ReleaseGate, launcher_version: &str) -> Option<String> {
    let min = gate.min_launcher_version.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
    match (semver::Version::parse(min), semver::Version::parse(launcher_version)) {
        (Ok(min_v), Ok(have)) if have >= min_v => None,
        _ => Some(launcher_too_old(min)),
    }
}

/// Classifies a release for this launcher: its breaking changes, a mod API line other than `served_api`'s
/// newest, the capabilities it requires, and whether this launcher is too old for it.
pub fn engine_gate(gate: &ReleaseGate, launcher_version: &str, served_api: &[&str]) -> EngineGate {
    let gate = gate.cleaned();
    let mut reasons: Vec<EngineBreak> =
        gate.breaking_changes.iter().map(|t| EngineBreak::BreakingChange { text: t.clone() }).collect();
    let current = served_api.last().copied().unwrap_or("1.0");
    if let Some(line) = gate.mod_api_line.as_deref().filter(|l| *l != current) {
        reasons.push(EngineBreak::ApiLineChanged { from: current.to_owned(), to: line.to_owned() });
    }
    if !gate.required_capabilities.is_empty() {
        reasons.push(EngineBreak::NewCapabilities { capabilities: gate.required_capabilities.clone() });
    }
    EngineGate { reasons, blocked: launcher_requirement(&gate, launcher_version) }
}

fn hex_array<const N: usize>(what: &str, text: &str) -> Result<[u8; N], String> {
    let bytes = hex::decode(text.trim()).map_err(|_| format!("{what} is not hex"))?;
    bytes.try_into().map_err(|_| format!("{what} must be {} hex digits", N * 2))
}

/// Checks `signature_hex` over `message` against `pubkey_hex` (strict ed25519).
pub fn verify_signature(pubkey_hex: &str, message: &str, signature_hex: &str) -> Result<(), String> {
    let key =
        VerifyingKey::from_bytes(&hex_array::<32>("the public key", pubkey_hex)?).map_err(|_| "bad public key")?;
    let sig = Signature::from_bytes(&hex_array::<64>("the signature", signature_hex)?);
    key.verify_strict(message.as_bytes(), &sig)
        .map_err(|_| "the update's signature does not match the Avenue release key".to_owned())
}

fn safe_version(v: &str) -> Result<semver::Version, String> {
    semver::Version::parse(v.trim()).map_err(|_| format!("{v:?} is not a version"))
}

pub fn parse_manifest(bytes: &[u8]) -> Result<EngineManifest, String> {
    let m: EngineManifest =
        serde_json::from_slice(bytes).map_err(|e| format!("the update manifest does not parse: {e}"))?;
    if m.format != MANIFEST_FORMAT {
        return Err(format!("unknown update manifest format {}", m.format));
    }
    safe_version(&m.version)?;
    Ok(m)
}

/// The offer for `target` if the manifest has one, it is newer than `current` and its signature checks.
/// `Ok(None)`: up to date (or nothing for this machine).
pub fn pick(
    m: &EngineManifest,
    target: &str,
    current: Option<&str>,
    pubkey_hex: &str,
) -> Result<Option<EngineOffer>, String> {
    let offered = safe_version(&m.version)?;
    if current.and_then(|c| semver::Version::parse(c).ok()).is_some_and(|c| offered <= c) {
        return Ok(None);
    }
    let Some(p) = m.platforms.get(target) else { return Ok(None) };
    let sha256 = p.sha256.trim().to_ascii_lowercase();
    hex_array::<32>("the archive's SHA-256", &sha256)?;
    // The address is not signed and its host is not trusted: the signed digest is what an install checks. It must
    // still be an https address without a user name or password, which would go to whatever host it names.
    let url = reqwest::Url::parse(&p.url).map_err(|_| "the update's download address is not an address")?;
    if !(url.scheme() == "https" || (ALLOW_PLAIN_HTTP && url.scheme() == "http")) {
        return Err("the update's download address must be https".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("the update's download address must not carry a user name or password".into());
    }
    if p.size > MAX_ENGINE_BYTES {
        return Err("the update is too large".into());
    }
    verify_signature(pubkey_hex, &signed_message_for(&m.version, target, &sha256, &m.gate), &p.signature)?;
    Ok(Some(EngineOffer {
        version: offered.to_string(),
        notes: m.notes.clone(),
        url: url.into(),
        sha256,
        size: p.size,
        signature: p.signature.trim().to_owned(),
        gate: m.gate.cleaned(),
    }))
}

/// Plain `http://` (a local update server) is reachable only in debug builds, unit tests and builds with the
/// opt-in `test-http` feature; a shipped release binary is strictly `https://`.
const ALLOW_PLAIN_HTTP: bool = cfg!(any(debug_assertions, test, feature = "test-http"));

fn client() -> Result<reqwest::Client, String> {
    client_with(!ALLOW_PLAIN_HTTP)
}

/// `https_only` also covers redirects, so an `https` update address cannot send the launcher to plain HTTP. No
/// total timeout: an engine zip downloads for as long as data keeps coming; the manifest has its own cap.
fn client_with(https_only: bool) -> Result<reqwest::Client, String> {
    crate::registry::http_client(https_only, crate::registry::Timeouts::NETWORK)
}

pub async fn fetch_manifest(url: &str) -> Result<EngineManifest, String> {
    fetch_manifest_with(&client()?, url, MAX_MANIFEST_BYTES).await
}

async fn fetch_manifest_with(client: &reqwest::Client, url: &str, limit: usize) -> Result<EngineManifest, String> {
    let resp =
        client.get(url).timeout(crate::registry::METADATA_TIMEOUT).send().await.map_err(|e| format!("{url}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("{url}: {}", resp.status()));
    }
    // Bounded chunk by chunk: an answer without a length that never ends cannot fill the memory.
    let bytes = crate::registry::read_bounded(resp, url, limit).await?;
    parse_manifest(&bytes)
}

pub async fn download(offer: &EngineOffer) -> Result<Vec<u8>, String> {
    download_reporting(offer, |_| {}).await
}

/// [`download`], telling `received` how many bytes of the archive have arrived (out of `offer.size`).
pub async fn download_reporting(offer: &EngineOffer, received: impl FnMut(u64)) -> Result<Vec<u8>, String> {
    download_with(&client()?, &offer.url, MAX_ENGINE_BYTES as usize, received).await
}

async fn download_with(
    client: &reqwest::Client,
    url: &str,
    limit: usize,
    received: impl FnMut(u64),
) -> Result<Vec<u8>, String> {
    let resp = client.get(url).send().await.map_err(|e| format!("{url}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("{url}: {}", resp.status()));
    }
    crate::registry::read_bounded_with(resp, url, limit, received).await
}

// --- The installed engines --------------------------------------------------------------------------------------

/// `<data>/dev.avenue4.launcher/Engine`.
pub fn engine_root() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join(crate::config::APP_FOLDER).join(ENGINE_FOLDER))
}

fn binary_names() -> [String; 1] {
    [if cfg!(windows) { "avenue.exe".to_owned() } else { "avenue".to_owned() }]
}

/// The active version, if `Engine/current` names an installed one.
pub fn current_version(root: &Path) -> Option<String> {
    let v = std::fs::read_to_string(root.join(CURRENT_FILE)).ok()?;
    let v = safe_version(&v).ok()?.to_string();
    root.join(&v).is_dir().then_some(v)
}

/// The SHA-256 of the engine program, written next to it in `Engine/<version>` by the install that put it there.
pub const PROGRAM_DIGEST_FILE: &str = ".program.sha256";

/// The active engine's program is there with the bytes its install recorded. An engine installed before installs
/// recorded a digest is checked for its program only.
pub fn active_engine_intact(root: &Path) -> bool {
    let Some(program) = current_binary(root) else { return false };
    let Some(dir) = program.parent() else { return false };
    let Ok(recorded) = std::fs::read_to_string(dir.join(PROGRAM_DIGEST_FILE)) else { return true };
    std::fs::read(&program).is_ok_and(|bytes| crate::registry::sha256_hex(&bytes) == recorded.trim())
}

/// The version an update check compares a release with: the active one while its program is intact, else nothing
/// (a damaged engine is offered its own release again, which [`install`] then puts back); `fallback` when no
/// engine was installed by an update.
pub fn version_to_update_from(root: &Path, fallback: Option<String>) -> Option<String> {
    match current_version(root) {
        Some(active) => active_engine_intact(root).then_some(active),
        None => fallback,
    }
}

/// The active engine's binary.
pub fn current_binary(root: &Path) -> Option<PathBuf> {
    let dir = root.join(current_version(root)?);
    binary_names().into_iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

/// Installed versions, newest first.
pub fn installed_versions(root: &Path) -> Vec<semver::Version> {
    let mut out: Vec<_> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| semver::Version::parse(&e.file_name().to_string_lossy()).ok())
        .collect();
    out.sort_by(|a, b| b.cmp(a));
    out
}

/// Checks `bytes` against the offer (SHA-256 and signature), extracts them next to the other versions and makes
/// the new version the active one. The replaced one becomes `Engine/previous`, unless it never started: then the
/// last version that did stays `Engine/previous`. Returns its folder.
///
/// Refused, with `Engine/current` untouched: other bytes than the signed ones, a bad signature, a release that
/// needs a newer launcher, and a version older than the active one, or than the newest installed one when
/// `Engine/current` cannot be read (a downgrade goes through [`rollback_engine`]). A step that fails later (a folder
/// a running engine locks, a full disk) leaves the engine folder byte-identical.
pub fn install(
    root: &Path,
    offer: &EngineOffer,
    target: &str,
    pubkey_hex: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    install_with(&OsFs, root, offer, target, pubkey_hex, bytes)
}

/// The steps of an install that can fail on a working disk: renaming a folder (Windows refuses while a running
/// engine holds files in it) and writing a state file. Tests make any one of them fail.
trait InstallFs {
    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()>;
    fn write_state(&self, path: &Path, text: &str) -> Result<(), String>;
    /// Waits before a rename is tried again.
    fn pause(&self, delay: Duration) {
        std::thread::sleep(delay);
    }
}

/// The real disk.
struct OsFs;

impl InstallFs for OsFs {
    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::rename(from, to)
    }

    fn write_state(&self, path: &Path, text: &str) -> Result<(), String> {
        crate::config::write_atomic(path, text)
    }
}

/// [`install`] on `fs`. A failure at any step leaves `root` as it was: no folder swapped, no state file changed,
/// no `.staging-*` or `.trash-*` folder left behind.
fn install_with(
    fs: &impl InstallFs,
    root: &Path,
    offer: &EngineOffer,
    target: &str,
    pubkey_hex: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    let actual = crate::registry::sha256_hex(bytes);
    if actual != offer.sha256 {
        return Err(format!("the download's SHA-256 is {actual}, the signed one is {}", offer.sha256));
    }
    verify_signature(
        pubkey_hex,
        &signed_message_for(&offer.version, target, &offer.sha256, &offer.gate),
        &offer.signature,
    )?;
    if let Some(why) = launcher_requirement(&offer.gate, LAUNCHER_VERSION) {
        return Err(why);
    }
    let offered = safe_version(&offer.version)?;
    place_with(fs, root, &offered, |staging| extract(bytes, staging))
}

/// Installs the engine `program` (the copy shipped inside the launcher, whose SHA-256 the launcher's bundle
/// records as `sha256` where it can) as `version`, the way [`install`] puts a release in place: refused when older
/// than the active (or, without `Engine/current`, the newest installed) engine; the active version again,
/// undamaged, stays as it is.
pub fn install_program(root: &Path, version: &str, program: &Path, sha256: Option<&str>) -> Result<PathBuf, String> {
    let offered = safe_version(version)?;
    let bytes = std::fs::read(program).map_err(|e| format!("{}: {e}", program.display()))?;
    let actual = crate::registry::sha256_hex(&bytes);
    if let Some(expected) = sha256.map(str::trim)
        && !actual.eq_ignore_ascii_case(expected)
    {
        return Err(format!("{}: its SHA-256 is {actual}, the launcher expects {expected}", program.display()));
    }
    place_with(&OsFs, root, &offered, |staging| {
        std::fs::create_dir_all(staging).map_err(|e| format!("{}: {e}", staging.display()))?;
        let to = staging.join(&binary_names()[0]);
        std::fs::write(&to, &bytes).map_err(|e| format!("{}: {e}", to.display()))
    })
}

/// The newest engine installed, active or not (the floor a bundled engine must reach to be installed).
pub fn newest_installed_version(root: &Path) -> Option<semver::Version> {
    newest_installed(root)
}

/// Puts the engine `fill` writes into a fresh staging folder in place as `offered` and points the state files at
/// it. A failure at any step leaves `root` as it was.
fn place_with(
    fs: &impl InstallFs,
    root: &Path,
    offered: &semver::Version,
    fill: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<PathBuf, String> {
    let active = current_version(root);
    if let Some(have) = active.as_deref().and_then(|v| semver::Version::parse(v).ok())
        && *offered < have
    {
        return Err(format!("{offered} is older than the active engine {have}: a downgrade is never installed"));
    }
    // `Engine/current` lost (a power cut, a hand edit): the newest installed engine is the floor instead, so a
    // damaged state file never lets an older signed release replace a newer one.
    if active.is_none()
        && let Some(have) = newest_installed(root)
        && *offered < have
    {
        return Err(format!("{offered} is older than the installed engine {have}: a downgrade is never installed"));
    }
    let version = offered.to_string();
    std::fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
    // A folder of this install's own: another install of the same version (a second launcher, a check racing
    // Settings > Updates) never deletes or overwrites what this one extracts.
    let staging = root.join(format!(".staging-{version}-{}", uuid::Uuid::new_v4().simple()));
    let dest = root.join(&version);
    let swapped = fill(&staging).and_then(|()| {
        let program = binary_names()
            .into_iter()
            .map(|n| staging.join(n))
            .find(|p| p.is_file())
            .ok_or("the update has no engine program")?;
        prepare_program(&program)?;
        if dest.exists() && active.as_deref() == Some(version.as_str()) && active_engine_intact(root) {
            // The active version again, and undamaged: it stays as it is. A damaged one is replaced in place.
            return Ok(None);
        }
        Swap::put_in_place(fs, root, &staging, &dest).map(Some)
    });
    let _ = std::fs::remove_dir_all(&staging);
    let Some(swap) = swapped? else { return Ok(dest) };
    match switch_state(fs, root, &version, active) {
        Ok(()) => {
            swap.finish();
            Ok(dest)
        }
        Err(e) => {
            swap.undo(fs, root);
            Err(e)
        }
    }
}

/// Makes the extracted engine program runnable whatever mode the zip stored for it (a zip made on Windows stores
/// none) and records its digest next to it, so a later check can tell a damaged engine from an intact one.
fn prepare_program(program: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(program, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("{}: {e}", program.display()))?;
    }
    let bytes = std::fs::read(program).map_err(|e| format!("{}: {e}", program.display()))?;
    let record = program.with_file_name(PROGRAM_DIGEST_FILE);
    std::fs::write(&record, format!("{}\n", crate::registry::sha256_hex(&bytes)))
        .map_err(|e| format!("{}: {e}", record.display()))
}

/// [`InstallFs::rename`], tried again while another program (an antivirus scan) holds the folder for a moment.
fn rename_when_free(fs: &impl InstallFs, from: &Path, to: &Path) -> std::io::Result<()> {
    crate::config::retry_while_locked(|| fs.rename(from, to), |delay| fs.pause(delay))
}

/// A checked copy moved to `Engine/<version>`, and the copy of that version installed before it, if any, kept
/// aside until the state files point at the new one.
struct Swap {
    dest: PathBuf,
    aside: Option<PathBuf>,
}

impl Swap {
    fn put_in_place(fs: &impl InstallFs, root: &Path, staging: &Path, dest: &Path) -> Result<Swap, String> {
        let mut aside = None;
        if dest.exists() {
            // A version installed before (and not active): replaced with the checked copy.
            let to = trash_path(root, dest);
            rename_when_free(fs, dest, &to)
                .map_err(|_| format!("{}: in use, close the game and try again", dest.display()))?;
            aside = Some(to);
        }
        if let Err(e) = rename_when_free(fs, staging, dest) {
            if let Some(aside) = &aside {
                let _ = rename_when_free(fs, aside, dest);
            }
            return Err(format!("{}: {e}", dest.display()));
        }
        Ok(Swap { dest: dest.to_path_buf(), aside })
    }

    /// The new copy is the installed one: the old copy goes.
    fn finish(self) {
        if let Some(aside) = self.aside {
            let _ = std::fs::remove_dir_all(aside);
        }
    }

    /// Takes the new copy out and puts the old one (or nothing) back.
    fn undo(self, fs: &impl InstallFs, root: &Path) {
        let out = trash_path(root, &self.dest);
        if rename_when_free(fs, &self.dest, &out).is_ok() {
            let _ = std::fs::remove_dir_all(&out);
        }
        if let Some(aside) = self.aside {
            let _ = rename_when_free(fs, &aside, &self.dest);
        }
    }
}

/// A fresh hidden `.trash-*` name for `dir`; a later prune deletes any that is left.
fn trash_path(root: &Path, dir: &Path) -> PathBuf {
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    root.join(format!(".trash-{name}-{}", uuid::Uuid::new_v4().simple()))
}

/// Points the state files at `version`, all or nothing: when one write fails, those already written get their old
/// bytes back (or are removed again).
fn switch_state(fs: &impl InstallFs, root: &Path, version: &str, active: Option<String>) -> Result<(), String> {
    let mut writes = Vec::new();
    if let Some(old) = active.filter(|old| old != version) {
        // `previous` is what a failed start falls back to, so it must be an engine that started: while the active
        // version is still unproven, the last proven one stays `previous` (and survives the prune).
        let fallback = if engine_status(root).unverified {
            previous_version(root).filter(|p| p != version).unwrap_or(old)
        } else {
            old
        };
        // Written before the switch: a stop in between leaves `previous` = `current`, which offers no rollback.
        writes.push((PREVIOUS_FILE, format!("{fallback}\n")));
        writes.push((UNVERIFIED_FILE, format!("{version}\n")));
    }
    writes.push((CURRENT_FILE, format!("{version}\n")));
    let before: Vec<Option<Vec<u8>>> = writes.iter().map(|(file, _)| std::fs::read(root.join(file)).ok()).collect();
    for (done, (file, text)) in writes.iter().enumerate() {
        if let Err(e) = fs.write_state(&root.join(file), text) {
            for ((file, _), old) in writes[..done].iter().zip(&before) {
                let path = root.join(file);
                let _ = match old {
                    Some(bytes) => std::fs::write(&path, bytes),
                    None => std::fs::remove_file(&path),
                };
            }
            return Err(e);
        }
    }
    Ok(())
}

/// One line of `Engine/<file>` as a version, if it names an installed version with an engine program.
fn version_file(root: &Path, file: &str) -> Option<String> {
    let v = std::fs::read_to_string(root.join(file)).ok()?;
    let v = safe_version(&v).ok()?.to_string();
    let dir = root.join(&v);
    binary_names().iter().any(|n| dir.join(n).is_file()).then_some(v)
}

/// The newest installed version that has its engine program.
fn newest_installed(root: &Path) -> Option<semver::Version> {
    installed_versions(root)
        .into_iter()
        .find(|v| binary_names().iter().any(|n| root.join(v.to_string()).join(n).is_file()))
}

/// `Engine/previous` is there but does not hold a version (cut short by a power cut, overwritten): the rollback
/// target is unknown, so no installed version may be pruned.
fn previous_damaged(root: &Path) -> bool {
    let path = root.join(PREVIOUS_FILE);
    path.exists() && std::fs::read_to_string(&path).map_or(true, |v| safe_version(&v).is_err())
}

/// The version a rollback returns to: `Engine/previous`, when it is installed, has its program and is not the
/// active one.
pub fn previous_version(root: &Path) -> Option<String> {
    version_file(root, PREVIOUS_FILE).filter(|p| Some(p) != current_version(root).as_ref())
}

/// The installed engines as Settings > Updates shows them.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EngineStatus {
    pub current_version: Option<String>,
    pub previous_version: Option<String>,
    pub can_rollback: bool,
    /// The active version has not started successfully yet.
    pub unverified: bool,
}

pub fn engine_status(root: &Path) -> EngineStatus {
    let current_version = current_version(root);
    let previous_version = previous_version(root);
    let unverified = current_version.is_some()
        && std::fs::read_to_string(root.join(UNVERIFIED_FILE))
            .ok()
            .and_then(|v| safe_version(&v).ok())
            .map(|v| v.to_string())
            == current_version;
    EngineStatus { can_rollback: previous_version.is_some(), current_version, previous_version, unverified }
}

/// A rollback: the version left and the version now active.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Rollback {
    pub from: String,
    pub to: String,
}

/// Makes `Engine/previous` the active version again (one rename of `Engine/current`), after checking its program
/// is there. `Engine/previous` is then cleared, so a second rollback has nothing to go back to; the version left
/// stays on disk until the next prune.
pub fn rollback_engine(root: &Path) -> Result<Rollback, String> {
    let from = current_version(root).ok_or("no engine installed by an update is active")?;
    let to = previous_version(root).ok_or("there is no previous engine version to go back to")?;
    crate::config::write_atomic(&root.join(CURRENT_FILE), &format!("{to}\n"))?;
    let _ = std::fs::remove_file(root.join(PREVIOUS_FILE));
    let _ = std::fs::remove_file(root.join(UNVERIFIED_FILE));
    Ok(Rollback { from, to })
}

/// The active engine started without failing: it is no longer unverified. Returns whether it was.
pub fn record_engine_boot_ok(root: &Path) -> bool {
    if engine_status(root).unverified {
        return std::fs::remove_file(root.join(UNVERIFIED_FILE)).is_ok();
    }
    false
}

/// A launch of the active engine failed to start. If that engine is unverified (just installed by an update) and
/// a previous version is there, the previous one becomes active again.
pub fn record_engine_boot_failure(root: &Path) -> Option<Rollback> {
    if !engine_status(root).unverified {
        return None;
    }
    rollback_engine(root).ok()
}

/// A run of the engine that counts as a failed start: it ended within [`BOOT_GRACE`] with an error, a signal or a
/// panic, and the player did not stop it.
pub fn is_boot_failure(
    ran_for: Duration,
    exit_code: Option<i32>,
    signal: Option<i32>,
    panicked: bool,
    stopped_by_user: bool,
) -> bool {
    !stopped_by_user && ran_for < BOOT_GRACE && (panicked || signal.is_some() || exit_code != Some(0))
}

/// One finished run of the active engine, as [`on_updated_engine_exit`] judges it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineRun {
    pub ran_for: Duration,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub panicked: bool,
    pub stopped_by_user: bool,
}

/// What the launcher does for the player when a failed first start rolled the engine back.
pub trait UpdatedEngineHost {
    /// Saves `version` as skipped, so the next update check does not install it again on its own.
    fn remember_skipped_engine(&self, version: &str) -> Result<(), String>;
    /// Tells the player the engine went back to the previous version; `skip_error` is why the skip was not saved.
    fn announce_rollback(&self, rollback: &Rollback, skip_error: Option<&str>);
}

/// What [`on_updated_engine_exit`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineExitVerdict {
    /// The run survived its start: the unverified version is now proven.
    Proven,
    /// The run survived its start and the version was already proven.
    AlreadyProven,
    /// A failed first start: the previous version is active again and the failed one is skipped.
    RolledBack(Rollback),
    /// A failed start of a proven version (or with nothing to go back to): nothing changes.
    FailedWithoutRollback,
}

/// Handles the end of a run of the engine in `root`: a run that survived its start (or that the player stopped)
/// proves the active version; a failed start of an unproven version rolls back to the previous one, saves the
/// failed version as skipped through `host` and announces the rollback.
pub fn on_updated_engine_exit(root: &Path, run: &EngineRun, host: &impl UpdatedEngineHost) -> EngineExitVerdict {
    if !is_boot_failure(run.ran_for, run.exit_code, run.signal, run.panicked, run.stopped_by_user) {
        return if record_engine_boot_ok(root) { EngineExitVerdict::Proven } else { EngineExitVerdict::AlreadyProven };
    }
    let Some(rollback) = record_engine_boot_failure(root) else { return EngineExitVerdict::FailedWithoutRollback };
    let remembered = host.remember_skipped_engine(&rollback.from);
    host.announce_rollback(&rollback, remembered.err().as_deref());
    EngineExitVerdict::RolledBack(rollback)
}

/// Extracts a zip into `dest`; entries that would land outside it are refused.
fn extract(bytes: &[u8], dest: &Path) -> Result<(), String> {
    let mut zip =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("the update is not a zip archive: {e}"))?;
    let mut total = 0u64;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(|e| e.to_string())?;
        let rel = file
            .enclosed_name()
            .ok_or_else(|| format!("unsafe path in the update: {}", file.name().unwrap_or_default()))?;
        let out = dest.join(rel);
        if file.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut data = Vec::new();
        (&mut file).take(MAX_ENGINE_BYTES * 4 - total).read_to_end(&mut data).map_err(|e| e.to_string())?;
        total += data.len() as u64;
        if total >= MAX_ENGINE_BYTES * 4 {
            return Err("the update unpacks too large".into());
        }
        std::fs::write(&out, &data).map_err(|e| format!("{}: {e}", out.display()))?;
        #[cfg(unix)]
        if let Some(mode) = file.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode & 0o755));
        }
    }
    Ok(())
}

/// Takes `Engine/<version>` out of the way: renamed to a hidden `.trash-*` folder first (one step, so a half
/// deleted folder never looks installed), then deleted. On Windows a running engine locks its files: the rename
/// then fails and the folder stays, for a later prune. Returns whether the version is gone from its place.
fn discard(root: &Path, version: &str) -> bool {
    let dir = root.join(version);
    let trash = root.join(format!(".trash-{version}-{}", uuid::Uuid::new_v4().simple()));
    if std::fs::rename(&dir, &trash).is_err() {
        return !dir.exists();
    }
    let _ = std::fs::remove_dir_all(&trash);
    true
}

/// How old a state file's temporary file must be before a prune deletes it: no write takes that long, so it is
/// what a killed launcher left, never one another launcher is writing.
const STALE_TEMP_AGE: Duration = Duration::from_secs(10 * 60);

/// Deletes what earlier prunes could not (`.trash-*` folders), staging leftovers, and the temporary files of state
/// writes a killed launcher never renamed (the fixed `<state>.tmp` names of older launchers, and hidden `.*.tmp`
/// files old enough that no write is still using them).
fn sweep(root: &Path) {
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = e.path();
        if (name.starts_with(".trash-") || name.starts_with(".staging-")) && path.is_dir() {
            let _ = std::fs::remove_dir_all(&path);
            continue;
        }
        let Ok(meta) = e.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let old_fixed = [CURRENT_FILE, PREVIOUS_FILE, UNVERIFIED_FILE].iter().any(|f| name == format!("{f}.tmp"));
        let stale_hidden = name.starts_with('.')
            && name.ends_with(".tmp")
            && meta.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age >= STALE_TEMP_AGE);
        if old_fixed || stale_hidden {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Deletes installed versions beyond the `keep` newest; the active one and `Engine/previous` always stay (nothing
/// is deleted while `Engine/previous` is damaged). Returns what was removed.
pub fn prune(root: &Path, keep: usize) -> Vec<String> {
    if previous_damaged(root) {
        return Vec::new();
    }
    let current = current_version(root);
    let previous = previous_version(root);
    let mut removed = Vec::new();
    for v in installed_versions(root).into_iter().skip(keep) {
        let v = v.to_string();
        if Some(&v) != current.as_ref() && Some(&v) != previous.as_ref() && discard(root, &v) {
            removed.push(v);
        }
    }
    sweep(root);
    removed
}

/// Deletes every installed version but the active one and `Engine/previous`. A folder a running engine still
/// locks (Windows) is left for the next prune; nothing is deleted while `Engine/current` or `Engine/previous` is
/// damaged. Returns what was removed.
pub fn prune_inactive(root: &Path) -> Vec<String> {
    let Some(current) = current_version(root) else { return Vec::new() };
    if previous_damaged(root) {
        return Vec::new();
    }
    let previous = previous_version(root);
    let mut removed = Vec::new();
    for v in installed_versions(root) {
        let v = v.to_string();
        if v != current && Some(&v) != previous.as_ref() && discard(root, &v) {
            removed.push(v);
        }
    }
    sweep(root);
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn key() -> (SigningKey, String) {
        let sk = SigningKey::from_bytes(&[7u8; 32]);
        let pk = hex::encode(sk.verifying_key().to_bytes());
        (sk, pk)
    }

    fn zip_with(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored)
                .unix_permissions(0o755);
            for (name, data) in files {
                zip.start_file(*name, opts).unwrap();
                std::io::Write::write_all(&mut zip, data).unwrap();
            }
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    fn manifest(sk: &SigningKey, version: &str, bytes: &[u8]) -> EngineManifest {
        let sha = crate::registry::sha256_hex(bytes);
        let sig = hex::encode(sk.sign(signed_message(version, &target(), &sha).as_bytes()).to_bytes());
        let p = EnginePlatform {
            url: "https://dl.example/e.zip".into(),
            sha256: sha,
            size: bytes.len() as u64,
            signature: sig,
        };
        EngineManifest {
            format: 1,
            version: version.into(),
            notes: "n".into(),
            pub_date: None,
            platforms: [(target(), p)].into(),
            gate: ReleaseGate::default(),
        }
    }

    fn gated(sk: &SigningKey, version: &str, bytes: &[u8], gate: ReleaseGate) -> EngineManifest {
        let mut m = manifest(sk, version, bytes);
        let p = m.platforms.get_mut(&target()).unwrap();
        p.signature =
            hex::encode(sk.sign(signed_message_for(version, &target(), &p.sha256, &gate).as_bytes()).to_bytes());
        m.gate = gate;
        m
    }

    fn install_version(root: &Path, sk: &SigningKey, pk: &str, version: &str, tag: &[u8]) {
        let bytes = engine_zip(tag);
        let o = pick(&manifest(sk, version, &bytes), &target(), current_version(root).as_deref(), pk).unwrap().unwrap();
        install(root, &o, &target(), pk, &bytes).unwrap();
    }

    /// Behaviour: the release key signs exactly these bytes, line by line (the format-1 lines, then the gate lines
    /// in the order `mod_api_line`, `min_launcher_version`, each `breaking_change`, each `required_capability`),
    /// and an Ed25519 signature of them made by the website's signer (`website_contract.json`, regenerated by
    /// `website_contract.py`) checks here.
    /// Why: the website signs releases and the launcher checks them; any drift in one byte (a renamed prefix, a
    /// reordered gate line) makes every real update fail its signature, which no round-trip test would notice.
    #[test]
    fn the_signed_message_is_byte_identical_to_the_website_signer() {
        assert_eq!(
            signed_message("0.2.0", "macos-aarch64", &"aa".repeat(32)),
            "avenue-engine-update\nversion=0.2.0\ntarget=macos-aarch64\nsha256=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n"
        );
        let gate = ReleaseGate {
            mod_api_line: Some("2.0".into()),
            min_launcher_version: Some("0.3.0".into()),
            breaking_changes: vec!["Removed legacy API".into(), "New save format".into()],
            required_capabilities: vec!["shaders".into()],
        };
        assert_eq!(
            signed_message_for("0.3.0", "windows-x86_64", &"bb".repeat(32), &gate),
            "avenue-engine-update\nversion=0.3.0\ntarget=windows-x86_64\nsha256=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\n\
             mod_api_line=2.0\nmin_launcher_version=0.3.0\nbreaking_change=Removed legacy API\n\
             breaking_change=New save format\nrequired_capability=shaders\n"
        );

        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/website_contract.json")).unwrap();
        let cases = fixture["engine_signatures"].as_array().unwrap();
        assert_eq!(cases.len(), 2);
        let (sk, pk) = key();
        for case in cases {
            let field = |name: &str| case[name].as_str().unwrap().to_owned();
            assert_eq!(field("seed"), "07".repeat(32), "the fixture is signed with the test seed of `key()`");
            assert_eq!(field("public_key"), pk);
            let gate: ReleaseGate = serde_json::from_value(case["gate"].clone()).unwrap();
            let message = signed_message_for(&field("version"), &field("target"), &field("sha256"), &gate);
            assert_eq!(message, field("message"));
            verify_signature(&pk, &message, &field("signature")).expect("the website's signature checks here");
            assert_eq!(hex::encode(sk.sign(message.as_bytes()).to_bytes()), field("signature"));
        }
    }

    #[test]
    fn the_gate_fields_are_signed_so_they_cannot_be_stripped_or_forged() {
        let (sk, pk) = key();
        let bytes = engine_zip(b"v2");
        let gate = ReleaseGate {
            breaking_changes: vec!["New save format".into()],
            mod_api_line: Some("2.0".into()),
            ..ReleaseGate::default()
        };
        let m = gated(&sk, "0.2.0", &bytes, gate.clone());
        // The website's JSON (snake_case) parses into the same manifest.
        let json = serde_json::to_string(&m).unwrap();
        assert!(
            json.contains("\"breaking_changes\":[\"New save format\"]") && json.contains("\"mod_api_line\":\"2.0\"")
        );
        assert_eq!(parse_manifest(json.as_bytes()).unwrap(), m);
        let offer = pick(&m, &target(), Some("0.1.0"), &pk).unwrap().unwrap();
        assert_eq!(offer.gate, gate);
        // Stripping the breaking change (to sneak in a silent update) breaks the signature...
        let mut stripped = m.clone();
        stripped.gate.breaking_changes.clear();
        assert!(pick(&stripped, &target(), Some("0.1.0"), &pk).is_err());
        // ...and so does adding one to a release signed without it.
        let mut forged = manifest(&sk, "0.2.0", &bytes);
        forged.gate.min_launcher_version = Some("99.0.0".into());
        assert!(pick(&forged, &target(), Some("0.1.0"), &pk).is_err());
        // A release without gate fields is signed exactly as before (format 1).
        assert_eq!(signed_message_for("1.0.0", "t", "s", &ReleaseGate::default()), signed_message("1.0.0", "t", "s"));
        // An older manifest without the fields still parses.
        let old = br#"{"format":1,"version":"0.2.0","platforms":{}}"#;
        assert_eq!(parse_manifest(old).unwrap().gate, ReleaseGate::default());
    }

    #[test]
    fn an_update_keeps_the_replaced_version_as_previous_and_a_rollback_restores_it() {
        let (sk, pk) = key();
        let root = tmp("rollback");
        install_version(&root, &sk, &pk, "0.1.0", b"v1");
        // The first install replaces nothing: no previous, nothing to prove.
        assert_eq!(engine_status(&root), EngineStatus { current_version: Some("0.1.0".into()), ..Default::default() });
        install_version(&root, &sk, &pk, "0.2.0", b"v2");
        let st = engine_status(&root);
        assert_eq!((st.current_version.as_deref(), st.previous_version.as_deref()), (Some("0.2.0"), Some("0.1.0")));
        assert!(st.can_rollback && st.unverified);
        let rb = rollback_engine(&root).unwrap();
        assert_eq!(rb, Rollback { from: "0.2.0".into(), to: "0.1.0".into() });
        assert_eq!(current_version(&root).as_deref(), Some("0.1.0"));
        assert_eq!(std::fs::read(current_binary(&root).unwrap()).unwrap(), b"v1");
        assert!(!engine_status(&root).can_rollback, "one step back only");
        assert!(rollback_engine(&root).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_previous_version_without_its_program_offers_no_rollback() {
        let (sk, pk) = key();
        let root = tmp("rollback-missing");
        install_version(&root, &sk, &pk, "0.1.0", b"v1");
        install_version(&root, &sk, &pk, "0.2.0", b"v2");
        std::fs::remove_file(root.join("0.1.0").join(&binary_names()[0])).unwrap();
        assert!(!engine_status(&root).can_rollback);
        assert!(rollback_engine(&root).is_err());
        assert_eq!(current_version(&root).as_deref(), Some("0.2.0"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_failed_first_start_rolls_back_and_a_good_start_proves_the_version() {
        let (sk, pk) = key();
        let root = tmp("boot");
        install_version(&root, &sk, &pk, "0.1.0", b"v1");
        install_version(&root, &sk, &pk, "0.2.0", b"v2");
        assert!(record_engine_boot_ok(&root));
        assert!(!engine_status(&root).unverified);
        // A proven version is never rolled back by a later crash.
        assert_eq!(record_engine_boot_failure(&root), None);
        install_version(&root, &sk, &pk, "0.3.0", b"v3");
        assert_eq!(record_engine_boot_failure(&root), Some(Rollback { from: "0.3.0".into(), to: "0.2.0".into() }));
        assert_eq!(current_version(&root).as_deref(), Some("0.2.0"));
        assert_eq!(record_engine_boot_failure(&root), None, "nothing left to roll back");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_failed_start_is_an_early_error_exit_not_a_stop_or_a_long_session() {
        let early = Duration::from_secs(3);
        assert!(is_boot_failure(early, Some(101), None, false, false));
        assert!(is_boot_failure(early, None, Some(11), false, false));
        assert!(is_boot_failure(early, Some(0), None, true, false));
        assert!(!is_boot_failure(early, Some(0), None, false, false), "a clean quit");
        assert!(!is_boot_failure(early, Some(1), None, false, true), "the player pressed Stop");
        assert!(!is_boot_failure(BOOT_GRACE + Duration::from_secs(1), Some(1), None, false, false), "it ran");
    }

    /// Behaviour: the boot grace is a strict bound: an error exit 1 ms before it is a failed start, one at exactly
    /// [`BOOT_GRACE`] is not.
    /// Why: an off-by-one here rolls back an engine that ran its full grace, or keeps one that never started.
    #[test]
    fn the_boot_grace_is_a_strict_bound() {
        let just_before = BOOT_GRACE - Duration::from_millis(1);
        assert!(is_boot_failure(just_before, Some(1), None, false, false));
        assert!(is_boot_failure(just_before, None, Some(6), false, false));
        assert!(!is_boot_failure(BOOT_GRACE, Some(1), None, false, false));
        assert!(!is_boot_failure(BOOT_GRACE, None, Some(6), true, false));
    }

    /// Records what the exit handler asked the launcher to do.
    #[derive(Default)]
    struct Host {
        skipped: std::cell::RefCell<Vec<String>>,
        announced: std::cell::RefCell<Vec<(Rollback, Option<String>)>>,
        refuse_skip: bool,
    }

    impl UpdatedEngineHost for Host {
        fn remember_skipped_engine(&self, version: &str) -> Result<(), String> {
            if self.refuse_skip {
                return Err("launcher.toml: read-only".into());
            }
            self.skipped.borrow_mut().push(version.to_owned());
            Ok(())
        }

        fn announce_rollback(&self, rollback: &Rollback, skip_error: Option<&str>) {
            self.announced.borrow_mut().push((rollback.clone(), skip_error.map(str::to_owned)));
        }
    }

    fn early_crash() -> EngineRun {
        EngineRun {
            ran_for: Duration::from_secs(2),
            exit_code: Some(101),
            signal: None,
            panicked: true,
            stopped_by_user: false,
        }
    }

    /// Behaviour: when a run of the engine ends, a failed first start of an update rolls back to the previous
    /// version, saves the failed version as skipped and tells the player; a run that survived its start proves
    /// the version; a crash of a proven version, or a run the player stopped, changes nothing on disk.
    /// Why: without the saved skip the next startup check installs the broken release again, and a rollback on
    /// the player's own Stop would throw away a working update.
    #[test]
    fn the_exit_handler_rolls_back_a_failed_first_start_and_skips_that_version() {
        let (sk, pk) = key();
        let root = tmp("exit-handler");
        install_version(&root, &sk, &pk, "0.1.0", b"v1");
        install_version(&root, &sk, &pk, "0.2.0", b"v2");

        let host = Host::default();
        let stopped = EngineRun { stopped_by_user: true, ..early_crash() };
        assert_eq!(on_updated_engine_exit(&root, &stopped, &host), EngineExitVerdict::Proven);
        assert_eq!(current_version(&root).as_deref(), Some("0.2.0"), "the player's Stop never rolls back");
        assert!(host.skipped.borrow().is_empty() && host.announced.borrow().is_empty());

        install_version(&root, &sk, &pk, "0.3.0", b"v3");
        let rb = Rollback { from: "0.3.0".into(), to: "0.2.0".into() };
        assert_eq!(on_updated_engine_exit(&root, &early_crash(), &host), EngineExitVerdict::RolledBack(rb.clone()));
        assert_eq!(current_version(&root).as_deref(), Some("0.2.0"));
        assert_eq!(*host.skipped.borrow(), ["0.3.0"]);
        assert_eq!(*host.announced.borrow(), [(rb, None)]);

        // 0.2.0 is proven: a later crash of it changes nothing.
        assert_eq!(on_updated_engine_exit(&root, &early_crash(), &host), EngineExitVerdict::FailedWithoutRollback);
        assert_eq!(current_version(&root).as_deref(), Some("0.2.0"));
        assert_eq!(host.skipped.borrow().len(), 1);
        let long = EngineRun { ran_for: BOOT_GRACE, ..early_crash() };
        assert_eq!(on_updated_engine_exit(&root, &long, &host), EngineExitVerdict::AlreadyProven);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Behaviour: a rollback whose skip cannot be saved is still announced, with the reason.
    /// Why: the player must learn the update failed even when `launcher.toml` cannot be written.
    #[test]
    fn a_rollback_whose_skip_cannot_be_saved_is_announced_with_the_reason() {
        let (sk, pk) = key();
        let root = tmp("exit-handler-ro");
        install_version(&root, &sk, &pk, "0.1.0", b"v1");
        install_version(&root, &sk, &pk, "0.2.0", b"v2");
        let host = Host { refuse_skip: true, ..Host::default() };
        let rb = Rollback { from: "0.2.0".into(), to: "0.1.0".into() };
        assert_eq!(on_updated_engine_exit(&root, &early_crash(), &host), EngineExitVerdict::RolledBack(rb.clone()));
        assert_eq!(*host.announced.borrow(), [(rb, Some("launcher.toml: read-only".to_owned()))]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_downgrade_and_a_release_for_a_newer_launcher_are_refused_with_current_untouched() {
        let (sk, pk) = key();
        let root = tmp("refuse");
        install_version(&root, &sk, &pk, "0.2.0", b"v2");
        let old = engine_zip(b"v1");
        let o = pick(&manifest(&sk, "0.1.0", &old), &target(), None, &pk).unwrap().unwrap();
        let err = install(&root, &o, &target(), &pk, &old).unwrap_err();
        assert!(err.contains("downgrade"), "{err}");
        let bytes = engine_zip(b"v9");
        let gate = ReleaseGate { min_launcher_version: Some("99.0.0".into()), ..ReleaseGate::default() };
        let o = pick(&gated(&sk, "0.9.0", &bytes, gate), &target(), Some("0.2.0"), &pk).unwrap().unwrap();
        let err = install(&root, &o, &target(), &pk, &bytes).unwrap_err();
        assert!(err.starts_with("Update the Launcher first"), "{err}");
        assert_eq!(current_version(&root).as_deref(), Some("0.2.0"));
        assert_eq!(installed_versions(&root).len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pruning_keeps_the_active_and_the_previous_version_only() {
        let (sk, pk) = key();
        let root = tmp("prune2");
        for (v, tag) in [("0.1.0", b"v1"), ("0.2.0", b"v2"), ("0.3.0", b"v3"), ("0.4.0", b"v4")] {
            install_version(&root, &sk, &pk, v, tag);
            // Each version started before the next update: the one it replaces is the rollback target.
            record_engine_boot_ok(&root);
        }
        std::fs::create_dir_all(root.join(".trash-0.0.1-leftover")).unwrap();
        assert_eq!(prune_inactive(&root), ["0.2.0", "0.1.0"]);
        let left: Vec<_> = installed_versions(&root).iter().map(ToString::to_string).collect();
        assert_eq!(left, ["0.4.0", "0.3.0"]);
        assert!(!root.join(".trash-0.0.1-leftover").exists());
        // A rollback clears `previous`: the version it left goes at the next prune.
        rollback_engine(&root).unwrap();
        assert_eq!(prune_inactive(&root), ["0.4.0"]);
        assert_eq!(current_version(&root).as_deref(), Some("0.3.0"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_launcher_requirement_compares_versions() {
        let gate = |v: &str| ReleaseGate { min_launcher_version: Some(v.into()), ..ReleaseGate::default() };
        assert_eq!(launcher_requirement(&gate("0.1.0"), "0.1.0"), None);
        assert_eq!(launcher_requirement(&gate("0.0.9"), "0.1.0"), None);
        assert!(launcher_requirement(&gate("0.1.1"), "0.1.0").is_some());
        assert!(launcher_requirement(&gate("soon"), "0.1.0").is_some(), "an unreadable requirement blocks");
        assert_eq!(launcher_requirement(&ReleaseGate::default(), "0.1.0"), None);
    }

    /// The first public releases are 0.0.1, 0.0.2 and 0.0.3: each is offered over the one before it, never over
    /// itself or a newer one, and a release that needs launcher 0.0.2 waits until this 0.0.1 launcher updates.
    #[test]
    fn the_first_releases_update_in_order_from_0_0_1() {
        assert_eq!(LAUNCHER_VERSION, "0.0.1", "package.json, Cargo.toml and tauri.conf.json ship 0.0.1");
        let (sk, pk) = key();
        let root = tmp("chain");
        install_version(&root, &sk, &pk, "0.0.1", b"v1");
        for (from, to, tag) in [("0.0.1", "0.0.2", b"v2"), ("0.0.2", "0.0.3", b"v3")] {
            let m = manifest(&sk, to, &engine_zip(tag));
            assert!(pick(&m, &target(), Some(from), &pk).unwrap().is_some(), "{from} -> {to} is offered");
            assert!(pick(&m, &target(), Some(to), &pk).unwrap().is_none(), "{to} is already up to date");
            install_version(&root, &sk, &pk, to, tag);
            assert_eq!(current_version(&root).as_deref(), Some(to));
        }
        let older = manifest(&sk, "0.0.2", &engine_zip(b"v2"));
        assert!(pick(&older, &target(), current_version(&root).as_deref(), &pk).unwrap().is_none());
        let gate = |v: &str| ReleaseGate { min_launcher_version: Some(v.into()), ..ReleaseGate::default() };
        assert_eq!(launcher_requirement(&gate("0.0.1"), LAUNCHER_VERSION), None);
        assert!(launcher_requirement(&gate("0.0.2"), LAUNCHER_VERSION).is_some());
        assert_eq!(launcher_requirement(&gate("0.0.2"), "0.0.3"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("avenue-upd-{name}-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn engine_zip(tag: &[u8]) -> Vec<u8> {
        zip_with(&[(binary_names()[0].as_str(), tag), ("README.txt", b"hi")])
    }

    #[test]
    fn a_signed_newer_engine_is_offered_and_nothing_else() {
        let (sk, pk) = key();
        let bytes = engine_zip(b"v2");
        let m = manifest(&sk, "0.2.0", &bytes);
        let json = serde_json::to_vec(&m).unwrap();
        assert_eq!(parse_manifest(&json).unwrap(), m);
        let offer = pick(&m, &target(), Some("0.1.0"), &pk).unwrap().unwrap();
        assert_eq!(offer.version, "0.2.0");
        // Up to date, newer installed, or another machine: nothing.
        assert_eq!(pick(&m, &target(), Some("0.2.0"), &pk).unwrap(), None);
        assert_eq!(pick(&m, &target(), Some("0.3.0"), &pk).unwrap(), None);
        assert_eq!(pick(&m, "plan9-mips", None, &pk).unwrap(), None);
        // Another key, an inflated version or a swapped archive: refused.
        let other = SigningKey::from_bytes(&[9u8; 32]);
        assert!(pick(&manifest(&other, "0.2.0", &bytes), &target(), None, &pk).is_err());
        let mut inflated = m.clone();
        inflated.version = "9.0.0".into();
        assert!(pick(&inflated, &target(), Some("0.1.0"), &pk).is_err());
        let mut swapped = m.clone();
        swapped.platforms.get_mut(&target()).unwrap().sha256 = crate::registry::sha256_hex(b"evil");
        assert!(pick(&swapped, &target(), None, &pk).is_err());
        let mut plain = m.clone();
        plain.platforms.get_mut(&target()).unwrap().url = "ftp://dl.example/e.zip".into();
        assert!(pick(&plain, &target(), None, &pk).is_err());
        assert!(parse_manifest(br#"{"format":2,"version":"1.0.0","platforms":{}}"#).is_err());
    }

    #[test]
    fn install_checks_the_bytes_and_switches_the_active_version() {
        let (sk, pk) = key();
        let root = tmp("install");
        let v1 = engine_zip(b"v1");
        let o1 = pick(&manifest(&sk, "0.1.0", &v1), &target(), None, &pk).unwrap().unwrap();
        // Other bytes than the signed ones: nothing is installed.
        assert!(install(&root, &o1, &target(), &pk, &engine_zip(b"evil")).is_err());
        assert_eq!(current_version(&root), None);
        install(&root, &o1, &target(), &pk, &v1).unwrap();
        assert_eq!(current_version(&root).as_deref(), Some("0.1.0"));
        assert_eq!(std::fs::read(current_binary(&root).unwrap()).unwrap(), b"v1");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(current_binary(&root).unwrap()).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111);
        }
        for (v, tag) in [("0.2.0", b"v2"), ("0.3.0", b"v3")] {
            let bytes = engine_zip(tag);
            let o =
                pick(&manifest(&sk, v, &bytes), &target(), current_version(&root).as_deref(), &pk).unwrap().unwrap();
            install(&root, &o, &target(), &pk, &bytes).unwrap();
            record_engine_boot_ok(&root);
        }
        assert_eq!(current_version(&root).as_deref(), Some("0.3.0"));
        assert_eq!(prune(&root, 2), ["0.1.0"]);
        let left: Vec<_> = installed_versions(&root).iter().map(ToString::to_string).collect();
        assert_eq!(left, ["0.3.0", "0.2.0"]);
        assert!(
            !std::fs::read_dir(&root)
                .unwrap()
                .flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with(".staging"))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_zip_without_the_engine_or_with_escaping_paths_is_refused() {
        let (sk, pk) = key();
        let root = tmp("bad");
        for bytes in [zip_with(&[("README.txt", b"x")]), zip_with(&[("../avenue", b"x")])] {
            let o = pick(&manifest(&sk, "0.1.0", &bytes), &target(), None, &pk).unwrap().unwrap();
            assert!(install(&root, &o, &target(), &pk, &bytes).is_err());
        }
        assert_eq!(current_version(&root), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn this_build_has_no_update_sources_unless_built_with_them() {
        let set = |v: Option<&str>| v.is_some_and(|v| !v.trim().is_empty());
        match engine_source() {
            Ok((url, key)) => {
                assert!(set(ENGINE_MANIFEST_URL) && set(ENGINE_PUBKEY));
                assert!(url.starts_with("https://"), "a baked-in engine manifest address is https: {url}");
                let bytes = hex_array::<32>("the engine key", key).expect("64 hex digits");
                assert!(VerifyingKey::from_bytes(&bytes).is_ok(), "the baked-in engine key is an Ed25519 point");
            }
            Err(e) => {
                assert!(!(set(ENGINE_MANIFEST_URL) && set(ENGINE_PUBKEY)));
                assert_eq!(e, NOT_SET_UP);
            }
        }
        match launcher_source() {
            Ok((url, key)) => {
                assert!(set(LAUNCHER_UPDATE_URL));
                assert!(url.starts_with("https://"), "a baked-in launcher update address is https: {url}");
                assert_eq!(key, updater_pubkey());
            }
            Err(e) => {
                assert!(!set(LAUNCHER_UPDATE_URL));
                assert_eq!(e, NOT_SET_UP);
            }
        }
    }

    /// Answers one request with no `Content-Length` and a body that never ends.
    fn endless_server() -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else { return };
            let _ = stream.read(&mut [0u8; 4096]);
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
            while stream.write_all(&[b'x'; 4096]).is_ok() {}
        });
        base
    }

    #[test]
    fn an_endless_update_manifest_is_cut_off_at_the_limit() {
        let err = tauri::async_runtime::block_on(fetch_manifest_with(
            &client_with(false).unwrap(),
            &endless_server(),
            1 << 16,
        ))
        .unwrap_err();
        assert!(err.contains("larger than 65536 bytes"), "{err}");
    }

    #[test]
    fn an_endless_engine_archive_is_cut_off_at_the_limit() {
        let err = tauri::async_runtime::block_on(download_with(
            &client_with(false).unwrap(),
            &endless_server(),
            1 << 16,
            |_| {},
        ))
        .unwrap_err();
        assert!(err.contains("larger than 65536 bytes"), "{err}");
    }

    #[test]
    fn the_updater_client_refuses_plain_http_in_release_builds() {
        let err = tauri::async_runtime::block_on(async {
            client_with(true).unwrap().get("http://127.0.0.1:9/").send().await.unwrap_err()
        });
        assert!(err.is_builder(), "refused before connecting: {err:?}");
        assert!(client().is_ok());
    }

    /// Behaviour: two installs of one version (two launchers, or a startup check racing Settings > Updates) each
    /// extract into a folder of their own, so neither deletes nor overwrites what the other is extracting.
    /// Why: one shared `.staging-<version>` folder was wiped by the second install, at its start and at its end.
    #[test]
    fn installs_of_one_version_never_share_a_staging_folder() {
        let (sk, pk) = key();
        let root = tmp("staging-unique");
        let other = root.join(".staging-0.2.0");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("half"), b"another install's extraction").unwrap();
        install_version(&root, &sk, &pk, "0.2.0", b"v2");
        assert_eq!(current_version(&root).as_deref(), Some("0.2.0"));
        assert!(other.join("half").is_file(), "the other install's staging folder is left alone");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Every file and folder under `root`, by relative path, with its bytes (`None` for a folder).
    fn tree(root: &Path) -> std::collections::BTreeMap<String, Option<Vec<u8>>> {
        fn walk(root: &Path, dir: &Path, out: &mut std::collections::BTreeMap<String, Option<Vec<u8>>>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let path = e.path();
                let rel = path.strip_prefix(root).unwrap().to_string_lossy().into_owned();
                if path.is_dir() {
                    out.insert(rel, None);
                    walk(root, &path, out);
                } else {
                    out.insert(rel, Some(std::fs::read(&path).unwrap()));
                }
            }
        }
        let mut out = std::collections::BTreeMap::new();
        walk(root, root, &mut out);
        out
    }

    fn file_name(p: &Path) -> String {
        p.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    /// The real disk, except the steps chosen to fail.
    struct Flaky {
        fail_rename: fn(&Path) -> bool,
        fail_write: Option<&'static str>,
    }

    impl InstallFs for Flaky {
        fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            if (self.fail_rename)(from) {
                return Err(std::io::Error::other("injected failure"));
            }
            std::fs::rename(from, to)
        }

        fn write_state(&self, path: &Path, text: &str) -> Result<(), String> {
            if self.fail_write.is_some_and(|f| file_name(path) == f) {
                return Err(format!("{}: injected failure", path.display()));
            }
            crate::config::write_atomic(path, text)
        }
    }

    /// Behaviour: when any step of an install fails after the checks (the old copy of the version cannot be moved
    /// because a running engine locks it, the checked copy cannot be moved in, or any state file cannot be written),
    /// the install fails and the engine folder is byte-identical to before: same versions, same `current`,
    /// `previous` and `unverified`, and no `.staging-*` or `.trash-*` folder.
    /// Why: a half-done install deleted the old copy of a version before the new one was in place, or switched
    /// `previous` without `current`, leaving a rollback target that was never the one the player ran.
    #[test]
    fn a_failed_install_step_leaves_the_engine_folder_byte_identical() {
        let (sk, pk) = key();
        let bytes = engine_zip(b"v2 checked");
        let offer = pick(&manifest(&sk, "0.2.0", &bytes), &target(), Some("0.1.0"), &pk).unwrap().unwrap();
        let never: fn(&Path) -> bool = |_| false;
        let old_copy: fn(&Path) -> bool = |from| file_name(from) == "0.2.0";
        let staging: fn(&Path) -> bool = |from| file_name(from).starts_with(".staging-");
        let failures = [
            ("locked old copy", old_copy, None, "0.2.0: in use, close the game and try again"),
            ("staging rename", staging, None, "0.2.0: injected failure"),
            ("previous", never, Some(PREVIOUS_FILE), "previous: injected failure"),
            ("unverified", never, Some(UNVERIFIED_FILE), "unverified: injected failure"),
            ("current", never, Some(CURRENT_FILE), "current: injected failure"),
        ];
        // Three starting points: one version; a proven update with a `previous`; and 0.2.0 already on disk but not
        // active (installed, then rolled back).
        let setups: [(&str, fn(&Path, &SigningKey, &str)); 3] = [
            ("fresh", |root, sk, pk| install_version(root, sk, pk, "0.1.0", b"v1")),
            ("with previous", |root, sk, pk| {
                install_version(root, sk, pk, "0.1.0", b"v1");
                install_version(root, sk, pk, "0.1.5", b"v1.5");
                assert!(record_engine_boot_ok(root));
            }),
            ("old copy on disk", |root, sk, pk| {
                install_version(root, sk, pk, "0.1.0", b"v1");
                install_version(root, sk, pk, "0.2.0", b"v2 first");
                rollback_engine(root).unwrap();
            }),
        ];
        let mut ran = 0;
        for (setup, prepare) in setups {
            for (step, fail_rename, fail_write, error) in failures {
                let root = tmp("failed-step");
                prepare(&root, &sk, &pk);
                if step == "locked old copy" && !root.join("0.2.0").exists() {
                    continue;
                }
                let before = tree(&root);
                let err = install_with(&Flaky { fail_rename, fail_write }, &root, &offer, &target(), &pk, &bytes)
                    .expect_err(&format!("{setup} / {step}"));
                assert!(err.ends_with(error), "{setup} / {step}: {err}");
                let after = tree(&root);
                assert!(
                    after.keys().all(|k| !k.starts_with(".staging-") && !k.starts_with(".trash-")),
                    "{setup} / {step}: {after:?}"
                );
                assert!(after == before, "{setup} / {step}: the tree changed");
                let _ = std::fs::remove_dir_all(&root);
                ran += 1;
            }
            // The same disk with nothing failing installs.
            let root = tmp("failed-step-control");
            prepare(&root, &sk, &pk);
            let before = tree(&root);
            let fine = Flaky { fail_rename: never, fail_write: None };
            install_with(&fine, &root, &offer, &target(), &pk, &bytes).unwrap();
            assert_eq!(current_version(&root).as_deref(), Some("0.2.0"), "{setup}");
            assert_eq!(std::fs::read(root.join("0.2.0").join(&binary_names()[0])).unwrap(), b"v2 checked");
            assert!(tree(&root) != before && tree(&root).keys().all(|k| !k.starts_with('.')), "{setup}");
            let _ = std::fs::remove_dir_all(&root);
        }
        assert_eq!(ran, 13, "every failure in every starting point, but a lock where no old copy is on disk");
    }

    /// The real disk, but the next `held` renames fail the way a file an antivirus is scanning does; the waits
    /// between tries are recorded, not slept.
    struct Scanned {
        held: std::cell::Cell<u32>,
        waits: std::cell::RefCell<Vec<Duration>>,
    }

    impl Scanned {
        fn holding(held: u32) -> Scanned {
            Scanned { held: std::cell::Cell::new(held), waits: Default::default() }
        }
    }

    impl InstallFs for Scanned {
        fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            if self.held.get() > 0 {
                self.held.set(self.held.get() - 1);
                return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
            }
            std::fs::rename(from, to)
        }

        fn write_state(&self, path: &Path, text: &str) -> Result<(), String> {
            crate::config::write_atomic(path, text)
        }

        fn pause(&self, delay: Duration) {
            self.waits.borrow_mut().push(delay);
        }
    }

    /// Behaviour: an engine swap whose rename is refused for a moment ("access denied" while an antivirus scans the
    /// new folder) waits and tries again with a growing delay, and installs; a hold longer than every try fails the
    /// install with the engine folder byte-identical to before.
    /// Why: Windows Defender scans every extracted engine, so the first rename of a fresh install often fails;
    /// without a retry, updates on Windows failed at random.
    #[test]
    fn an_engine_swap_waits_out_a_short_antivirus_hold() {
        let (sk, pk) = key();
        let bytes = engine_zip(b"v2");
        let offer = pick(&manifest(&sk, "0.2.0", &bytes), &target(), Some("0.1.0"), &pk).unwrap().unwrap();

        let root = tmp("antivirus");
        let fs = Scanned::holding(3);
        install_with(&fs, &root, &offer, &target(), &pk, &bytes).expect("the install waits the hold out");
        assert_eq!(current_version(&root).as_deref(), Some("0.2.0"));
        assert_eq!(std::fs::read(root.join("0.2.0").join(&binary_names()[0])).unwrap(), b"v2");
        assert_eq!(*fs.waits.borrow(), crate::config::LOCK_BACKOFF[..3], "the delay grows between tries");
        let _ = std::fs::remove_dir_all(&root);

        let root = tmp("antivirus-long");
        install_version(&root, &sk, &pk, "0.1.0", b"v1");
        let before = tree(&root);
        let fs = Scanned::holding(u32::MAX);
        assert!(install_with(&fs, &root, &offer, &target(), &pk, &bytes).is_err());
        assert_eq!(fs.waits.borrow().len(), crate::config::LOCK_BACKOFF.len(), "a bounded number of tries");
        assert!(tree(&root) == before, "a failed swap leaves the folder as it was");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A zip holding the engine program with the Unix mode `mode` (none: what a zip made on Windows has) and a data
    /// file with mode 0644.
    fn engine_zip_with_mode(tag: &[u8], mode: Option<u32>) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            let program = match mode {
                Some(m) => stored.unix_permissions(m),
                None => stored,
            };
            zip.start_file(binary_names()[0].as_str(), program).unwrap();
            std::io::Write::write_all(&mut zip, tag).unwrap();
            zip.start_file("data.txt", stored.unix_permissions(0o644)).unwrap();
            std::io::Write::write_all(&mut zip, b"data").unwrap();
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    /// Behaviour: after an install the engine program is executable (mode 0755) whatever mode the zip stored for
    /// it (0644, 0600, or none at all); other files keep their own mode, never more than 0755.
    /// Why: a release zipped on Windows, or by a tool that drops Unix modes, installed an engine that could not
    /// start ("permission denied") on macOS and Linux.
    #[cfg(unix)]
    #[test]
    fn the_engine_program_is_executable_whatever_mode_the_zip_stored() {
        use std::os::unix::fs::PermissionsExt;
        let (sk, pk) = key();
        for mode in [Some(0o644), Some(0o600), None, Some(0o755)] {
            let root = tmp("exec-bit");
            let bytes = engine_zip_with_mode(b"v2", mode);
            let o = pick(&manifest(&sk, "0.2.0", &bytes), &target(), None, &pk).unwrap().unwrap();
            install(&root, &o, &target(), &pk, &bytes).unwrap();
            let program = current_binary(&root).expect("the program is installed");
            let got = std::fs::metadata(&program).unwrap().permissions().mode() & 0o777;
            assert_eq!(got, 0o755, "zip mode {mode:?}");
            let data = std::fs::metadata(root.join("0.2.0").join("data.txt")).unwrap().permissions().mode() & 0o777;
            assert_eq!(data, 0o644, "zip mode {mode:?}: other files are not made executable");
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    /// Behaviour: an active engine whose program is missing or no longer has the bytes its install recorded is
    /// damaged: the update check compares releases as if none were installed, so the same signed release is
    /// offered again, and installing it puts a checked copy back in place (same version, still active). An intact
    /// engine is up to date for its own release, which then changes nothing.
    /// Why: a damaged engine (a crash mid-write, a disk error, a cleaner tool) was "up to date" forever, and
    /// reinstalling its version was a no-op, so the player had no way to repair it from the launcher.
    #[test]
    fn a_damaged_active_engine_is_offered_again_and_repaired() {
        let (sk, pk) = key();
        let root = tmp("repair");
        let bytes = engine_zip(b"v2 good");
        let m = manifest(&sk, "0.2.0", &bytes);
        let o = pick(&m, &target(), None, &pk).unwrap().unwrap();
        install(&root, &o, &target(), &pk, &bytes).unwrap();
        assert!(active_engine_intact(&root));
        let from = version_to_update_from(&root, None);
        assert_eq!(from.as_deref(), Some("0.2.0"));
        assert_eq!(pick(&m, &target(), from.as_deref(), &pk).unwrap(), None, "intact: up to date");
        let program = root.join("0.2.0").join(&binary_names()[0]);
        let same = tree(&root);
        install(&root, &o, &target(), &pk, &bytes).unwrap();
        assert!(tree(&root) == same, "reinstalling an intact active version changes nothing");

        for damage in ["bytes changed", "program deleted"] {
            if damage == "program deleted" {
                std::fs::remove_file(&program).unwrap();
            } else {
                std::fs::write(&program, b"v2 flipped").unwrap();
            }
            assert!(!active_engine_intact(&root), "{damage}");
            let from = version_to_update_from(&root, Some("0.2.0".into()));
            assert_eq!(from, None, "{damage}: a damaged engine compares as none installed");
            let again = pick(&m, &target(), from.as_deref(), &pk).unwrap().expect("its release is offered again");
            install(&root, &again, &target(), &pk, &bytes).expect("the repair installs");
            assert_eq!(std::fs::read(&program).unwrap(), b"v2 good", "{damage}");
            assert_eq!(current_version(&root).as_deref(), Some("0.2.0"));
            assert!(active_engine_intact(&root), "{damage}");
            assert!(tree(&root).keys().all(|k| !k.starts_with('.')), "{damage}: nothing left over");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Behaviour: the download address is not what the launcher trusts: an offer pointing at any https host
    /// (`attacker.invalid`) is offered, and only the signed bytes install from it. An address with a user name or
    /// password, or one that is not an https address at all, is refused.
    /// Why: the signed digest is checked before anything is written, so the host cannot change what runs; a user
    /// name or password in the address would be sent to whatever host it names.
    #[test]
    fn the_download_host_is_not_trusted_and_credentials_in_it_are_refused() {
        let (sk, pk) = key();
        let bytes = engine_zip(b"v2");
        let mut m = manifest(&sk, "0.2.0", &bytes);
        let at = |m: &mut EngineManifest, url: &str| {
            m.platforms.get_mut(&target()).unwrap().url = url.into();
            pick(m, &target(), Some("0.1.0"), &pk)
        };
        let offer = at(&mut m, "https://attacker.invalid/e.zip").unwrap().unwrap();
        assert_eq!(offer.url, "https://attacker.invalid/e.zip");
        let root = tmp("foreign-host");
        let err = install(&root, &offer, &target(), &pk, &engine_zip(b"evil")).unwrap_err();
        assert!(err.starts_with("the download's SHA-256 is "), "{err}");
        assert!(tree(&root).is_empty(), "nothing is written for other bytes");
        install(&root, &offer, &target(), &pk, &bytes).expect("the signed bytes install from any host");
        let _ = std::fs::remove_dir_all(&root);

        for url in ["https://user@dl.example/e.zip", "https://user:pw@dl.example/e.zip", "https://:pw@dl.example/e.zip"]
        {
            let why = "the update's download address must not carry a user name or password";
            assert_eq!(at(&mut m, url), Err(why.into()), "{url}");
        }
        for url in ["dl.example/e.zip", "https//dl.example/e.zip", "https://", "https://dl example/e.zip"] {
            assert_eq!(at(&mut m, url), Err("the update's download address is not an address".into()), "{url}");
        }
        for url in ["ftp://dl.example/e.zip", "file:///etc/passwd", "javascript:alert(1)"] {
            assert_eq!(at(&mut m, url), Err("the update's download address must be https".into()), "{url}");
        }
    }

    /// Behaviour: `pnpm tauri build` makes the signed updater bundles (`.app.tar.gz` and the zipped Windows
    /// installers, each with its `.sig`) that the launcher's own update downloads.
    /// Why: without them a release publishes nothing the updater can install.
    #[test]
    fn release_bundles_carry_the_updater_artifacts() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["bundle"]["createUpdaterArtifacts"], serde_json::json!(true));
    }

    /// Standard base64 (with padding), enough to read a minisign key.
    fn base64_decode(text: &str) -> Vec<u8> {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = Vec::new();
        let (mut acc, mut bits) = (0u32, 0u32);
        for c in text.trim().bytes().take_while(|&c| c != b'=') {
            let v = ALPHABET.iter().position(|&a| a == c).expect("a base64 digit") as u32;
            acc = (acc << 6) | v;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits) as u8);
                acc &= (1 << bits) - 1;
            }
        }
        out
    }

    /// Behaviour: the bundle is "Avenue 4 Launcher" (`dev.avenue4.launcher`) everywhere a player or an OS sees it:
    /// the product name, the window title, the macOS link registration, the copyright and publisher lines, and
    /// the updater key the bundle ships with.
    /// Why: the old `dev.avenue.launcher` identifier belongs to another project's namespace, and an empty updater
    /// key ships a launcher that can never update itself.
    #[test]
    fn the_bundle_is_branded_avenue_4_with_the_release_updater_key() {
        let conf_text = include_str!("../tauri.conf.json");
        let plist = include_str!("../Info.plist");
        let nsis = include_str!("../windows/installer-hooks.nsh");
        let conf: serde_json::Value = serde_json::from_str(conf_text).unwrap();
        assert_eq!(conf["identifier"], "dev.avenue4.launcher");
        assert_eq!(conf["productName"], "Avenue 4 Launcher");
        assert_eq!(conf["app"]["windows"][0]["title"], conf["productName"]);
        assert_eq!(conf["bundle"]["copyright"], "Copyright (c) 2026 Avenue 4 Contributors (GPL-3.0)");
        assert_eq!(conf["bundle"]["publisher"], "Avenue 4 Contributors");
        assert_eq!(conf["plugins"]["updater"]["pubkey"], RELEASE_UPDATER_PUBKEY);
        assert_eq!(
            RELEASE_UPDATER_PUBKEY,
            "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDRGQjA2REZEMTA2NEM4RjgKUldUNHlHUVEvVzJ3VHpwN3pTWGFzVk\
             E3cTRsakpuSzc5NkpKYSswU28zN1JZbWl5UGxWaVBuakgK"
        );
        assert!(plist.contains("<string>dev.avenue4.launcher.install-link</string>"), "{plist}");
        assert!(include_str!("../../index.html").contains("<title>Avenue 4 Launcher</title>"));
        assert_eq!(
            launcher_too_old("0.3.0"),
            "Update the Launcher first: this engine needs Avenue 4 Launcher 0.3.0 or newer"
        );
        for (name, text) in [("tauri.conf.json", conf_text), ("Info.plist", plist), ("installer-hooks.nsh", nsis)] {
            assert!(!text.contains("dev.avenue.launcher"), "{name} still names the old identifier");
        }
    }

    /// Behaviour: the release updater key is a minisign Ed25519 public key (key id `4FB06DFD1064C8F8`) whose
    /// 32 key bytes are a valid Ed25519 point, and it is the key the updater checks bundles with unless the build
    /// sets its own.
    /// Why: a key that does not decode makes every launcher update fail its signature check.
    #[test]
    fn the_release_updater_key_is_a_minisign_ed25519_public_key() {
        let text = String::from_utf8(base64_decode(RELEASE_UPDATER_PUBKEY)).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("untrusted comment: minisign public key: 4FB06DFD1064C8F8"));
        let key = base64_decode(lines.next().unwrap());
        assert_eq!(lines.next(), None);
        assert_eq!(key.len(), 42);
        assert_eq!(&key[..2], b"Ed");
        assert_eq!(format!("{:016X}", u64::from_le_bytes(key[2..10].try_into().unwrap())), "4FB06DFD1064C8F8");
        assert!(VerifyingKey::from_bytes(&key[10..].try_into().unwrap()).is_ok());
        match UPDATER_PUBKEY.map(str::trim).filter(|k| !k.is_empty()) {
            Some(build_key) => assert_eq!(updater_pubkey(), build_key),
            None => assert_eq!(updater_pubkey(), RELEASE_UPDATER_PUBKEY),
        }
    }
}
