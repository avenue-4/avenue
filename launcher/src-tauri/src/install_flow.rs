//! The registry install flow behind the Discover page and `avenue://install` links, without the window: the Tauri
//! commands `resolve_install_link`, `inspect_registry_mod` and `download_registry_mod` are thin wrappers that pass
//! the launcher's state in.
//!
//! [`inspect`] downloads and checks a package once and holds it under a one-time token while the player reads its
//! permissions; only [`install_inspected`], given that token, installs those exact bytes. Both refuse a release the
//! cached revocation list withdraws: [`inspect`] before anything is downloaded, [`install_inspected`] before
//! anything is written (the list may have changed while the player was reading).

use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

use crate::config::{LauncherConfig, Paths};
use crate::registry::{self, StagedStore, VerifiedListings, WireMod};
use crate::{deep_link, mods, revocation};

/// The registry entry one install is about, as the window shows it.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub slug: &'a str,
    pub id: &'a str,
    pub version: &'a str,
    pub expected_sha256: &'a str,
}

impl<'a> Request<'a> {
    fn listing(&self) -> registry::Listing<'a> {
        registry::Listing { id: self.id, version: self.version }
    }
}

/// The manifest the player is asked about, and the one-time token [`install_inspected`] needs.
#[derive(Debug)]
pub struct Inspected {
    pub manifest: mods::Manifest,
    pub inspect_token: String,
}

/// What [`install_inspected`] did.
#[derive(Debug)]
pub struct Installed {
    pub installed: registry::InstalledPackage,
    /// The mod was also turned on in the active profile (a profile with mods on only).
    pub enabled: bool,
}

/// Checks an install link against the registry at `base` and returns the registry's own entry for the mod: its
/// audited version and SHA-256 come from there, never from the link. A version in the link must be the registry's
/// current one. The entry's verified state is remembered in `verified`.
pub async fn resolve_link(base: &str, url: &str, verified: &Mutex<VerifiedListings>) -> Result<WireMod, String> {
    let link = deep_link::parse_install_link(url)?;
    // The mod's own page, else a search, else the whole listing: a search that does not match hyphenated slugs
    // never breaks a link.
    let found = registry::find_mod_by_slug(base, &link.slug).await?;
    if let Some(version) = link.version.as_deref()
        && found.latest_version != version
    {
        return Err(format!(
            "the link asks for {} {version}, but the registry's current version is {}",
            link.slug, found.latest_version
        ));
    }
    verified.lock().unwrap().remember(&found);
    Ok(found)
}

/// Downloads one version, checks it and stages it in `staged` for the permissions confirmation. Nothing is
/// installed. A release the list cached in `engine_settings_dir` withdraws is refused before the download.
pub async fn inspect(
    base: &str,
    engine_settings_dir: Option<&Path>,
    staged: &Mutex<StagedStore>,
    req: Request<'_>,
) -> Result<Inspected, String> {
    let sha256 = registry::normalize_sha256(req.expected_sha256)?;
    let cached = engine_settings_dir.map(revocation::load_cached).unwrap_or_default();
    revocation::refuse_if_revoked(&cached, req.id, req.version, Some(&sha256))?;
    let (bytes, header) = registry::download(base, req.slug, req.version).await?;
    let manifest = registry::inspect_package(&bytes, &sha256, header.as_deref(), req.listing())?;
    let inspect_token = staged.lock().unwrap().stage(Instant::now(), req.listing(), &sha256, bytes, header);
    Ok(Inspected { manifest, inspect_token })
}

/// Installs the package [`inspect`] staged, once, with the token it returned (bound to the id, version and SHA-256
/// that were shown). Without a valid token nothing is installed. The package is installed only if its SHA-256
/// equals `expected_sha256` (and the registry's `X-Avenue-SHA256` header) and its manifest names the listed `id`
/// and `version`; then the player's confirmation is recorded and the mod turned on in the active profile when it
/// needs no question of its own. `phase` hears `downloading` and `installing`.
#[allow(clippy::too_many_arguments)]
pub fn install_inspected(
    cfg: &LauncherConfig,
    paths: &Paths,
    repo: Option<&Path>,
    staged: &Mutex<StagedStore>,
    verified: &Mutex<VerifiedListings>,
    req: Request<'_>,
    inspect_token: &str,
    mut phase: impl FnMut(&'static str),
) -> Result<Installed, String> {
    let sha256 = registry::normalize_sha256(req.expected_sha256)?;
    phase("downloading");
    let (bytes, header) = staged.lock().unwrap().take(Instant::now(), inspect_token, req.listing(), &sha256)?;
    phase("installing");
    revocation::refuse_if_revoked(
        &revocation::load_cached(&paths.engine_settings_dir),
        req.id,
        req.version,
        Some(&sha256),
    )?;
    let reviewed = verified.lock().unwrap().is_verified(req.id, req.version, &sha256);
    let (manifest, installed) =
        registry::verify_and_install(&bytes, &sha256, header.as_deref(), req.listing(), &paths.mods_dir)?;
    // Without the record the package only loses its verified badge (it counts as a local file), never more.
    let _ = mods::record_origin(&paths.mods_dir, &manifest, &installed.sha256, installed.size_bytes, reviewed);
    // The player confirmed this exact package in the permissions dialog (the token proves it was shown), so it is
    // recorded and, "installs and turns it on", enabled (and trusted) in the active profile. Native code the
    // registry did not verify stays off: the Mods page asks about it when the player turns it on.
    let enabled = confirm_installed(cfg, paths, repo, &manifest).unwrap_or(false);
    Ok(Installed { installed, enabled })
}

/// Records the player's confirmation of `manifest` in the active profile and turns it on when it needs no question
/// of its own (`mods::confirm_install`). The original game's profile keeps its mods off. Returns whether it is on.
pub fn confirm_installed(
    cfg: &LauncherConfig,
    paths: &Paths,
    repo: Option<&Path>,
    manifest: &mods::Manifest,
) -> Result<bool, String> {
    let profile = cfg.active();
    if !profile.mods_enabled {
        return Err(format!("\"{}\" is the original game: its mods stay off.", profile.name));
    }
    mods::confirm_install(repo, &paths.mods_dir, &paths.settings_dir(profile), manifest)
}
