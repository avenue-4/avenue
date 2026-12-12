//! Automatic and confirmed updates of the installed mods and of the engine, and the check the launcher runs at
//! start (the startup update dialog shows what it finds).
//!
//! **Mods.** [`plan_mod_updates`] sorts every installed `.citymod` whose registry release is newer into three
//! groups:
//! - `auto_eligible`: may update on its own when the player turned automatic mod updates on. Only when nothing
//!   about the mod changes for the player: no new capability, the same mod API line, no breaking change (a new
//!   major version, or saves that stop opening without the mod), not native code, verified when the player asked
//!   for verified mods only, and not pinned;
//! - `needs_confirmation`: newer, but the player must say yes in the startup dialog, with each reason;
//! - `skipped`: pinned, withdrawn by the registry, needing a mod API this engine does not serve, or a version the
//!   player chose to skip.
//!
//! The listing is only a hint: [`apply_mod_update`] checks the downloaded package itself (SHA-256, the listed id
//! and version, then its own capabilities, API line and kind) before anything is written, and a silent update
//! whose package asks for more than the installed version is never installed (it goes to the dialog instead). A
//! failed download or check leaves the installed package untouched. The player's choices (`choices.toml`) and
//! the mod's settings are never touched; the confirmation of the old version carries over to the new one in
//! every profile that had it, because the new version asks for nothing more (or the player just said yes to
//! exactly what it asks for).
//!
//! **Engine.** [`engine_decision`] installs a signed release on its own only when the player turned automatic
//! engine updates on, the release has no breaking change, keeps the mod API line, asks for no capability, suits
//! this launcher, and the game is not running. Anything else waits for the dialog.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::Updates;
use crate::launch::{UpdateKind, UpdateLock};
use crate::mods::{self, Manifest, Origin, Source};
use crate::registry::{self, WireMod};
use crate::revocation::{self, Revoked};
use crate::updates::{self, EngineBreak, EngineGate, EngineOffer};

// --- Installed mods --------------------------------------------------------------------------------------------

/// An installed `.citymod` a registry release can replace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledMod {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api: String,
    pub kind: String,
    pub capabilities: BTreeSet<String>,
    pub breaks_original_saves: bool,
    pub consent_key: String,
    pub trust_key: String,
    pub path: PathBuf,
    /// Who installed the package: only one the registry installed ([`mods::Origin::from_registry`]) is ever
    /// replaced by a registry release.
    pub origin: Origin,
}

impl InstalledMod {
    pub fn from_manifest(m: &Manifest, path: PathBuf, origin: Origin) -> Self {
        InstalledMod {
            id: m.id.clone(),
            name: m.name.clone(),
            version: m.version.clone(),
            api: m.api.clone(),
            kind: m.kind.clone(),
            capabilities: m.capabilities.iter().flatten().cloned().collect(),
            breaks_original_saves: m.breaks_original_saves,
            consent_key: m.consent_key.clone(),
            trust_key: m.trust_key(),
            path,
            origin,
        }
    }
}

/// The packages of the mods folder, as the engine sees them. Mods built into the engine update with the engine.
pub fn installed_mods(repo: Option<&Path>, mods_dir: &Path, settings_dir: &Path) -> Vec<InstalledMod> {
    mods::list(repo, mods_dir, settings_dir, true)
        .mods
        .into_iter()
        .filter_map(|m| match &m.source {
            Source::Archive { path } => Some(InstalledMod::from_manifest(&m.manifest, PathBuf::from(path), m.origin)),
            Source::Linked { .. } => None,
        })
        .collect()
}

// --- The plan --------------------------------------------------------------------------------------------------

/// Why a mod update waits for the player's yes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ConfirmReason {
    /// Automatic mod updates are off.
    AutoUpdateDisabled,
    /// The new version may touch more than the installed one.
    NewCapabilities { capabilities: Vec<String> },
    /// The new version is written for another mod API line.
    ApiLineChanged { from: String, to: String },
    /// The Avenue team has not reviewed the new version (and the player wants verified mods only).
    UnverifiedMod,
    /// Native code: its trust is given per version.
    NativeMod,
    /// A new major version, or cities saved with it no longer open without it.
    BreakingChange { detail: String },
}

/// Why a newer release is not offered.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SkipReason {
    /// The player pinned the mod's version.
    Pinned,
    /// The registry withdrew the release.
    Revoked { reason: String },
    /// The release needs a mod API this engine does not serve.
    IncompatibleApi { required: String, supported: Vec<String> },
    /// The player chose to skip this version.
    SkippedVersion,
}

/// One newer release of an installed mod.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModUpdate {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub summary: String,
    pub from_version: String,
    pub to_version: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub verified: bool,
    pub kind: String,
    pub api_from: String,
    pub api_to: String,
    /// What the new version may touch, per the registry; `None` when the registry does not say (the package is
    /// read before anything is installed).
    pub capabilities: Option<Vec<String>>,
    /// Capabilities the new version adds to the installed one's (empty when unknown).
    pub added_capabilities: Vec<String>,
    /// Why the update waits for the player; empty for an automatic one.
    pub reasons: Vec<ConfirmReason>,
}

/// A newer release that is not offered, and why.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SkippedUpdate {
    pub id: String,
    pub name: String,
    pub from_version: String,
    pub to_version: String,
    pub reason: SkipReason,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModUpdatePlan {
    pub auto_eligible: Vec<ModUpdate>,
    pub needs_confirmation: Vec<ModUpdate>,
    pub skipped: Vec<SkippedUpdate>,
}

impl ModUpdatePlan {
    /// The update of `id` that is offered (automatic or waiting for the player).
    pub fn offered(&self, id: &str) -> Option<&ModUpdate> {
        self.auto_eligible.iter().chain(&self.needs_confirmation).find(|u| u.id == id)
    }
}

fn parse_version(v: &str) -> Option<semver::Version> {
    semver::Version::parse(v.trim()).ok()
}

/// A semver-breaking step: another major version, or another minor version below 1.0.
pub fn is_breaking_bump(from: &str, to: &str) -> bool {
    match (parse_version(from), parse_version(to)) {
        (Some(a), Some(b)) => a.major != b.major || (a.major == 0 && a.minor != b.minor),
        _ => false,
    }
}

fn added(new: &[String], old: &BTreeSet<String>) -> Vec<String> {
    let new: BTreeSet<&String> = new.iter().filter(|c| !c.trim().is_empty()).collect();
    new.into_iter().filter(|c| !old.contains(*c)).cloned().collect()
}

/// Sorts every mod the registry installed with a newer release in `listing` (matched by mod id); local packages
/// and linked mods are left out. `served_api` is the mod API
/// lines the engine serves (`mods::SERVED_API`); `revoked` the registry's withdrawn releases.
pub fn plan_mod_updates(
    installed: &[InstalledMod],
    listing: &[WireMod],
    revoked: &[Revoked],
    prefs: &Updates,
    served_api: &[&str],
) -> ModUpdatePlan {
    let mut plan = ModUpdatePlan::default();
    for inst in installed {
        // Only what the registry installed is updated from it: a package the player put in the folder by hand (or a
        // mod linked from the repository) shares nothing with a listing of the same id but the id.
        if !inst.origin.from_registry() {
            continue;
        }
        let Some(w) = listing.iter().find(|w| w.id == inst.id) else { continue };
        let (Some(have), Some(offered)) = (parse_version(&inst.version), parse_version(&w.latest_version)) else {
            continue;
        };
        if offered <= have {
            continue;
        }
        let sha256 = w.sha256.trim().to_ascii_lowercase();
        let to = offered.to_string();
        let api_to = w.api.trim().to_owned();
        let skip = |reason| SkippedUpdate {
            id: inst.id.clone(),
            name: inst.name.clone(),
            from_version: inst.version.clone(),
            to_version: to.clone(),
            reason,
        };
        if prefs.pinned_mods.contains(&inst.id) {
            plan.skipped.push(skip(SkipReason::Pinned));
            continue;
        }
        if let Some(r) = revoked.iter().find(|r| r.matches(&inst.id, &to, Some(&sha256))) {
            let reason = if r.reason.trim().is_empty() { "withdrawn by the registry".into() } else { r.reason.clone() };
            plan.skipped.push(skip(SkipReason::Revoked { reason }));
            continue;
        }
        if !served_api.contains(&api_to.as_str()) {
            let supported = served_api.iter().map(|s| (*s).to_owned()).collect();
            plan.skipped.push(skip(SkipReason::IncompatibleApi { required: api_to, supported }));
            continue;
        }
        if prefs.skipped_mod_versions.get(&inst.id).and_then(|v| parse_version(v)) == Some(offered.clone()) {
            plan.skipped.push(skip(SkipReason::SkippedVersion));
            continue;
        }
        let added_capabilities = w.capabilities.as_deref().map(|c| added(c, &inst.capabilities)).unwrap_or_default();
        let mut reasons = Vec::new();
        if !prefs.auto_update_mods {
            reasons.push(ConfirmReason::AutoUpdateDisabled);
        }
        if !added_capabilities.is_empty() {
            reasons.push(ConfirmReason::NewCapabilities { capabilities: added_capabilities.clone() });
        }
        if api_to != inst.api.trim() {
            reasons.push(ConfirmReason::ApiLineChanged { from: inst.api.trim().to_owned(), to: api_to.clone() });
        }
        if prefs.auto_update_mods_verified_only && !w.is_verified() {
            reasons.push(ConfirmReason::UnverifiedMod);
        }
        if w.kind == "native" || inst.kind == "native" {
            reasons.push(ConfirmReason::NativeMod);
        }
        if is_breaking_bump(&inst.version, &to) {
            reasons.push(ConfirmReason::BreakingChange { detail: format!("new major version {to}") });
        }
        if w.breaks_original_saves == Some(true) && !inst.breaks_original_saves {
            reasons.push(ConfirmReason::BreakingChange {
                detail: "cities saved with this version no longer open without it".into(),
            });
        }
        let update = ModUpdate {
            id: inst.id.clone(),
            slug: w.slug.clone(),
            name: if w.name.trim().is_empty() { inst.name.clone() } else { w.name.clone() },
            summary: w.summary.clone(),
            from_version: inst.version.clone(),
            to_version: to,
            sha256,
            size_bytes: w.size_bytes,
            verified: w.is_verified(),
            kind: if w.kind.trim().is_empty() { inst.kind.clone() } else { w.kind.clone() },
            api_from: inst.api.clone(),
            api_to,
            capabilities: w.capabilities.clone(),
            added_capabilities,
            reasons,
        };
        if update.reasons.is_empty() {
            plan.auto_eligible.push(update);
        } else {
            plan.needs_confirmation.push(update);
        }
    }
    plan
}

// --- Applying one mod update -----------------------------------------------------------------------------------

/// How an update was decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyMode {
    /// On its own, at start: the package must ask for nothing the installed version did not.
    Silent,
    /// The player said yes in the startup dialog to what the listing showed.
    Confirmed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyError {
    /// The package itself needs the player's yes; nothing was written.
    NeedsConfirmation(Vec<ConfirmReason>),
    /// A download, digest, identity or disk failure; nothing was written.
    Failed(String),
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApplyError::NeedsConfirmation(_) => f.write_str("the update needs your confirmation"),
            ApplyError::Failed(e) => f.write_str(e),
        }
    }
}

/// A mod update that was installed.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppliedMod {
    pub id: String,
    pub name: String,
    pub from_version: String,
    pub to_version: String,
    pub path: String,
    pub sha256: String,
    /// The player's confirmation carried over to the new version (else the Mods page asks again).
    pub consent_carried: bool,
}

/// What the package asks for beyond the installed version: new capabilities, another API line, native code,
/// a breaking change.
fn package_reasons(pkg: &Manifest, inst: &InstalledMod) -> Vec<ConfirmReason> {
    let mut reasons = Vec::new();
    let caps = added(pkg.capabilities.as_deref().unwrap_or_default(), &inst.capabilities);
    if !caps.is_empty() {
        reasons.push(ConfirmReason::NewCapabilities { capabilities: caps });
    }
    if pkg.api.trim() != inst.api.trim() {
        reasons.push(ConfirmReason::ApiLineChanged { from: inst.api.clone(), to: pkg.api.clone() });
    }
    if pkg.kind == "native" || inst.kind == "native" {
        reasons.push(ConfirmReason::NativeMod);
    }
    if is_breaking_bump(&inst.version, &pkg.version) {
        reasons.push(ConfirmReason::BreakingChange { detail: format!("new major version {}", pkg.version) });
    }
    if pkg.breaks_original_saves && !inst.breaks_original_saves {
        reasons.push(ConfirmReason::BreakingChange {
            detail: "cities saved with this version no longer open without it".into(),
        });
    }
    reasons
}

/// Installs a downloaded release of an installed mod the registry installed (a local package is refused).
///
/// In order, with nothing written until every check passes: the release is not withdrawn; the bytes have the
/// listed SHA-256 (and the `X-Avenue-SHA256` header agrees); the package names the listed id and version; then
/// - [`ApplyMode::Silent`]: the package asks for nothing more than the installed version (capabilities, API line,
///   kind, saves), else [`ApplyError::NeedsConfirmation`];
/// - [`ApplyMode::Confirmed`]: when the registry listed the capabilities the player saw, the package asks for no
///   capability beyond those.
///
/// The package then replaces the installed one with one rename (`registry::verify_and_install`). In each of
/// `settings_dirs` (one per profile) that confirmed the installed version, the confirmation is recorded for the
/// new one; a native mod's trust carries over only on a confirmed update. `choices.toml` and the mod's settings
/// file are not touched.
#[allow(clippy::too_many_arguments)]
pub fn apply_mod_update(
    bytes: &[u8],
    header_sha256: Option<&str>,
    update: &ModUpdate,
    installed: &InstalledMod,
    mods_dir: &Path,
    settings_dirs: &[PathBuf],
    revoked: &[Revoked],
    mode: ApplyMode,
) -> Result<AppliedMod, ApplyError> {
    let fail = ApplyError::Failed;
    if update.id != installed.id {
        return Err(fail(format!("the update is for {}, not {}", update.id, installed.id)));
    }
    if !installed.origin.from_registry() {
        return Err(fail(format!(
            "{} is a local package, not one the registry installed: it is never replaced by an update",
            installed.id
        )));
    }
    revocation::refuse_if_revoked(revoked, &update.id, &update.to_version, Some(&update.sha256)).map_err(fail)?;
    let listing = registry::Listing { id: &update.id, version: &update.to_version };
    let pkg = registry::inspect_package(bytes, &update.sha256, header_sha256, listing).map_err(fail)?;
    let reasons = package_reasons(&pkg, installed);
    let carry = match mode {
        ApplyMode::Silent => {
            if !reasons.is_empty() {
                return Err(ApplyError::NeedsConfirmation(reasons));
            }
            true
        }
        ApplyMode::Confirmed => match &update.capabilities {
            Some(shown) => {
                let shown: BTreeSet<String> =
                    shown.iter().cloned().chain(installed.capabilities.iter().cloned()).collect();
                let beyond = added(pkg.capabilities.as_deref().unwrap_or_default(), &shown);
                if !beyond.is_empty() {
                    return Err(fail(format!(
                        "{} {} asks for capabilities the registry did not list ({}); nothing was installed",
                        update.id,
                        update.to_version,
                        beyond.join(", ")
                    )));
                }
                true
            }
            // The player could not see the permissions: the Mods page asks for them after the update.
            None => false,
        },
    };
    let (manifest, pkg_installed) =
        registry::verify_and_install(bytes, &update.sha256, header_sha256, listing, mods_dir).map_err(fail)?;
    // Without the record the package only loses its verified badge (it counts as a local file), never more.
    let _ = mods::record_origin(mods_dir, &manifest, &pkg_installed.sha256, pkg_installed.size_bytes, update.verified);
    let mut consent_carried = false;
    if carry {
        for dir in settings_dirs {
            if mods::load_consent(dir).is_some_and(|keys| keys.contains(&installed.consent_key)) {
                consent_carried |= mods::grant_consent(dir, &manifest.consent_key).is_ok();
            }
            if mode == ApplyMode::Confirmed && manifest.kind == "native" {
                let _ = mods::update_choices(dir, |c| {
                    c.trusted.contains(&installed.trust_key) && c.trusted.insert(manifest.trust_key())
                });
            }
        }
    }
    Ok(AppliedMod {
        id: manifest.id,
        name: manifest.name,
        from_version: installed.version.clone(),
        to_version: manifest.version,
        path: pkg_installed.path,
        sha256: pkg_installed.sha256,
        consent_carried,
    })
}

/// One update the player asked for, or the startup check tried, that did not go through.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateFailure {
    /// `engine`, `launcher` or `mod`.
    pub part: String,
    /// The mod id, for a mod.
    pub id: Option<String>,
    pub error: String,
}

impl UpdateFailure {
    fn of(part: &str, id: Option<&str>, error: impl Into<String>) -> Self {
        UpdateFailure { part: part.into(), id: id.map(str::to_owned), error: error.into() }
    }
}

/// What applying a list of mod updates did.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModApplyReport {
    pub applied: Vec<AppliedMod>,
    /// Silent updates whose package turned out to need the player (moved to the dialog).
    pub deferred: Vec<ModUpdate>,
    pub failed: Vec<UpdateFailure>,
}

/// Downloads and applies each update (in `mode`) from the registry at `base`.
pub async fn apply_mod_updates(
    base: &str,
    updates: &[ModUpdate],
    installed: &[InstalledMod],
    mods_dir: &Path,
    settings_dirs: &[PathBuf],
    revoked: &[Revoked],
    mode: ApplyMode,
) -> ModApplyReport {
    let mut report = ModApplyReport::default();
    for u in updates {
        let Some(inst) = installed.iter().find(|i| i.id == u.id) else {
            report.failed.push(UpdateFailure::of("mod", Some(&u.id), "the mod is no longer installed"));
            continue;
        };
        let (bytes, header) = match registry::download(base, &u.slug, &u.to_version).await {
            Ok(d) => d,
            Err(e) => {
                report.failed.push(UpdateFailure::of("mod", Some(&u.id), e));
                continue;
            }
        };
        match apply_mod_update(&bytes, header.as_deref(), u, inst, mods_dir, settings_dirs, revoked, mode) {
            Ok(a) => report.applied.push(a),
            Err(ApplyError::NeedsConfirmation(reasons)) => {
                let mut u = u.clone();
                for r in reasons {
                    if !u.reasons.contains(&r) {
                        u.reasons.push(r);
                    }
                }
                if let Some(caps) = u.reasons.iter().find_map(|r| match r {
                    ConfirmReason::NewCapabilities { capabilities } => Some(capabilities.clone()),
                    _ => None,
                }) {
                    u.added_capabilities = caps;
                }
                report.deferred.push(u);
            }
            Err(ApplyError::Failed(e)) => report.failed.push(UpdateFailure::of("mod", Some(&u.id), e)),
        }
    }
    report
}

// --- The engine ------------------------------------------------------------------------------------------------

/// What the startup check does with an engine offer.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum EngineDecision {
    /// No newer signed release.
    UpToDate,
    /// The player skipped this version.
    Skipped,
    /// Installed without asking.
    AutoInstall,
    /// Shown in the startup dialog.
    Ask,
}

pub fn engine_decision(
    offer: Option<&EngineOffer>,
    gate: &EngineGate,
    prefs: &Updates,
    game_running: bool,
) -> EngineDecision {
    let Some(offer) = offer else { return EngineDecision::UpToDate };
    let skipped = prefs.skipped_engine_version.as_deref().and_then(parse_version);
    if skipped.is_some() && skipped == parse_version(&offer.version) {
        return EngineDecision::Skipped;
    }
    if prefs.auto_update_engine && gate.silent_ok() && !game_running {
        EngineDecision::AutoInstall
    } else {
        EngineDecision::Ask
    }
}

/// An engine release as the dialog shows it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EngineUpdateInfo {
    pub version: String,
    pub notes: String,
    pub size: u64,
    pub mod_api_line: Option<String>,
    pub min_launcher_version: Option<String>,
    pub breaking_changes: Vec<String>,
    pub required_capabilities: Vec<String>,
}

impl From<&EngineOffer> for EngineUpdateInfo {
    fn from(o: &EngineOffer) -> Self {
        EngineUpdateInfo {
            version: o.version.clone(),
            notes: o.notes.clone(),
            size: o.size,
            mod_api_line: o.gate.mod_api_line.clone(),
            min_launcher_version: o.gate.min_launcher_version.clone(),
            breaking_changes: o.gate.breaking_changes.clone(),
            required_capabilities: o.gate.required_capabilities.clone(),
        }
    }
}

/// A launcher release as the dialog shows it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LauncherUpdateInfo {
    pub version: String,
    pub current_version: String,
    pub notes: String,
}

/// An engine install: the version now active and the versions removed.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EngineInstalled {
    pub version: String,
    pub removed: Vec<String>,
    /// The release's notes (what changed), for the "the engine was updated" notice; empty when it has none.
    #[serde(default)]
    pub notes: String,
}

/// Downloads, checks and installs `offer` into `root`; with `keep_two`, then keeps only the active and the
/// previous version. Refused while the game runs, before the download and again right before the swap
/// ([`install_downloaded`]).
pub async fn install_engine_offer(
    root: &Path,
    offer: &EngineOffer,
    pubkey_hex: &str,
    keep_two: bool,
    lock: &UpdateLock,
) -> Result<EngineInstalled, String> {
    install_engine_offer_reporting(root, offer, pubkey_hex, keep_two, lock, |_| {}).await
}

/// [`install_engine_offer`], telling `progress` where the install is: the bytes of the archive received, then the
/// check and the swap.
pub async fn install_engine_offer_reporting(
    root: &Path,
    offer: &EngineOffer,
    pubkey_hex: &str,
    keep_two: bool,
    lock: &UpdateLock,
    mut progress: impl FnMut(EngineInstallProgress),
) -> Result<EngineInstalled, String> {
    if let Some(why) = updates::launcher_requirement(&offer.gate, updates::LAUNCHER_VERSION) {
        return Err(why);
    }
    if lock.game_running() {
        return Err(UpdateKind::Engine.refusal().into());
    }
    let total = offer.size;
    progress(EngineInstallProgress::Downloading { received: 0, total });
    // One event per percent at most: a chunk is a few kilobytes, and the window only draws a bar.
    let mut shown = 0u64;
    let bytes = updates::download_reporting(offer, |received| {
        let step = (total / 100).max(1);
        if received / step != shown / step || received == total {
            shown = received;
            progress(EngineInstallProgress::Downloading { received, total });
        }
    })
    .await?;
    progress(EngineInstallProgress::Installing);
    install_downloaded(root, offer, pubkey_hex, keep_two, bytes, lock).await
}

/// The release a first install puts in, whatever the update preferences say (automatic updates off, a skipped
/// version): without an engine nothing can be played. `current` is the version an update would start from
/// ([`updates::version_to_update_from`]), `None` when no intact engine is installed. An error says why there is
/// nothing to install, in words the window shows next to Retry.
pub fn first_install_offer(
    m: &updates::EngineManifest,
    target: &str,
    current: Option<&str>,
    pubkey_hex: &str,
) -> Result<EngineOffer, String> {
    if !m.platforms.contains_key(target) {
        return Err(format!("Avenue {} has no download for this computer ({target})", m.version.trim()));
    }
    updates::pick(m, target, current, pubkey_hex)?
        .ok_or_else(|| format!("Avenue {} is already installed", current.unwrap_or(m.version.trim())))
}

/// The engine version a first install compares against: the intact active engine in `root`, or none. Unlike the
/// update check, it never falls back to the engine version this launcher was built with: with an empty `Engine/`
/// folder there is no engine, whatever the build says, and every release is newer than nothing.
pub fn first_install_current(root: &Path) -> Option<String> {
    updates::version_to_update_from(root, None)
}

/// Where a first engine install is (`avenue://engine-install`).
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub enum EngineInstallProgress {
    /// The archive is downloading: `received` of `total` bytes (`total` is the signed size of the release).
    Downloading { received: u64, total: u64 },
    /// The archive is checked against its signature and swapped in.
    Installing,
}

/// Checks the downloaded `bytes` against `offer` and swaps them in. The files are claimed from `lock` first, as the
/// engine process is now (the game may have started during the download): refused while it runs, and no launch
/// starts until the swap is done.
pub async fn install_downloaded(
    root: &Path,
    offer: &EngineOffer,
    pubkey_hex: &str,
    keep_two: bool,
    bytes: Vec<u8>,
    lock: &UpdateLock,
) -> Result<EngineInstalled, String> {
    let turn = lock.begin_update(UpdateKind::Engine)?;
    let (root, o, key) = (root.to_path_buf(), offer.clone(), pubkey_hex.to_owned());
    tauri::async_runtime::spawn_blocking(move || -> Result<EngineInstalled, String> {
        let _turn = turn;
        updates::install(&root, &o, &updates::target(), &key, &bytes)?;
        let removed = if keep_two { updates::prune_inactive(&root) } else { Vec::new() };
        Ok(EngineInstalled { version: o.version.clone(), removed, notes: o.notes.clone() })
    })
    .await
    .map_err(|e| e.to_string())?
}

// --- The startup check -----------------------------------------------------------------------------------------

/// Everything the startup check reads, so it runs the same in the launcher and in tests.
#[derive(Debug, Clone)]
pub struct CheckInputs {
    pub prefs: Updates,
    /// The registry's base URL; `None` skips the mods.
    pub registry_base: Option<String>,
    /// The engine manifest URL and the release public key; `None` skips the engine.
    pub engine_source: Option<(String, String)>,
    /// `<data>/dev.avenue4.launcher/Engine`.
    pub engine_root: Option<PathBuf>,
    /// The engine version that runs now (installed by an update, else the repository's).
    pub current_engine: Option<String>,
    pub mods_dir: PathBuf,
    /// The settings folder of every profile with mods (where confirmations are carried over).
    pub settings_dirs: Vec<PathBuf>,
    /// Where the revocation list is cached (the engine's settings folder).
    pub revocation_dir: Option<PathBuf>,
    pub repo: Option<PathBuf>,
    pub game_running: bool,
    pub launcher_version: String,
    /// An engine release that may install on its own is held (in [`CheckState::engine_offer`]) and announced
    /// with [`StartupUpdateSummary::engine_auto_install`] instead of installed here, so the window installs it
    /// with its progress on the Play key.
    pub defer_engine_install: bool,
    /// No engine program is installed (nor configured, bundled or built): the first-run install owns the engine,
    /// with its own progress and Retry, so this check leaves it alone.
    pub engine_missing: bool,
}

/// What the startup check found and did. The window shows the startup dialog when `should_show_modal` is set.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StartupUpdateSummary {
    pub current_engine_version: Option<String>,
    pub engine_offer: Option<EngineUpdateInfo>,
    /// The engine release has breaking changes, another mod API line or new capabilities, or needs a newer
    /// launcher: it is never installed without the player.
    pub engine_needs_confirm: bool,
    pub engine_breaking_reasons: Vec<EngineBreak>,
    /// "Update the Launcher first", when this launcher is too old for the release.
    pub engine_blocked: Option<String>,
    pub launcher_offer: Option<LauncherUpdateInfo>,
    pub mod_plan: ModUpdatePlan,
    pub auto_applied_mods: Vec<AppliedMod>,
    pub auto_applied_engine: Option<String>,
    pub auto_applied_launcher: Option<String>,
    pub failures: Vec<UpdateFailure>,
    pub should_show_modal: bool,
    pub can_rollback_engine: bool,
    pub previous_engine_version: Option<String>,
    /// The engine release in `engine_offer` installs on its own ([`CheckInputs::defer_engine_install`]): the
    /// window runs `install_engine_update` now, without asking.
    pub engine_auto_install: bool,
    /// No engine is installed: the window installs one itself ([`CheckInputs::engine_missing`]), so no engine
    /// release is offered here.
    pub engine_missing: bool,
}

impl StartupUpdateSummary {
    /// The dialog opens when something waits for the player: an engine or launcher release, or a mod update.
    pub fn update_should_show_modal(&mut self) {
        self.should_show_modal = self.engine_offer.is_some()
            || self.launcher_offer.is_some()
            || !self.mod_plan.needs_confirmation.is_empty();
    }

    fn refresh_engine_status(&mut self, root: Option<&Path>) {
        if let Some(root) = root {
            let st = updates::engine_status(root);
            self.can_rollback_engine = st.can_rollback;
            self.previous_engine_version = st.previous_version;
            if st.current_version.is_some() {
                self.current_engine_version = st.current_version;
            }
        }
    }
}

/// What [`check_all`] keeps for the dialog's "Update now" and the Settings card: the engine offer it found (a
/// skipped version included) and the registry state.
#[derive(Debug, Clone, Default)]
pub struct CheckState {
    pub engine_offer: Option<EngineOffer>,
    pub revoked: Vec<Revoked>,
}

/// The startup check of the engine and the mods (the launcher's own update is checked by the Tauri plugin in
/// `lib.rs`). Installs what may install on its own, and sorts the rest for the dialog. Never fails: what could
/// not be checked or installed is listed in `failures`. An engine installed on its own takes its turn from `lock`,
/// and mods updated on their own claim the mods folder from it.
pub async fn check_all(inputs: &CheckInputs, lock: &UpdateLock) -> (StartupUpdateSummary, CheckState) {
    let mut summary = StartupUpdateSummary {
        current_engine_version: inputs.current_engine.clone(),
        engine_missing: inputs.engine_missing,
        ..Default::default()
    };
    let mut state = CheckState::default();
    let prefs = &inputs.prefs;

    // The engine (unless none is installed: the first-run install downloads it, with its own progress).
    if !inputs.engine_missing
        && let (Some((url, key)), Some(root)) = (&inputs.engine_source, &inputs.engine_root)
    {
        match updates::fetch_manifest(url).await.and_then(|m| {
            let current = updates::version_to_update_from(root, inputs.current_engine.clone());
            updates::pick(&m, &updates::target(), current.as_deref(), key)
        }) {
            Ok(offer) => {
                let gate = offer
                    .as_ref()
                    .map(|o| updates::engine_gate(&o.gate, &inputs.launcher_version, mods::SERVED_API))
                    .unwrap_or_default();
                match engine_decision(offer.as_ref(), &gate, prefs, inputs.game_running) {
                    EngineDecision::UpToDate => {}
                    // Not shown at start, but still held: Settings > Updates offers a skipped version too, and its
                    // Install takes the held offer.
                    EngineDecision::Skipped => state.engine_offer = offer,
                    EngineDecision::AutoInstall if inputs.defer_engine_install => {
                        let offer = offer.expect("an offer to install");
                        summary.engine_auto_install = true;
                        summary.engine_offer = Some((&offer).into());
                        state.engine_offer = Some(offer);
                    }
                    EngineDecision::AutoInstall => {
                        let offer = offer.expect("an offer to install");
                        match install_engine_offer(root, &offer, key, prefs.keep_two_engines, lock).await {
                            Ok(done) => summary.auto_applied_engine = Some(done.version),
                            Err(e) => {
                                summary.failures.push(UpdateFailure::of("engine", None, e));
                                summary.engine_offer = Some((&offer).into());
                                state.engine_offer = Some(offer);
                            }
                        }
                    }
                    EngineDecision::Ask => {
                        let offer = offer.expect("an offer to ask about");
                        summary.engine_needs_confirm = !gate.silent_ok();
                        summary.engine_breaking_reasons = gate.reasons.clone();
                        summary.engine_blocked = gate.blocked.clone();
                        summary.engine_offer = Some((&offer).into());
                        state.engine_offer = Some(offer);
                    }
                }
            }
            Err(e) => summary.failures.push(UpdateFailure::of("engine", None, e)),
        }
    }
    summary.refresh_engine_status(inputs.engine_root.as_deref());

    // The mods.
    if let Some(base) = &inputs.registry_base {
        let revoked = match &inputs.revocation_dir {
            Some(dir) => revocation::refresh(base, dir).await,
            None => Vec::new(),
        };
        match registry::fetch_mods(base, None).await {
            Ok(listing) => {
                let primary = inputs.settings_dirs.first().cloned().unwrap_or_else(|| inputs.mods_dir.clone());
                let installed = installed_mods(inputs.repo.as_deref(), &inputs.mods_dir, &primary);
                let mut plan = plan_mod_updates(&installed, &listing, &revoked, prefs, mods::SERVED_API);
                // Never under a running game (its packages are open, and the next check installs them), as asked
                // of its process through the gate: the game may have started since `inputs` was read.
                let wanted = prefs.auto_update_mods && !inputs.game_running && !plan.auto_eligible.is_empty();
                let claim = if wanted { lock.begin_mod_install().ok() } else { None };
                if let Some(_claim) = claim {
                    let report = apply_mod_updates(
                        base,
                        &plan.auto_eligible,
                        &installed,
                        &inputs.mods_dir,
                        &inputs.settings_dirs,
                        &revoked,
                        ApplyMode::Silent,
                    )
                    .await;
                    let done: BTreeSet<&str> = report.applied.iter().map(|a| a.id.as_str()).collect();
                    plan.auto_eligible.retain(|u| !done.contains(u.id.as_str()));
                    let deferred: BTreeSet<&str> = report.deferred.iter().map(|u| u.id.as_str()).collect();
                    plan.auto_eligible.retain(|u| !deferred.contains(u.id.as_str()));
                    plan.needs_confirmation.extend(report.deferred.iter().cloned());
                    summary.auto_applied_mods = report.applied;
                    summary.failures.extend(report.failed);
                }
                summary.mod_plan = plan;
            }
            Err(e) => summary.failures.push(UpdateFailure::of("mod", None, e)),
        }
        state.revoked = revoked;
    }
    summary.update_should_show_modal();
    (summary, state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed(id: &str, version: &str, caps: &[&str], kind: &str) -> InstalledMod {
        InstalledMod {
            id: id.into(),
            name: id.into(),
            version: version.into(),
            api: "1.0".into(),
            kind: kind.into(),
            capabilities: caps.iter().map(|c| (*c).to_owned()).collect(),
            breaks_original_saves: false,
            consent_key: format!("{id}@{version}#x"),
            trust_key: format!("{id}@{version}"),
            path: PathBuf::from(format!("/m/{id}.citymod")),
            origin: Origin::Verified,
        }
    }

    fn wire(id: &str, version: &str, caps: Option<&[&str]>, verified: bool) -> WireMod {
        WireMod {
            slug: id.replace('_', "-"),
            id: id.into(),
            name: id.into(),
            kind: "wasm".into(),
            latest_version: version.into(),
            sha256: "ab".repeat(32),
            api: "1.0".into(),
            verified: Some(verified),
            capabilities: caps.map(|c| c.iter().map(|s| (*s).to_owned()).collect()),
            ..WireMod::default()
        }
    }

    fn on() -> Updates {
        Updates { auto_update_mods: true, ..Updates::default() }
    }

    /// Behaviour: a package the registry did not install (a local or sideloaded file, or one edited since) is never
    /// part of the update plan, whatever the listing offers under its id: not installed on its own, not offered in
    /// the dialog. Packages the registry installed, reviewed or not, are planned as before.
    /// Why: updates matched by mod id only, so a registry release silently replaced a player's own build of a mod
    /// that happened to share the id.
    #[test]
    fn only_packages_the_registry_installed_are_planned() {
        let listing = [wire("roads", "1.1.0", Some(&[]), true)];
        for origin in [Origin::Local, Origin::BuiltIn] {
            let inst = [InstalledMod { origin, ..installed("roads", "1.0.0", &[], "wasm") }];
            let plan = plan_mod_updates(&inst, &listing, &[], &on(), &["1.0"]);
            assert_eq!(plan, ModUpdatePlan::default(), "{origin:?}");
            let plan = plan_mod_updates(&inst, &listing, &[], &Updates::default(), &["1.0"]);
            assert_eq!(plan, ModUpdatePlan::default(), "{origin:?}: not offered in the dialog either");
        }
        for origin in [Origin::Verified, Origin::Unverified] {
            let inst = [InstalledMod { origin, ..installed("roads", "1.0.0", &[], "wasm") }];
            assert_eq!(plan_mod_updates(&inst, &listing, &[], &on(), &["1.0"]).auto_eligible.len(), 1, "{origin:?}");
        }
    }

    /// Behaviour: applying an update to a package that is not a registry install fails with nothing written, even
    /// when the update itself is genuine (right digest, id and version).
    /// Why: the plan is made earlier than the apply; a file the player dropped over the mod in between must not be
    /// replaced.
    #[test]
    fn an_update_never_replaces_a_local_package() {
        let dir = std::env::temp_dir().join(format!("avenue-auto-update-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mine = b"my own build".to_vec();
        std::fs::write(dir.join("roads.citymod"), &mine).unwrap();
        let bytes = {
            use std::io::Write;
            let mut buf = std::io::Cursor::new(Vec::new());
            let mut zip = zip::ZipWriter::new(&mut buf);
            zip.start_file(mods::MANIFEST_FILE, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(b"id = \"roads\"\nname = \"R\"\nversion = \"1.1.0\"\napi = \"1.0\"\nkind = \"content\"\n")
                .unwrap();
            zip.finish().unwrap();
            buf.into_inner()
        };
        let sha256 = registry::sha256_hex(&bytes);
        let mut listing = wire("roads", "1.1.0", Some(&[]), true);
        listing.sha256 = sha256.clone();
        let inst = InstalledMod {
            origin: Origin::Local,
            kind: "content".into(),
            path: dir.join("roads.citymod"),
            ..installed("roads", "1.0.0", &[], "content")
        };
        let update = plan_mod_updates(
            &[InstalledMod { origin: Origin::Verified, ..inst.clone() }],
            &[listing],
            &[],
            &on(),
            &["1.0"],
        )
        .auto_eligible
        .remove(0);
        let err = apply_mod_update(&bytes, None, &update, &inst, &dir, &[], &[], ApplyMode::Silent).unwrap_err();
        assert!(matches!(&err, ApplyError::Failed(e) if e.contains("local")), "{err:?}");
        assert_eq!(std::fs::read(dir.join("roads.citymod")).unwrap(), mine);
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["roads.citymod"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_same_capability_verified_minor_update_is_automatic_only_when_switched_on() {
        let inst = [installed("roads", "1.0.0", &["traffic"], "wasm")];
        let listing = [wire("roads", "1.1.0", Some(&["traffic"]), true)];
        let plan = plan_mod_updates(&inst, &listing, &[], &on(), &["1.0"]);
        assert_eq!(plan.auto_eligible.len(), 1);
        assert!(plan.needs_confirmation.is_empty() && plan.skipped.is_empty());
        let off = plan_mod_updates(&inst, &listing, &[], &Updates::default(), &["1.0"]);
        assert_eq!(off.needs_confirmation[0].reasons, [ConfirmReason::AutoUpdateDisabled]);
        // Up to date, or older in the registry: nothing.
        let same = plan_mod_updates(&inst, &[wire("roads", "1.0.0", Some(&[]), true)], &[], &on(), &["1.0"]);
        assert_eq!(same, ModUpdatePlan::default());
    }

    #[test]
    fn new_capabilities_api_changes_native_code_and_breaking_versions_need_the_player() {
        let inst = [installed("hud", "1.0.0", &[], "wasm")];
        let plan = plan_mod_updates(&inst, &[wire("hud", "1.1.0", Some(&["ui"]), true)], &[], &on(), &["1.0"]);
        assert_eq!(
            plan.needs_confirmation[0].reasons,
            [ConfirmReason::NewCapabilities { capabilities: vec!["ui".into()] }]
        );
        assert_eq!(plan.needs_confirmation[0].added_capabilities, ["ui"]);

        let mut w = wire("hud", "1.1.0", Some(&[]), true);
        w.api = "1.1".into();
        let plan = plan_mod_updates(&inst, &[w], &[], &on(), &["1.0", "1.1"]);
        assert_eq!(
            plan.needs_confirmation[0].reasons,
            [ConfirmReason::ApiLineChanged { from: "1.0".into(), to: "1.1".into() }]
        );

        let native = [installed("fast", "1.0.0", &[], "native")];
        let plan = plan_mod_updates(&native, &[wire("fast", "1.0.1", Some(&[]), true)], &[], &on(), &["1.0"]);
        assert_eq!(plan.needs_confirmation[0].reasons, [ConfirmReason::NativeMod]);

        let plan = plan_mod_updates(&inst, &[wire("hud", "2.0.0", Some(&[]), true)], &[], &on(), &["1.0"]);
        assert!(matches!(plan.needs_confirmation[0].reasons[..], [ConfirmReason::BreakingChange { .. }]));
        let zero = [installed("z", "0.1.0", &[], "wasm")];
        let plan = plan_mod_updates(&zero, &[wire("z", "0.2.0", Some(&[]), true)], &[], &on(), &["1.0"]);
        assert!(matches!(plan.needs_confirmation[0].reasons[..], [ConfirmReason::BreakingChange { .. }]));
        let plan = plan_mod_updates(&zero, &[wire("z", "0.1.1", Some(&[]), true)], &[], &on(), &["1.0"]);
        assert_eq!(plan.auto_eligible.len(), 1, "a patch below 1.0 is not breaking");
    }

    #[test]
    fn pins_revocations_unserved_apis_and_skipped_versions_are_not_offered() {
        let inst = [installed("a", "1.0.0", &[], "wasm")];
        let w = wire("a", "1.1.0", Some(&[]), true);
        let pinned = Updates { pinned_mods: ["a".to_owned()].into(), ..on() };
        assert_eq!(plan_mod_updates(&inst, &[w.clone()], &[], &pinned, &["1.0"]).skipped[0].reason, SkipReason::Pinned);
        let revoked =
            [Revoked { mod_id: "a".into(), version: "1.1.0".into(), reason: "malware".into(), ..Revoked::default() }];
        assert_eq!(
            plan_mod_updates(&inst, &[w.clone()], &revoked, &on(), &["1.0"]).skipped[0].reason,
            SkipReason::Revoked { reason: "malware".into() }
        );
        let by_digest = [Revoked { sha256: "AB".repeat(32), ..Revoked::default() }];
        assert!(matches!(
            plan_mod_updates(&inst, &[w.clone()], &by_digest, &on(), &["1.0"]).skipped[0].reason,
            SkipReason::Revoked { .. }
        ));
        let mut api2 = w.clone();
        api2.api = "2.0".into();
        assert_eq!(
            plan_mod_updates(&inst, &[api2], &[], &on(), &["1.0"]).skipped[0].reason,
            SkipReason::IncompatibleApi { required: "2.0".into(), supported: vec!["1.0".into()] }
        );
        let skipped = Updates { skipped_mod_versions: [("a".to_owned(), "1.1.0".to_owned())].into(), ..on() };
        assert_eq!(
            plan_mod_updates(&inst, &[w.clone()], &[], &skipped, &["1.0"]).skipped[0].reason,
            SkipReason::SkippedVersion
        );
        // A newer version than the skipped one is offered again.
        let newer = wire("a", "1.2.0", Some(&[]), true);
        assert_eq!(plan_mod_updates(&inst, &[newer], &[], &skipped, &["1.0"]).auto_eligible.len(), 1);
    }

    /// Behaviour: in one update check over many mods, a listing entry with a version that is not semver, one with no
    /// version, an installed package whose own version is unreadable, and a 0.0.2 the registry withdrew (also when
    /// the withdrawn version is written with spaces around it) are each left out on their own; every other mod of
    /// the same list is still planned, in order.
    /// Why: one bad entry in the registry's answer must cost the player that one mod's update, never the whole list,
    /// and a withdrawn release must never be offered because of how its version was typed.
    #[test]
    fn a_malformed_or_revoked_entry_never_stops_the_rest_of_the_mod_updates() {
        let ids = ["first", "bad_semver", "no_version", "garbled", "withdrawn", "padded", "last"];
        let inst: Vec<InstalledMod> = ids
            .iter()
            .map(|id| installed(id, if *id == "garbled" { "one point oh" } else { "0.0.1" }, &[], "wasm"))
            .collect();
        let listing: Vec<WireMod> = ids
            .iter()
            .map(|id| {
                let version = match *id {
                    "bad_semver" => "0.0.2.1",
                    "no_version" => "",
                    "last" => "0.0.3",
                    _ => "0.0.2",
                };
                WireMod { sha256: format!("{:02x}", id.len()).repeat(32), ..wire(id, version, Some(&[]), true) }
            })
            .collect();
        let revoked = [
            Revoked {
                mod_id: "withdrawn".into(),
                version: "0.0.2".into(),
                reason: "malware".into(),
                ..Revoked::default()
            },
            Revoked {
                mod_id: "padded".into(),
                version: " 0.0.2 ".into(),
                reason: "broken".into(),
                ..Revoked::default()
            },
        ];
        let plan = plan_mod_updates(&inst, &listing, &revoked, &on(), &["1.0"]);
        let offered: Vec<(&str, &str)> =
            plan.auto_eligible.iter().map(|u| (u.id.as_str(), u.to_version.as_str())).collect();
        assert_eq!(offered, [("first", "0.0.2"), ("last", "0.0.3")]);
        assert!(plan.needs_confirmation.is_empty(), "{:?}", plan.needs_confirmation);
        let skipped: Vec<(&str, &SkipReason)> = plan.skipped.iter().map(|s| (s.id.as_str(), &s.reason)).collect();
        assert_eq!(
            skipped,
            [
                ("withdrawn", &SkipReason::Revoked { reason: "malware".into() }),
                ("padded", &SkipReason::Revoked { reason: "broken".into() }),
            ]
        );
    }

    #[test]
    fn unverified_mods_wait_unless_the_player_allows_them() {
        let inst = [installed("u", "1.0.0", &[], "wasm")];
        let w = wire("u", "1.0.1", Some(&[]), false);
        let plan = plan_mod_updates(&inst, &[w.clone()], &[], &on(), &["1.0"]);
        assert_eq!(plan.needs_confirmation[0].reasons, [ConfirmReason::UnverifiedMod]);
        let any = Updates { auto_update_mods_verified_only: false, ..on() };
        assert_eq!(plan_mod_updates(&inst, &[w], &[], &any, &["1.0"]).auto_eligible.len(), 1);
    }

    fn offer(gate: updates::ReleaseGate) -> EngineOffer {
        EngineOffer {
            version: "0.2.0".into(),
            notes: String::new(),
            url: "https://x/e.zip".into(),
            sha256: "00".repeat(32),
            size: 1,
            signature: String::new(),
            gate,
        }
    }

    /// Behaviour: a downloaded engine is not swapped in while the game runs, as asked of the process right before
    /// the swap: nothing is written next to the installed versions, and the update holds no claim afterwards.
    /// Why: the game may start during a long download, so a check made before it is stale by the time of the swap.
    #[test]
    fn an_engine_is_not_swapped_in_under_a_running_game() {
        use crate::launch::{UpdateLock, test_support};
        let root = std::env::temp_dir().join(format!("avenue-au-gate-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&root).unwrap();
        let gate = UpdateLock::default();
        gate.start(|| Ok(test_support::long_running())).unwrap();
        let plain = offer(updates::ReleaseGate::default());
        let install = |gate: &UpdateLock| {
            tauri::async_runtime::block_on(install_downloaded(&root, &plain, "00", true, b"zip".to_vec(), gate))
        };
        assert_eq!(install(&gate).unwrap_err(), "Close the game before updating the engine");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0, "nothing written");
        test_support::end_game(&gate);
        let err = install(&gate).unwrap_err();
        assert!(err.contains("SHA-256"), "with the game gone the install runs, and checks the bytes: {err}");
        assert!(!gate.updating(), "the claim ends with the install");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_engine_installs_alone_only_when_allowed_safe_and_idle() {
        let plain = offer(updates::ReleaseGate::default());
        let gate = updates::engine_gate(&plain.gate, "0.1.0", &["1.0"]);
        let auto = Updates { auto_update_engine: true, ..Updates::default() };
        assert_eq!(engine_decision(None, &gate, &auto, false), EngineDecision::UpToDate);
        assert_eq!(engine_decision(Some(&plain), &gate, &auto, false), EngineDecision::AutoInstall);
        assert_eq!(engine_decision(Some(&plain), &gate, &auto, true), EngineDecision::Ask, "the game is running");
        let off = Updates { auto_update_engine: false, ..Updates::default() };
        assert_eq!(engine_decision(Some(&plain), &gate, &off, false), EngineDecision::Ask);
        let skipped = Updates { skipped_engine_version: Some("0.2.0".into()), ..auto.clone() };
        assert_eq!(engine_decision(Some(&plain), &gate, &skipped, false), EngineDecision::Skipped);

        let breaking =
            offer(updates::ReleaseGate { breaking_changes: vec!["New save format".into()], ..Default::default() });
        let gate = updates::engine_gate(&breaking.gate, "0.1.0", &["1.0"]);
        assert_eq!(gate.reasons, [EngineBreak::BreakingChange { text: "New save format".into() }]);
        assert_eq!(engine_decision(Some(&breaking), &gate, &auto, false), EngineDecision::Ask);

        let api = offer(updates::ReleaseGate { mod_api_line: Some("2.0".into()), ..Default::default() });
        let gate = updates::engine_gate(&api.gate, "0.1.0", &["1.0"]);
        assert_eq!(gate.reasons, [EngineBreak::ApiLineChanged { from: "1.0".into(), to: "2.0".into() }]);
        assert_eq!(engine_decision(Some(&api), &gate, &auto, false), EngineDecision::Ask);
        // The same line as the launcher's is not a change.
        let same = updates::ReleaseGate { mod_api_line: Some("1.0".into()), ..Default::default() };
        assert!(updates::engine_gate(&same, "0.1.0", &["1.0"]).silent_ok());

        let old = offer(updates::ReleaseGate { min_launcher_version: Some("99.0.0".into()), ..Default::default() });
        let gate = updates::engine_gate(&old.gate, "0.1.0", &["1.0"]);
        assert!(gate.blocked.as_deref().is_some_and(|b| b.starts_with("Update the Launcher first")));
        assert_eq!(engine_decision(Some(&old), &gate, &auto, false), EngineDecision::Ask);
    }

    #[test]
    fn the_dialog_opens_only_when_something_waits_for_the_player() {
        let mut s = StartupUpdateSummary::default();
        s.update_should_show_modal();
        assert!(!s.should_show_modal);
        s.mod_plan.skipped.push(SkippedUpdate {
            id: "a".into(),
            name: "a".into(),
            from_version: "1.0.0".into(),
            to_version: "1.1.0".into(),
            reason: SkipReason::Pinned,
        });
        s.auto_applied_mods.push(AppliedMod {
            id: "b".into(),
            name: "b".into(),
            from_version: "1.0.0".into(),
            to_version: "1.0.1".into(),
            path: String::new(),
            sha256: String::new(),
            consent_carried: true,
        });
        s.update_should_show_modal();
        assert!(!s.should_show_modal, "pinned and already applied updates do not open the dialog");
        s.launcher_offer =
            Some(LauncherUpdateInfo { version: "0.2.0".into(), current_version: "0.1.0".into(), notes: String::new() });
        s.update_should_show_modal();
        assert!(s.should_show_modal);
    }
}
