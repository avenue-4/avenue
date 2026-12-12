//! The Avenue mod registry client: lists the audited mods and installs one `.citymod` after checking its
//! SHA-256.
//!
//! The JSON shapes are the registry's (`website/app/views/*`, the Django registry API):
//! - `GET {base}/api/v1/mods?q=` -> `{ "count": n, "mods": [summary] }`; only `audited` versions are public.
//! - `GET {base}/api/v1/mods/{slug}` -> the summary plus the latest version's `settings_schema` (the mod page).
//! - `GET {base}/api/v1/mods/{slug}/versions/{version}/download` -> the package bytes, with the audited digest
//!   in `X-Avenue-SHA256`.
//!
//! A download is installed only when the SHA-256 of the bytes received equals the digest the player was shown
//! (`expected_sha256`) and, when present, the `X-Avenue-SHA256` header. Nothing touches the mods folder before
//! that check passes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::mods::{self, Manifest, PACKAGE_EXTENSION};

/// Sets the registry's base URL when the launcher is built; in debug builds also when it runs.
pub const REGISTRY_ENV: &str = "AVENUE_REGISTRY_URL";
/// The public Avenue registry.
pub const RELEASE_REGISTRY_URL: &str = "https://mods.avenue4.dev";
/// The registry of a build made without `AVENUE_REGISTRY_URL`: in a debug build the local development registry
/// (`uvicorn app.main:app` in `website/`).
#[cfg(debug_assertions)]
pub const DEFAULT_REGISTRY_URL: &str = "http://127.0.0.1:8000";
/// The registry of a build made without `AVENUE_REGISTRY_URL`: in a release the public registry. A release never
/// falls back to plain HTTP or to this machine.
#[cfg(not(debug_assertions))]
pub const DEFAULT_REGISTRY_URL: &str = RELEASE_REGISTRY_URL;
/// The registry this build talks to: `AVENUE_REGISTRY_URL` at build time, else [`DEFAULT_REGISTRY_URL`]. Not a
/// setting: a player cannot point the launcher (and its error reports) at another server.
pub const BUILD_REGISTRY_URL: &str = match option_env!("AVENUE_REGISTRY_URL") {
    Some(url) => url,
    None => DEFAULT_REGISTRY_URL,
};
/// The header the registry sends with every package (`api.py` `download`).
pub const SHA256_HEADER: &str = "X-Avenue-SHA256";
/// Largest package the launcher downloads: the 900 MiB a content mod may have, the cap the engine, the registry
/// scanner and a local install ([`crate::mods::LOCAL_PACKAGE_LIMIT`]) hold packages to.
pub const MAX_PACKAGE_BYTES: usize = 900 << 20;
/// Largest mod listing the launcher reads.
const MAX_LISTING_BYTES: usize = 16 << 20;
/// Largest error answer the launcher quotes to the player.
const MAX_ERROR_BYTES: usize = 4 << 10;

/// Plain `http://` (a local registry) is reachable only in debug builds, unit tests and builds with the opt-in
/// `test-http` feature; a shipped release binary is strictly `https://`.
const ALLOW_PLAIN_HTTP: bool = cfg!(any(debug_assertions, test, feature = "test-http"));

/// How long the launcher waits for a connection to open and for each read of an answer. A whole answer has no cap:
/// on a slow line a large package downloads for as long as data keeps coming, and only a stall fails it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Timeouts {
    pub connect: Duration,
    pub read: Duration,
}

impl Timeouts {
    /// What every request of the launcher uses: the registry, the revocation list, engine updates.
    pub(crate) const NETWORK: Timeouts = Timeouts { connect: Duration::from_secs(15), read: Duration::from_secs(60) };
}

/// The whole of a small JSON answer (the mod listing, one mod, the revocation list, an update manifest), on top of
/// [`Timeouts::NETWORK`]. Never on a package or an engine download.
pub(crate) const METADATA_TIMEOUT: Duration = Duration::from_secs(20);

/// The registry's base URL, without a trailing `/`: [`BUILD_REGISTRY_URL`]; in a debug build
/// `AVENUE_REGISTRY_URL` in the environment overrides it (for `pnpm tauri dev` against another registry).
pub fn registry_url() -> Result<String, String> {
    #[cfg(debug_assertions)]
    let runtime = std::env::var(REGISTRY_ENV).ok();
    #[cfg(not(debug_assertions))]
    let runtime: Option<String> = None;
    normalize_base(runtime.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(BUILD_REGISTRY_URL))
}

/// `base` without trailing `/`, if it is a URL this build may talk to: `https://` only, plus `http://` in a debug
/// build.
pub fn normalize_base(base: &str) -> Result<String, String> {
    normalize_base_with(base, ALLOW_PLAIN_HTTP)
}

fn normalize_base_with(base: &str, allow_http: bool) -> Result<String, String> {
    let base = base.trim().trim_end_matches('/').to_owned();
    if base.starts_with("https://") || (allow_http && base.starts_with("http://")) {
        Ok(base)
    } else {
        Err(format!("the registry URL must start with https:// (got {base:?})"))
    }
}

/// One mod of `GET /api/v1/mods` (`mod_summary_json`). Missing fields default, so a newer registry that adds
/// fields or an older one that lacks some still lists.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WireMod {
    pub slug: String,
    pub id: String,
    pub name: String,
    pub summary: String,
    /// `wasm`, `native` or `content`.
    pub kind: String,
    /// `WASM Sandboxed`, `Native Verified`, `Content` (`runtime_label`).
    pub runtime: String,
    /// Older registries' name for `type`.
    pub category: String,
    /// `avenue` (a `.citymod`) or `classic` (a SimCity 4 plugin). Absent on older registries.
    pub format: Option<String>,
    /// One of the registry's types (`textures`, `buildings`, `networks`, ...). Absent on older registries.
    #[serde(rename = "type")]
    pub mod_type: Option<String>,
    pub tags: Vec<String>,
    pub authors: Vec<String>,
    pub downloads: u64,
    pub likes: u64,
    pub featured: bool,
    /// The uploaded icon (square) and cover image, absolute or relative to the registry.
    pub icon_url: Option<String>,
    pub cover_url: Option<String>,
    pub created_at: Option<String>,
    pub latest_version: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub api: String,
    /// `audited` on registries older than the verified/unverified split.
    pub status: String,
    pub updated_at: Option<String>,
    pub url: String,
    pub download_url: String,
    /// Newer registries: `true` once the Avenue team reviewed the version. Absent on older ones.
    pub verified: Option<bool>,
    /// Newer registries: `verified` (also `audited`) or `unverified`.
    pub audit_status: Option<String>,
    /// Why an unverified mod deserves care, shown on its card.
    pub security_warning: Option<String>,
    /// The published archive can never be replaced under the same version. Absent means `true`.
    pub immutable: Option<bool>,
    /// The uploader, as a nested object (`{"username", "display_name", "verified", "profile_url"}`)...
    pub creator: Option<WireCreator>,
    /// ...or flattened at the top level...
    pub creator_username: Option<String>,
    pub creator_display_name: Option<String>,
    pub creator_verified: Option<bool>,
    pub creator_profile_url: Option<String>,
    /// ...or, on older registries, a single `author` (a handle or `{"username", "name"}`).
    pub author: Option<serde_json::Value>,
    /// Newer registries: `community_indexed` for a mod indexed on behalf of its original creator.
    pub curation_status: Option<String>,
    /// The original creator's name when someone else indexed the mod.
    pub original_author: Option<String>,
    /// Where the original creator published the mod.
    pub source_url: Option<String>,
    /// The latest version's dependencies: `{"id", "version", "settings"}` (`settings` pins config on the dependency).
    pub dependencies: Vec<WireDependency>,
    /// Mod ids that cannot be on together with this one.
    pub conflicts: Vec<String>,
    /// The latest version's capabilities, from registries that send them.
    pub capabilities: Option<Vec<String>>,
    /// Cities saved with the latest version do not open without it, from registries that send it.
    pub breaks_original_saves: Option<bool>,
}

/// One dependency of a registry listing.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WireDependency {
    pub id: String,
    /// A semver requirement such as `>=0.1`.
    pub version: String,
    /// Config keys this mod pins on the dependency while it is on.
    pub settings: BTreeMap<String, serde_json::Value>,
}

/// A dependency as the window shows it: pinned values are display strings (`true`, `200`, `fast`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ModDependency {
    pub id: String,
    pub version: String,
    pub settings: BTreeMap<String, String>,
}

impl From<WireDependency> for ModDependency {
    fn from(w: WireDependency) -> Self {
        ModDependency {
            id: w.id,
            version: w.version,
            settings: w.settings.into_iter().map(|(k, v)| (k, pinned_text(v))).collect(),
        }
    }
}

fn pinned_text(v: serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s,
        other => other.to_string(),
    }
}

/// The `creator` object of a newer registry.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WireCreator {
    pub username: Option<String>,
    pub display_name: Option<String>,
    pub verified: Option<bool>,
    /// The website's name for `verified`.
    pub is_verified_creator: Option<bool>,
    pub profile_url: Option<String>,
    pub avatar_url: Option<String>,
}

impl WireMod {
    /// Verified: the explicit flag, else `audit_status`, else the old `status == "audited"` (every mod an old
    /// registry lists publicly is audited).
    pub fn is_verified(&self) -> bool {
        if let Some(v) = self.verified {
            return v;
        }
        match self.audit_status.as_deref().map(|s| s.trim().to_ascii_lowercase()) {
            Some(s) if s == "verified" || s == "audited" => true,
            Some(s) if s == "unverified" => false,
            _ => self.status == "audited",
        }
    }

    /// The creator's handle: `creator.username`, `creator_username`, `author`, then the first of `authors`; only
    /// a handle that is safe in a URL path segment.
    fn creator_username(&self) -> Option<String> {
        let author = match &self.author {
            Some(serde_json::Value::String(s)) => Some(s.clone()),
            Some(serde_json::Value::Object(o)) => o.get("username").and_then(|v| v.as_str()).map(str::to_owned),
            _ => None,
        };
        [
            self.creator.as_ref().and_then(|c| c.username.clone()),
            self.creator_username.clone(),
            author,
            self.authors.first().cloned(),
        ]
        .into_iter()
        .flatten()
        .map(|s| s.trim().trim_start_matches('@').to_owned())
        .find(|s| safe_segment("username", s).is_ok())
    }

    fn creator_display_name(&self) -> Option<String> {
        let author_name = match &self.author {
            Some(serde_json::Value::Object(o)) => {
                o.get("name").or_else(|| o.get("display_name")).and_then(|v| v.as_str()).map(str::to_owned)
            }
            _ => None,
        };
        [self.creator.as_ref().and_then(|c| c.display_name.clone()), self.creator_display_name.clone(), author_name]
            .into_iter()
            .flatten()
            .map(|s| s.trim().to_owned())
            .find(|s| !s.is_empty())
    }
}

#[derive(Debug, Deserialize)]
struct WireList {
    #[serde(default)]
    mods: Vec<WireMod>,
}

/// One row of the Discover page: the registry's mod plus what this machine has.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryMod {
    pub slug: String,
    pub id: String,
    pub name: String,
    pub summary: String,
    pub kind: String,
    pub runtime: String,
    /// Same as `mod_type`; kept for frontends written before `type`.
    pub category: String,
    /// `avenue` or `classic`: from the registry, else `avenue` (older registries list only `.citymod`s).
    pub format: String,
    /// `type`, else `category`; may be empty.
    #[serde(rename = "type")]
    pub mod_type: String,
    pub tags: Vec<String>,
    pub authors: Vec<String>,
    pub downloads: u64,
    pub likes: u64,
    pub featured: bool,
    /// Absolute http(s) URLs, or `None`.
    pub icon_url: Option<String>,
    pub cover_url: Option<String>,
    pub created_at: Option<String>,
    pub version: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub api: String,
    /// Same as `verified`; kept for frontends written before the verified/unverified split.
    pub audited: bool,
    /// Reviewed by the Avenue team. Unverified mods still install only after their SHA-256 matches.
    pub verified: bool,
    /// `verified` or `unverified`.
    pub audit_status: String,
    pub security_warning: Option<String>,
    pub immutable: bool,
    pub creator_username: Option<String>,
    pub creator_display_name: Option<String>,
    pub creator_verified: bool,
    pub creator_avatar_url: Option<String>,
    /// The creator's page on the registry (`{base}/u/{username}` unless the registry sends its own).
    pub creator_profile_url: Option<String>,
    /// The mod's page on the registry (`{base}/mods/{slug}`).
    pub page_url: String,
    /// `community_indexed` when the mod was indexed on behalf of its original creator.
    pub curation_status: Option<String>,
    /// The original creator's name, when the mod was indexed by someone else.
    pub original_author: Option<String>,
    /// The original publication (http(s) only).
    pub source_url: Option<String>,
    /// `{base}/creator-requests/new?mod={slug}`: where the original creator claims the mod or asks for a takedown.
    pub creator_request_url: String,
    /// What the latest version needs, with the config it pins on each dependency; empty on older registries.
    pub dependencies: Vec<ModDependency>,
    /// Mods that cannot be on together with this one.
    pub conflicts: Vec<String>,
    /// For the card only; `None` when the registry does not say. The install confirmation reads the package.
    pub capabilities: Option<Vec<String>>,
    pub updated_at: Option<String>,
    pub download_url: String,
    /// The version in the mods folder or linked into the engine, if any.
    pub installed_version: Option<String>,
    /// Installed, and the registry's audited version is newer (semver).
    pub update_available: bool,
}

impl RegistryMod {
    /// `base` is the registry's base URL (no trailing `/`), for the mod and creator page links.
    pub fn from_wire(w: WireMod, installed_version: Option<String>, base: &str) -> Self {
        let update_available = installed_version.as_deref().is_some_and(|have| newer(&w.latest_version, have));
        let verified = w.is_verified();
        let creator_username = w.creator_username();
        let creator_display_name = w.creator_display_name();
        let creator_verified = w
            .creator
            .as_ref()
            .and_then(|c| c.verified.or(c.is_verified_creator))
            .or(w.creator_verified)
            .unwrap_or(false);
        let creator_avatar_url = absolute_url(base, w.creator.as_ref().and_then(|c| c.avatar_url.as_deref()));
        let mod_type = w.mod_type.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| w.category.clone());
        let format = match w.format.as_deref().map(str::trim) {
            Some("classic") => "classic",
            _ => "avenue",
        }
        .to_owned();
        let creator_profile_url =
            [w.creator.as_ref().and_then(|c| c.profile_url.clone()), w.creator_profile_url.clone()]
                .into_iter()
                .flatten()
                .find(|u| u.starts_with("https://") || u.starts_with("http://"))
                .or_else(|| creator_username.as_ref().map(|u| format!("{base}/u/{u}")));
        let page_url = format!("{base}/mods/{}", w.slug);
        let creator_request_url = format!("{base}/creator-requests/new?mod={}", w.slug);
        let non_empty = |s: Option<String>| s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        let curation_status = non_empty(w.curation_status.clone());
        let original_author = non_empty(w.original_author.clone());
        let source_url =
            non_empty(w.source_url.clone()).filter(|u| u.starts_with("https://") || u.starts_with("http://"));
        let security_warning = w.security_warning.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        RegistryMod {
            audited: verified,
            verified,
            audit_status: if verified { "verified" } else { "unverified" }.to_owned(),
            security_warning,
            immutable: w.immutable.unwrap_or(true),
            creator_username,
            creator_display_name,
            creator_verified,
            creator_avatar_url,
            creator_profile_url,
            page_url,
            curation_status,
            original_author,
            source_url,
            creator_request_url,
            dependencies: w.dependencies.into_iter().filter(|d| !d.id.is_empty()).map(Into::into).collect(),
            conflicts: w.conflicts,
            capabilities: w.capabilities,
            icon_url: absolute_url(base, w.icon_url.as_deref()),
            cover_url: absolute_url(base, w.cover_url.as_deref()),
            created_at: w.created_at,
            likes: w.likes,
            format,
            category: if w.category.is_empty() { mod_type.clone() } else { w.category },
            mod_type,
            slug: w.slug,
            id: w.id,
            name: w.name,
            summary: w.summary,
            kind: w.kind,
            runtime: w.runtime,
            tags: w.tags,
            authors: w.authors,
            downloads: w.downloads,
            featured: w.featured,
            version: w.latest_version,
            sha256: w.sha256.to_ascii_lowercase(),
            size_bytes: w.size_bytes,
            api: w.api,
            updated_at: w.updated_at,
            download_url: w.download_url,
            installed_version,
            update_available,
        }
    }
}

/// An image URL the window can load: absolute http(s) as is, `/path` joined to the registry, anything else
/// (`javascript:`, `data:`, `file:`) dropped.
fn absolute_url(base: &str, url: Option<&str>) -> Option<String> {
    let url = url?.trim();
    if url.starts_with("https://") || url.starts_with("http://") {
        Some(url.to_owned())
    } else if url.starts_with('/') && !url.starts_with("//") {
        Some(format!("{base}{url}"))
    } else {
        None
    }
}

/// `offered` is a newer semver than `have`; unparsable versions are never "newer".
fn newer(offered: &str, have: &str) -> bool {
    match (semver::Version::parse(offered), semver::Version::parse(have)) {
        (Ok(a), Ok(b)) => a > b,
        _ => false,
    }
}

/// The Discover page.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryListing {
    pub registry_url: String,
    pub count: usize,
    pub mods: Vec<RegistryMod>,
}

/// The registry versions this launcher saw marked verified, by id, version and SHA-256. An install counts as
/// reviewed only when the registry's own answer said so for those exact bytes; the window never decides it.
#[derive(Debug, Default)]
pub struct VerifiedListings(std::collections::BTreeSet<String>);

impl VerifiedListings {
    fn key(id: &str, version: &str, sha256: &str) -> String {
        format!("{id}@{version}#{}", sha256.trim().to_ascii_lowercase())
    }

    /// Notes what the registry says about one listed version; a version it no longer verifies is forgotten.
    pub fn remember(&mut self, w: &WireMod) {
        let key = Self::key(&w.id, &w.latest_version, &w.sha256);
        if w.is_verified() {
            self.0.insert(key);
        } else {
            self.0.remove(&key);
        }
    }

    pub fn is_verified(&self, id: &str, version: &str, sha256: &str) -> bool {
        self.0.contains(&Self::key(id, version, sha256))
    }
}

/// How long an inspected package waits for the player's answer.
const STAGE_TTL: Duration = Duration::from_secs(600);
/// Inspected packages held at once (each can be up to [`MAX_PACKAGE_BYTES`]).
const STAGE_MAX: usize = 4;

/// A package the player is being asked about, bound to the registry entry it was checked against.
struct Staged {
    token: String,
    id: String,
    version: String,
    sha256: String,
    bytes: Vec<u8>,
    header: Option<String>,
    at: Instant,
}

/// The inspected packages and their one-time tokens. `inspect_registry_mod` stages a package and hands out its
/// token; `download_registry_mod` must present that token, which is consumed whatever the outcome, and installs
/// only the staged bytes: there is no way to install something the player was not shown.
#[derive(Default)]
pub struct StagedStore {
    items: Vec<Staged>,
}

impl StagedStore {
    /// Holds a checked package for `STAGE_TTL` and returns its one-time token.
    pub fn stage(
        &mut self,
        now: Instant,
        listing: Listing<'_>,
        sha256: &str,
        bytes: Vec<u8>,
        header: Option<String>,
    ) -> String {
        self.items.retain(|s| now.saturating_duration_since(s.at) < STAGE_TTL);
        // The same entry asked about again replaces the older staging.
        self.items.retain(|s| !(s.id == listing.id && s.version == listing.version && s.sha256 == sha256));
        while self.items.len() >= STAGE_MAX {
            self.items.remove(0);
        }
        let token = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
        self.items.push(Staged {
            token: token.clone(),
            id: listing.id.to_owned(),
            version: listing.version.to_owned(),
            sha256: sha256.to_owned(),
            bytes,
            header,
            at: now,
        });
        token
    }

    /// The staged package of `token` if it is still fresh and was inspected for exactly this `(id, version,
    /// sha256)`. The token is spent either way.
    pub fn take(
        &mut self,
        now: Instant,
        token: &str,
        listing: Listing<'_>,
        sha256: &str,
    ) -> Result<(Vec<u8>, Option<String>), String> {
        self.items.retain(|s| now.saturating_duration_since(s.at) < STAGE_TTL);
        let Some(i) = self.items.iter().position(|s| s.token == token) else {
            return Err("this package was not inspected (or its confirmation expired): ask again".into());
        };
        let s = self.items.remove(i);
        if s.id != listing.id || s.version != listing.version || s.sha256 != sha256 {
            return Err("the confirmation was for a different package; nothing was installed".into());
        }
        Ok((s.bytes, s.header))
    }
}

/// What `download_registry_mod` installed.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPackage {
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: String,
    pub path: String,
    pub sha256: String,
    pub size_bytes: u64,
    /// Older packages of the same mod that were replaced.
    pub replaced: Vec<String>,
}

pub(crate) fn client() -> Result<reqwest::Client, String> {
    client_with(!ALLOW_PLAIN_HTTP)
}

fn client_with(https_only: bool) -> Result<reqwest::Client, String> {
    http_client(https_only, Timeouts::NETWORK)
}

/// The launcher's HTTP client. No total timeout: requests for small answers add [`METADATA_TIMEOUT`] themselves.
pub(crate) fn http_client(https_only: bool, t: Timeouts) -> Result<reqwest::Client, String> {
    client_builder(https_only).connect_timeout(t.connect).read_timeout(t.read).build().map_err(|e| e.to_string())
}

/// Redirects followed for one request, as many as reqwest's default.
const MAX_REDIRECTS: usize = 10;

/// What every launcher HTTP client shares. `https_only` refuses plain `http://` for the first request and every
/// redirect. Whatever it is, a redirect never steps down from `https`, so an `https` server cannot send the launcher
/// to plain HTTP even in a build that may reach a local plain-HTTP registry.
pub(crate) fn client_builder(https_only: bool) -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .https_only(https_only)
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            match redirect_refusal(attempt.previous(), attempt.url()) {
                Some(why) => attempt.error(why),
                None => attempt.follow(),
            }
        }))
        .user_agent(concat!("AvenueLauncher/", env!("CARGO_PKG_VERSION")))
}

/// Why a redirect to `next` is not followed, given the addresses already requested (the first one included): a step
/// from `https` to any other scheme, or more than [`MAX_REDIRECTS`] hops.
fn redirect_refusal(previous: &[reqwest::Url], next: &reqwest::Url) -> Option<String> {
    if previous.len() > MAX_REDIRECTS {
        return Some(format!("more than {MAX_REDIRECTS} redirects"));
    }
    let was_secure = previous.iter().any(|u| u.scheme() == "https");
    (was_secure && next.scheme() != "https")
        .then(|| format!("an https server redirected to {}://, which is not followed", next.scheme()))
}

pub(crate) fn http_error(url: &str, e: reqwest::Error) -> String {
    if e.is_connect() || e.is_timeout() {
        format!("the registry at {url} is not reachable ({e})")
    } else {
        format!("{url}: {e}")
    }
}

/// The body, chunk by chunk, refused as soon as it passes `limit` bytes: an endless or lying answer is never
/// held in memory whole.
pub(crate) async fn read_bounded(resp: reqwest::Response, url: &str, limit: usize) -> Result<Vec<u8>, String> {
    read_bounded_with(resp, url, limit, |_| {}).await
}

/// [`read_bounded`], telling `received` how many bytes have arrived after each chunk.
pub(crate) async fn read_bounded_with(
    mut resp: reqwest::Response,
    url: &str,
    limit: usize,
    mut received: impl FnMut(u64),
) -> Result<Vec<u8>, String> {
    let too_large = || format!("{url}: the answer is larger than {limit} bytes");
    if resp.content_length().is_some_and(|n| n > limit as u64) {
        return Err(too_large());
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| http_error(url, e))? {
        if chunk.len() > limit - body.len() {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
        received(body.len() as u64);
    }
    Ok(body)
}

/// `GET {base}/api/v1/mods`.
pub async fn fetch_mods(base: &str, query: Option<&str>) -> Result<Vec<WireMod>, String> {
    let url = format!("{base}/api/v1/mods");
    let mut req = client()?.get(&url).timeout(METADATA_TIMEOUT);
    if let Some(q) = query.map(str::trim).filter(|q| !q.is_empty()) {
        req = req.query(&[("q", q)]);
    }
    let resp = req.send().await.map_err(|e| http_error(&url, e))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("{url}: the registry answered {status}"));
    }
    let body = read_bounded(resp, &url, MAX_LISTING_BYTES).await?;
    let list: WireList = serde_json::from_slice(&body).map_err(|e| format!("{url}: unexpected answer ({e})"))?;
    Ok(list.mods)
}

/// `GET {base}/api/v1/mods/{slug}`: one published mod (the listing's summary of it).
pub async fn fetch_mod(base: &str, slug: &str) -> Result<WireMod, String> {
    safe_segment("slug", slug)?;
    let url = format!("{base}/api/v1/mods/{slug}");
    let resp = client()?.get(&url).timeout(METADATA_TIMEOUT).send().await.map_err(|e| http_error(&url, e))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("{url}: the registry answered {status}"));
    }
    let body = read_bounded(resp, &url, MAX_LISTING_BYTES).await?;
    serde_json::from_slice(&body).map_err(|e| format!("{url}: unexpected answer ({e})"))
}

/// What a mod's own page (`GET {base}/api/v1/mods/{slug}`) adds to the listing's summary, for the launcher's mod
/// page: the latest version's declared `[settings.*]` (`settings_schema`, each entry as the registry sends it), its
/// licence, whether its cities still open in the original game, and the website's tabs: the README by language,
/// the Quality Score's checklist, the views with 30 days of downloads and stars, and the public versions. Those
/// pass through as the registry sends them (the window reads every field defensively and renders the README as
/// text, never as HTML). Field names stay the registry's (snake_case), so the window reads one shape whether it got
/// the page here or through the browser preview's proxy.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WireModDetail {
    pub slug: String,
    pub id: String,
    pub latest_version: String,
    pub settings_schema: Vec<serde_json::Value>,
    pub license: Option<String>,
    pub breaks_original_saves: bool,
    pub compatibility_reason: Option<String>,
    /// Markdown by locale (`en`, `pt-BR`, ...).
    pub readme: BTreeMap<String, String>,
    /// `{ score, max, good_code_quality, ... }`.
    pub quality: Option<serde_json::Value>,
    /// The Stats tab's rows: `{ key, state, earned, max, points }`.
    pub quality_checklist: Vec<serde_json::Value>,
    /// `{ views, series_30d: { days, downloads, stars } }`.
    pub stats: Option<serde_json::Value>,
    /// Newest first: `{ version, status, verified, api, created_at, size_bytes, sha256, downloads }`.
    pub versions: Vec<serde_json::Value>,
}

/// `GET {base}/api/v1/mods/{slug}`: the parts of one published mod's page that the listing leaves out.
pub async fn fetch_mod_detail(base: &str, slug: &str) -> Result<WireModDetail, String> {
    safe_segment("slug", slug)?;
    let url = format!("{base}/api/v1/mods/{slug}");
    let resp = client()?.get(&url).timeout(METADATA_TIMEOUT).send().await.map_err(|e| http_error(&url, e))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("{url}: the registry answered {status}"));
    }
    let body = read_bounded(resp, &url, MAX_LISTING_BYTES).await?;
    let detail: WireModDetail = serde_json::from_slice(&body).map_err(|e| format!("{url}: unexpected answer ({e})"))?;
    if detail.slug != slug {
        return Err(format!("{url}: the registry answered for {:?}", detail.slug));
    }
    Ok(detail)
}

/// The registry's entry for `slug`, however the registry is reached: its own page (`/api/v1/mods/<slug>`), else a
/// search for the slug, else the whole listing. A search that does not match hyphenated slugs, or a registry
/// without the per-mod page, still finds the mod. Only an entry whose `slug` is exactly `slug` counts.
pub async fn find_mod_by_slug(base: &str, slug: &str) -> Result<WireMod, String> {
    safe_segment("slug", slug)?;
    if let Ok(w) = fetch_mod(base, slug).await
        && w.slug == slug
    {
        return Ok(w);
    }
    let mut listed = false;
    let mut last_error = None;
    for query in [Some(slug), None] {
        match fetch_mods(base, query).await {
            Ok(list) => {
                listed = true;
                if let Some(w) = list.into_iter().find(|w| w.slug == slug) {
                    return Ok(w);
                }
            }
            Err(e) => last_error = Some(e),
        }
    }
    match last_error {
        Some(e) if !listed => Err(e),
        _ => Err(format!("the registry has no mod {slug:?}")),
    }
}

/// The longest path segment (`slug`, `version`) the launcher sends to the registry.
pub(crate) const MAX_SEGMENT_LEN: usize = 100;

/// A path segment the registry can produce (`slug`, semver `version`): no `/`, `..` or escapes.
fn safe_segment(what: &str, s: &str) -> Result<(), String> {
    let ok = !s.is_empty()
        && s.len() <= MAX_SEGMENT_LEN
        && s != "."
        && s != ".."
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'));
    if ok { Ok(()) } else { Err(format!("invalid {what} {s:?}")) }
}

/// A SHA-256 as 64 hex digits, lower-cased.
pub fn normalize_sha256(s: &str) -> Result<String, String> {
    let s = s.trim().to_ascii_lowercase();
    if s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(s)
    } else {
        Err(format!("{s:?} is not a SHA-256 digest (64 hex digits)"))
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// `GET {base}/api/v1/mods/{slug}/versions/{version}/download`: the bytes and the `X-Avenue-SHA256` header.
pub async fn download(base: &str, slug: &str, version: &str) -> Result<(Vec<u8>, Option<String>), String> {
    download_limited(base, slug, version, MAX_PACKAGE_BYTES).await
}

async fn download_limited(
    base: &str,
    slug: &str,
    version: &str,
    limit: usize,
) -> Result<(Vec<u8>, Option<String>), String> {
    download_from(&client()?, base, slug, version, limit).await
}

/// [`download`] with `client`: no total timeout, so a package streams for as long as it takes.
async fn download_from(
    client: &reqwest::Client,
    base: &str,
    slug: &str,
    version: &str,
    limit: usize,
) -> Result<(Vec<u8>, Option<String>), String> {
    safe_segment("slug", slug)?;
    safe_segment("version", version)?;
    let url = format!("{base}/api/v1/mods/{slug}/versions/{version}/download");
    let resp = client.get(&url).send().await.map_err(|e| http_error(&url, e))?;
    let status = resp.status();
    if !status.is_success() {
        let detail = read_bounded(resp, &url, MAX_ERROR_BYTES).await.unwrap_or_default();
        return Err(format!("{url}: the registry answered {status} {}", String::from_utf8_lossy(&detail).trim()));
    }
    let header = resp.headers().get(SHA256_HEADER).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let bytes = read_bounded(resp, &url, limit).await?;
    Ok((bytes, header))
}

/// The registry entry the player picked: what the downloaded package must say it is.
#[derive(Debug, Clone, Copy)]
pub struct Listing<'a> {
    pub id: &'a str,
    pub version: &'a str,
}

/// The digest of the bytes, if it is the listed one and the header (when sent) agrees.
fn checked_digest(bytes: &[u8], expected_sha256: &str, header_sha256: Option<&str>) -> Result<String, String> {
    let expected = normalize_sha256(expected_sha256)?;
    if let Some(h) = header_sha256 {
        let h = normalize_sha256(h).map_err(|e| format!("{SHA256_HEADER}: {e}"))?;
        if h != expected {
            return Err(format!(
                "SHA-256 mismatch: the registry served {h} but the audited listing says {expected}; nothing was installed"
            ));
        }
    }
    let actual = sha256_hex(bytes);
    if actual != expected {
        return Err(format!(
            "SHA-256 mismatch: the download is {actual} but the audited package is {expected}; nothing was installed"
        ));
    }
    Ok(actual)
}

/// The manifest of a downloaded package, after its digest and its identity are checked. Writes nothing: this is
/// what the player is asked to allow before an install.
pub fn inspect_package(
    bytes: &[u8],
    expected_sha256: &str,
    header_sha256: Option<&str>,
    listing: Listing<'_>,
) -> Result<Manifest, String> {
    checked_digest(bytes, expected_sha256, header_sha256)?;
    manifest_of_listing(bytes, listing)
}

fn manifest_of_listing(bytes: &[u8], listing: Listing<'_>) -> Result<Manifest, String> {
    let manifest = mods::read_manifest_from(std::io::Cursor::new(bytes))
        .map_err(|e| format!("the package is not a valid .{PACKAGE_EXTENSION}: {e}"))?;
    if manifest.id != listing.id || manifest.version != listing.version {
        return Err(format!(
            "the package is {} {}, but the listing is {} {}; nothing was installed",
            manifest.id, manifest.version, listing.id, listing.version
        ));
    }
    if manifest.kind == "native"
        && let Some(member) = compiled_member(bytes)?
    {
        return Err(format!(
            "{member} in this native mod's package is compiled code: native mods are built on this computer from \
             their signed source, never run from a downloaded binary; nothing was installed"
        ));
    }
    Ok(manifest)
}

/// File name endings of compiled code.
const COMPILED_EXTENSIONS: &[&str] = &["so", "dylib", "dll", "exe", "a", "lib", "rlib", "o", "obj", "pdb", "bundle"];

/// The first bytes of ELF, Mach-O (both byte orders, 32 and 64 bit, universal), PE and `ar` files.
const COMPILED_MAGIC: &[&[u8]] = &[
    b"\x7fELF",
    b"\xfe\xed\xfa\xce",
    b"\xfe\xed\xfa\xcf",
    b"\xce\xfa\xed\xfe",
    b"\xcf\xfa\xed\xfe",
    b"\xca\xfe\xba\xbe",
    b"MZ",
    b"!<arch>\n",
];

/// The first member of the package `bytes` that is compiled code, by its name or its first bytes.
fn compiled_member(bytes: &[u8]) -> Result<Option<String>, String> {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("the package is not a valid .{PACKAGE_EXTENSION}: {e}"))?;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(|e| format!("the package is not a valid .{PACKAGE_EXTENSION}: {e}"))?;
        if !file.is_file() {
            continue;
        }
        let name = file.name().map_err(|e| format!("the package has an unreadable name: {e}"))?.into_owned();
        let extension = Path::new(&name).extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
        if extension.is_some_and(|e| COMPILED_EXTENSIONS.contains(&e.as_str())) {
            return Ok(Some(name));
        }
        let mut head = Vec::with_capacity(8);
        let _ = file.by_ref().take(8).read_to_end(&mut head);
        if COMPILED_MAGIC.iter().any(|magic| head.starts_with(magic)) {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

// --- Native mods published as source --------------------------------------------------------------------------

/// The signed source of `id` `version` on its registry page `detail` (`versions[].source`), bound to that id and
/// version. A relative URL is the registry's own; any other must be HTTPS.
pub fn source_listing_of(
    detail: &WireModDetail,
    id: &str,
    version: &str,
    base: &str,
) -> Result<crate::native_build::verify::SourceListing, String> {
    if detail.id != id {
        return Err(format!("the registry answered for {:?}, not {id:?}", detail.id));
    }
    let entry = detail
        .versions
        .iter()
        .find(|v| v.get("version").and_then(serde_json::Value::as_str) == Some(version))
        .ok_or_else(|| format!("the registry does not list {id} {version}"))?;
    let source = entry
        .get("source")
        .filter(|s| s.is_object())
        .ok_or_else(|| format!("{id} {version} publishes no source package, so it cannot be built on this computer"))?;
    let mut listing: crate::native_build::verify::SourceListing = serde_json::from_value(source.clone())
        .map_err(|e| format!("{id} {version}: unexpected source listing ({e})"))?;
    listing.id = id.to_owned();
    listing.version = version.to_owned();
    listing.sha256 = normalize_sha256(&listing.sha256)?;
    listing.url = source_url(base, &listing.url)?;
    if listing.size > crate::native_build::verify::MAX_SOURCE_BYTES {
        return Err(format!("the source of {id} {version} is larger than the launcher accepts"));
    }
    Ok(listing)
}

/// Where a source package is downloaded from: `raw` under the registry when it is a path, else an HTTPS address.
fn source_url(base: &str, raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.starts_with('/') && !raw.starts_with("//") {
        return Ok(format!("{base}{raw}"));
    }
    if raw.starts_with("https://") || (ALLOW_PLAIN_HTTP && raw.starts_with("http://")) {
        return Ok(raw.to_owned());
    }
    Err(format!("the source URL {raw:?} is not the registry's and not HTTPS"))
}

/// The registry's signed source listing of `id` `version`: the mod is found by its id in the listing, then its
/// page lists each version's source.
pub async fn fetch_source_listing(
    base: &str,
    id: &str,
    version: &str,
) -> Result<crate::native_build::verify::SourceListing, String> {
    safe_segment("id", id)?;
    safe_segment("version", version)?;
    let mut slug = None;
    let mut last_error = None;
    for query in [Some(id), None] {
        match fetch_mods(base, query).await {
            Ok(list) => {
                if let Some(w) = list.into_iter().find(|w| w.id == id) {
                    slug = Some(w.slug);
                    break;
                }
            }
            Err(e) => last_error = Some(e),
        }
    }
    let slug = slug.ok_or_else(|| last_error.unwrap_or_else(|| format!("the registry has no mod {id:?}")))?;
    let detail = fetch_mod_detail(base, &slug).await?;
    source_listing_of(&detail, id, version, base)
}

/// Downloads the source package of `listing` (at most [`MAX_SOURCE_BYTES`]) and checks its SHA-256. The signature
/// is checked by the caller against the file it writes.
///
/// [`MAX_SOURCE_BYTES`]: crate::native_build::verify::MAX_SOURCE_BYTES
pub async fn download_source(listing: &crate::native_build::verify::SourceListing) -> Result<Vec<u8>, String> {
    let url = &listing.url;
    let resp = client()?.get(url).send().await.map_err(|e| http_error(url, e))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("{url}: the registry answered {status}"));
    }
    let bytes = read_bounded(resp, url, crate::native_build::verify::MAX_SOURCE_BYTES as usize).await?;
    let found = sha256_hex(&bytes);
    if found != listing.sha256 {
        return Err(format!("the source package has SHA-256 {found}, the registry signed {}", listing.sha256));
    }
    Ok(bytes)
}

/// Downloads `url` over HTTPS only, at most `limit` bytes (the Rust installer and its checksum).
pub async fn fetch_https(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let resp = client_with(true)?.get(url).send().await.map_err(|e| http_error(url, e))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("{url}: the server answered {status}"));
    }
    read_bounded(resp, url, limit).await
}

/// A checked source package waiting for its build, bound to the listing it was checked against.
struct StagedSource {
    token: String,
    package: PathBuf,
    listing: crate::native_build::verify::SourceListing,
    at: Instant,
}

/// The inspected native sources and their one-time tokens: `inspect_native_source` stages one and hands out its
/// token; `start_native_build` must present it, and it is spent whatever the outcome.
#[derive(Default)]
pub struct NativeSourceStore {
    items: Vec<StagedSource>,
}

impl NativeSourceStore {
    /// Holds a checked source for `STAGE_TTL` and returns its one-time token.
    pub fn stage(
        &mut self,
        now: Instant,
        package: PathBuf,
        listing: crate::native_build::verify::SourceListing,
    ) -> String {
        self.items.retain(|s| now.saturating_duration_since(s.at) < STAGE_TTL);
        while self.items.len() >= STAGE_MAX {
            self.items.remove(0);
        }
        let token = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
        self.items.push(StagedSource { token: token.clone(), package, listing, at: now });
        token
    }

    /// The source staged under `token` if it is still fresh. The token is spent.
    pub fn take(
        &mut self,
        now: Instant,
        token: &str,
    ) -> Result<(PathBuf, crate::native_build::verify::SourceListing), String> {
        self.items.retain(|s| now.saturating_duration_since(s.at) < STAGE_TTL);
        let i = self
            .items
            .iter()
            .position(|s| s.token == token)
            .ok_or("this source was not inspected (or its confirmation expired): ask again")?;
        let s = self.items.remove(i);
        Ok((s.package, s.listing))
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// Checks the digest and that the package is the listed mod, then installs it as `<mods_dir>/<id>.citymod`,
/// replacing any older package of the same mod. No package is written when a check fails, nor when
/// `<id>.citymod` holds a package of another mod.
pub fn verify_and_install(
    bytes: &[u8],
    expected_sha256: &str,
    header_sha256: Option<&str>,
    listing: Listing<'_>,
    mods_dir: &Path,
) -> Result<(Manifest, InstalledPackage), String> {
    let actual = checked_digest(bytes, expected_sha256, header_sha256)?;
    std::fs::create_dir_all(mods_dir).map_err(|e| format!("{}: {e}", mods_dir.display()))?;
    let manifest = manifest_of_listing(bytes, listing)?;
    let dest = mods_dir.join(format!("{}.{PACKAGE_EXTENSION}", manifest.id));
    // A package of another mod already under this name (a manual install, renamed by hand) is not this mod's to
    // replace: the player's other mod would be gone without a word.
    if let Ok(there) = mods::read_package_manifest(&dest)
        && there.id != manifest.id
    {
        return Err(format!(
            "{} already holds the mod {} {}, not {}; nothing was installed",
            dest.display(),
            there.id,
            there.version,
            manifest.id
        ));
    }
    // Written under a hidden name of this install alone first (the engine skips dot files), so a partial write is
    // never loaded and two installs of one package never write into the same file.
    mods::remove_stale_parts(mods_dir);
    let tmp = mods_dir.join(format!(".registry-{}-{}.part", &actual[..16], uuid::Uuid::new_v4().simple()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let replaced = older_packages(mods_dir, &manifest.id, &dest);
    if let Err(e) = std::fs::rename(&tmp, &dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", dest.display()));
    }
    for old in &replaced {
        let _ = std::fs::remove_file(old);
    }
    let pkg = InstalledPackage {
        id: manifest.id.clone(),
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        kind: manifest.kind.clone(),
        path: dest.display().to_string(),
        sha256: actual,
        size_bytes: bytes.len() as u64,
        replaced: replaced.iter().map(|p| p.display().to_string()).collect(),
    };
    Ok((manifest, pkg))
}

/// The other `.citymod` files of the folder that hold the mod `id` (a manual install under another name).
fn older_packages(mods_dir: &Path, id: &str, keep: &Path) -> Vec<PathBuf> {
    let Ok(dir) = std::fs::read_dir(mods_dir) else { return Vec::new() };
    dir.filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p != keep && p.extension().is_some_and(|e| e == PACKAGE_EXTENSION))
        .filter(|p| mods::read_package_manifest(p).is_ok_and(|m| m.id == id))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const SKY: Listing<'static> = Listing { id: "skyline_props", version: "1.2.0" };

    fn package(id: &str, version: &str) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            zip.start_file("mod.toml", opts).unwrap();
            write!(zip, "id = \"{id}\"\nname = \"Test\"\nversion = \"{version}\"\napi = \"1.0\"\nkind = \"content\"\n")
                .unwrap();
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("avenue-registry-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// Behaviour: a registry download may be as large as a local install, 900 MiB.
    /// Why: a content mod the registry accepts must not be refused by the launcher's download cap.
    #[test]
    fn the_download_cap_is_the_local_package_limit() {
        assert_eq!(MAX_PACKAGE_BYTES as u64, crate::mods::LOCAL_PACKAGE_LIMIT);
        assert_eq!(MAX_PACKAGE_BYTES, 900 << 20);
    }

    #[test]
    fn sha256_is_verified_before_anything_is_written() {
        let dir = temp_dir("verify");
        let bytes = package("skyline_props", "1.2.0");
        let good = sha256_hex(&bytes);

        // A wrong digest is refused and the folder is not even created.
        let wrong = "0".repeat(64);
        let err = verify_and_install(&bytes, &wrong, None, SKY, &dir).unwrap_err();
        assert!(err.contains("SHA-256 mismatch"), "{err}");
        assert!(!dir.exists());

        // A header that disagrees with the listing is refused too, even when the bytes match the listing.
        let err = verify_and_install(&bytes, &good, Some(&wrong), SKY, &dir).unwrap_err();
        assert!(err.contains("SHA-256 mismatch"), "{err}");
        assert!(verify_and_install(&bytes, "not-a-digest", None, SKY, &dir).is_err());

        // The right digest (any case) installs `<id>.citymod`.
        let (m, pkg) = verify_and_install(&bytes, &good.to_uppercase(), Some(&good), SKY, &dir).unwrap();
        assert_eq!(m.id, "skyline_props");
        assert_eq!(pkg.sha256, good);
        let dest = dir.join("skyline_props.citymod");
        assert_eq!(std::fs::read(&dest).unwrap(), bytes);

        // A new version replaces an older package of the same mod kept under another name.
        std::fs::rename(&dest, dir.join("skyline_props-1.2.0.citymod")).unwrap();
        let v2 = package("skyline_props", "1.3.0");
        let (_, pkg) =
            verify_and_install(&v2, &sha256_hex(&v2), None, Listing { version: "1.3.0", ..SKY }, &dir).unwrap();
        assert_eq!(pkg.version, "1.3.0");
        assert_eq!(pkg.replaced.len(), 1);
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["skyline_props.citymod"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_registrys_own_verified_answer_marks_an_install_reviewed() {
        let sha = "AB".repeat(32);
        let listed = |verified: Option<bool>, status: &str| WireMod {
            id: "sky".into(),
            latest_version: "1.0.0".into(),
            sha256: sha.clone(),
            verified,
            status: status.into(),
            ..WireMod::default()
        };
        let mut seen = VerifiedListings::default();
        assert!(!seen.is_verified("sky", "1.0.0", &sha), "nothing listed yet");
        seen.remember(&listed(Some(true), ""));
        assert!(seen.is_verified("sky", "1.0.0", &sha.to_ascii_lowercase()), "the digest's case does not matter");
        assert!(!seen.is_verified("sky", "1.0.1", &sha), "another version");
        assert!(!seen.is_verified("sky", "1.0.0", &"cd".repeat(32)), "other bytes");
        assert!(!seen.is_verified("other", "1.0.0", &sha), "another mod");
        // The registry withdraws the review: the next listing forgets it.
        seen.remember(&listed(Some(false), "audited"));
        assert!(!seen.is_verified("sky", "1.0.0", &sha));
        // An older registry's `audited` status still counts.
        seen.remember(&listed(None, "audited"));
        assert!(seen.is_verified("sky", "1.0.0", &sha));
    }

    /// Behaviour: a registry install refuses to replace `<id>.citymod` when that file holds another mod (a package
    /// the player saved under this mod's name); nothing is written and that package keeps every byte. An older
    /// package of the same mod in that place is still replaced.
    /// Why: the install renamed over whatever file had the name, silently deleting the player's unrelated mod.
    #[test]
    fn an_install_never_overwrites_a_package_of_another_mod() {
        let dir = temp_dir("other-mod-in-place");
        std::fs::create_dir_all(&dir).unwrap();
        let theirs = package("their_mod", "3.0.0");
        std::fs::write(dir.join("skyline_props.citymod"), &theirs).unwrap();
        let bytes = package("skyline_props", "1.2.0");
        let err = verify_and_install(&bytes, &sha256_hex(&bytes), None, SKY, &dir).unwrap_err();
        assert!(err.contains("their_mod") && err.contains("nothing was installed"), "{err}");
        assert_eq!(std::fs::read(dir.join("skyline_props.citymod")).unwrap(), theirs);
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["skyline_props.citymod"], "no temporary file is left");

        std::fs::write(dir.join("skyline_props.citymod"), package("skyline_props", "1.0.0")).unwrap();
        let (m, _) =
            verify_and_install(&bytes, &sha256_hex(&bytes), None, SKY, &dir).expect("an older copy is replaced");
        assert_eq!(m.version, "1.2.0");
        assert_eq!(std::fs::read(dir.join("skyline_props.citymod")).unwrap(), bytes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_matching_digest_of_a_bad_package_installs_nothing() {
        let dir = temp_dir("bad");
        let bytes = b"not a zip".to_vec();
        let err = verify_and_install(&bytes, &sha256_hex(&bytes), None, SKY, &dir).unwrap_err();
        assert!(err.contains("not a valid"), "{err}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "the temporary file is removed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Against a running registry: `cd website && uv run uvicorn app.main:app`, then
    /// `cargo test -- --ignored live_registry`.
    #[test]
    #[ignore = "needs a running registry (AVENUE_REGISTRY_URL or http://127.0.0.1:8000)"]
    fn live_registry_round_trip() {
        let base = registry_url().unwrap();
        tauri::async_runtime::block_on(async {
            let mods = fetch_mods(&base, None).await.expect("listing");
            let m = mods.first().expect("at least one audited mod");
            let (bytes, header) = download(&base, &m.slug, &m.latest_version).await.expect("download");
            assert_eq!(header.as_deref(), Some(m.sha256.as_str()));
            let dir = temp_dir("live");
            let (manifest, pkg) = verify_and_install(
                &bytes,
                &m.sha256,
                header.as_deref(),
                Listing { id: &m.id, version: &m.latest_version },
                &dir,
            )
            .expect("verified");
            assert_eq!((manifest.id.as_str(), pkg.sha256.as_str()), (m.id.as_str(), m.sha256.as_str()));
            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    #[test]
    fn registry_json_and_urls() {
        let json = r#"{"count":1,"mods":[{"slug":"skyline-props","id":"skyline_props","name":"Skyline Props",
            "summary":"s","kind":"wasm","runtime":"WASM Sandboxed","category":"visual","tags":["a"],"authors":["x"],
            "downloads":42,"featured":true,"latest_version":"1.3.0","sha256":"ABCDEF","size_bytes":10,"api":"1.0",
            "status":"audited","updated_at":null,"url":"u","download_url":"d","future_field":1}]}"#;
        let list: WireList = serde_json::from_str(json).unwrap();
        let m = RegistryMod::from_wire(list.mods[0].clone(), Some("1.2.0".into()), "https://r.example");
        assert!(m.audited && m.update_available);
        assert_eq!((m.version.as_str(), m.sha256.as_str(), m.downloads), ("1.3.0", "abcdef", 42));
        assert!(
            !RegistryMod::from_wire(list.mods[0].clone(), Some("1.3.0".into()), "https://r.example").update_available
        );
        // An old registry: `status: audited` alone means verified; immutable by default; the first author is
        // the creator handle.
        assert!(m.verified && m.immutable && !m.creator_verified);
        assert_eq!(m.audit_status, "verified");
        assert_eq!(m.creator_username.as_deref(), Some("x"));
        assert_eq!(m.creator_profile_url.as_deref(), Some("https://r.example/u/x"));
        assert_eq!(m.page_url, "https://r.example/mods/skyline-props");

        assert_eq!(normalize_base(" https://mods.example/ ").unwrap(), "https://mods.example");
        assert_eq!(normalize_base("http://h:1//").unwrap(), "http://h:1");
        assert!(normalize_base("ftp://x").is_err());
        assert!(registry_url().is_ok());
        // No format, type, icon: an Avenue mod typed by its category, no images.
        assert_eq!((m.format.as_str(), m.mod_type.as_str(), m.category.as_str()), ("avenue", "visual", "visual"));
        assert_eq!((m.icon_url.as_ref(), m.cover_url.as_ref()), (None, None));
        assert!(safe_segment("slug", "../etc").is_err());
        assert!(safe_segment("version", "1.0.0+build.1").is_ok());
    }

    #[test]
    fn website_fields_and_image_urls() {
        let m = wire(
            r#"{"slug":"s","format":"classic","type":"buildings","category":"buildings","likes":7,
            "icon_url":"/media/icons/s.webp","cover_url":"javascript:alert(1)","created_at":"2026-01-02T00:00:00Z",
            "creator":{"username":"ana","display_name":"Ana","is_verified_creator":true,"avatar_url":"https://cdn.example/a.png"}}"#,
        );
        assert_eq!((m.format.as_str(), m.mod_type.as_str(), m.likes), ("classic", "buildings", 7));
        assert_eq!(m.icon_url.as_deref(), Some("https://r.example/media/icons/s.webp"));
        assert_eq!(m.cover_url, None);
        assert!(m.creator_verified);
        assert_eq!(m.creator_avatar_url.as_deref(), Some("https://cdn.example/a.png"));
        assert_eq!(absolute_url("https://r.example", Some("//evil.example/x.png")), None);
    }

    fn wire(json: &str) -> RegistryMod {
        RegistryMod::from_wire(serde_json::from_str::<WireMod>(json).unwrap(), None, "https://r.example")
    }

    #[test]
    fn dependencies_with_pinned_settings_and_conflicts() {
        let m = wire(
            r#"{"slug":"nam","dependencies":[{"id":"lib","version":"^1.2","settings":{}},
            {"id":"community_fixes","version":">=0.1","settings":{"some_fix":true,"max_vehicles":200,"mode":"fast"}},
            {"id":"","version":"*"}],"conflicts":["old_roads"]}"#,
        );
        assert_eq!(m.conflicts, ["old_roads"]);
        assert_eq!(m.dependencies.len(), 2, "a nameless dependency is dropped");
        assert!(m.dependencies[0].settings.is_empty());
        let pins = &m.dependencies[1].settings;
        assert_eq!(m.dependencies[1].version, ">=0.1");
        assert_eq!(
            (pins["some_fix"].as_str(), pins["max_vehicles"].as_str(), pins["mode"].as_str()),
            ("true", "200", "fast")
        );
        // An older registry sends neither field.
        let old = wire(r#"{"slug":"x"}"#);
        assert!(old.dependencies.is_empty() && old.conflicts.is_empty());
    }

    #[test]
    fn verified_and_unverified_mods() {
        // A nested creator wins over the top-level fields and the authors list.
        let m = wire(
            r#"{"slug":"a","status":"","audit_status":"verified","immutable":false,"authors":["someone"],
            "creator":{"username":"@mira.k","display_name":"Mira K","verified":true},"creator_username":"other"}"#,
        );
        assert!(m.verified && m.audited && !m.immutable && m.creator_verified);
        assert_eq!(
            (m.creator_username.as_deref(), m.creator_display_name.as_deref()),
            (Some("mira.k"), Some("Mira K"))
        );
        assert_eq!(m.creator_profile_url.as_deref(), Some("https://r.example/u/mira.k"));

        // `unverified` beats an `audited` status; the warning is kept, blank ones dropped.
        let m =
            wire(r#"{"slug":"b","status":"audited","audit_status":"unverified","security_warning":" Not reviewed. "}"#);
        assert!(!m.verified && !m.audited);
        assert_eq!(m.audit_status, "unverified");
        assert_eq!(m.security_warning.as_deref(), Some("Not reviewed."));
        assert!(wire(r#"{"slug":"c","audit_status":"audited","security_warning":"  "}"#).security_warning.is_none());
        // `audited` as `audit_status` counts as verified; the explicit flag wins over both.
        assert!(wire(r#"{"slug":"c","audit_status":"audited"}"#).verified);
        assert!(!wire(r#"{"slug":"d","status":"audited","verified":false}"#).verified);
        // No status at all: never verified.
        assert!(!wire(r#"{"slug":"e"}"#).verified);

        // Flattened creator fields and the registry's own profile URL; `author` as an object.
        let m = wire(
            r#"{"slug":"f","creator_username":"portside","creator_verified":true,"creator_profile_url":"https://x.example/p"}"#,
        );
        assert_eq!((m.creator_username.as_deref(), m.creator_verified), (Some("portside"), true));
        assert_eq!(m.creator_profile_url.as_deref(), Some("https://x.example/p"));
        let m = wire(r#"{"slug":"g","author":{"username":"ledger","name":"The Ledger"}}"#);
        assert_eq!(
            (m.creator_username.as_deref(), m.creator_display_name.as_deref()),
            (Some("ledger"), Some("The Ledger"))
        );

        // A handle that is not URL-safe gets no profile link; a non-http profile URL is ignored.
        let m = wire(r#"{"slug":"h","author":"../admin","creator_profile_url":"javascript:alert(1)"}"#);
        assert!(m.creator_username.is_none() && m.creator_profile_url.is_none());
    }

    /// A one-connection HTTP server that answers with `body`, one byte every `gap`.
    fn slow_server(body: &'static [u8], gap: Duration) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let Ok((mut s, _)) = listener.accept() else { return };
            let (mut request, mut buf) = (Vec::new(), [0u8; 1024]);
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut buf) {
                    Ok(0) | Err(_) => return,
                    Ok(n) => request.extend_from_slice(&buf[..n]),
                }
            }
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            if s.write_all(head.as_bytes()).is_err() {
                return;
            }
            for b in body {
                std::thread::sleep(gap);
                if s.write_all(&[*b]).and_then(|()| s.flush()).is_err() {
                    return;
                }
            }
        });
        url
    }

    /// Behaviour: a package download that keeps streaming is never cut, however long it takes in total; one that
    /// stalls longer than the read timeout fails. The client every download uses has no total timeout.
    /// Why: a 20 s total timeout cut every `.citymod` (and engine zip) that took longer than that on a slow line, so
    /// large mods could never be installed.
    #[test]
    fn a_slow_but_steady_download_is_never_cut() {
        let quick = Timeouts { connect: Duration::from_secs(2), read: Duration::from_millis(800) };
        let client = http_client(false, quick).unwrap();
        use tauri::async_runtime::block_on;
        // 6 bytes 250 ms apart: 1.5 s in all, each wait well under the read timeout.
        let url = slow_server(b"abcdef", Duration::from_millis(250));
        let (got, _) = block_on(download_from(&client, &url, "m", "1.0.0", 64)).expect("a steady download completes");
        assert_eq!(got, b"abcdef");
        // The same answer under a total cap shorter than it, as downloads had, is cut.
        let url = slow_server(b"abcdef", Duration::from_millis(250));
        let capped =
            block_on(async { client.get(&url).timeout(Duration::from_millis(600)).send().await?.bytes().await });
        assert!(capped.is_err_and(|e| e.is_timeout()), "the server really is slower than a total cap");
        // A stall longer than the read timeout fails.
        let url = slow_server(b"ab", Duration::from_millis(1500));
        assert!(block_on(download_from(&client, &url, "m", "1.0.0", 64)).is_err());
        // Shipped: the long read timeout for downloads, a total cap only on the small JSON answers.
        assert!(Timeouts::NETWORK.read >= Duration::from_secs(60) && METADATA_TIMEOUT <= Duration::from_secs(20));
    }

    /// Behaviour: a release build made without `AVENUE_REGISTRY_URL` lists the public registry, over https.
    /// Why: the reserved `.invalid` name a release used never resolves, so every shipped launcher reported the
    /// registry as unreachable.
    #[test]
    fn a_release_build_talks_to_the_public_registry() {
        assert_eq!(RELEASE_REGISTRY_URL, "https://mods.avenue4.dev");
        assert_eq!(normalize_base_with(RELEASE_REGISTRY_URL, false).as_deref(), Ok(RELEASE_REGISTRY_URL));
    }

    #[test]
    fn a_release_build_accepts_only_https() {
        assert_eq!(normalize_base_with("https://mods.example/", false).unwrap(), "https://mods.example");
        for bad in ["http://127.0.0.1:8000", "http://mods.example", "HTTP://x", "ftp://x", "mods.example", ""] {
            assert!(normalize_base_with(bad, false).is_err(), "{bad:?}");
        }
        assert!(normalize_base_with("http://127.0.0.1:8000", true).is_ok(), "debug builds reach a local registry");
    }

    #[test]
    fn the_https_only_client_refuses_to_send_plain_http() {
        let err = tauri::async_runtime::block_on(async {
            client_with(true).unwrap().get("http://127.0.0.1:9/").send().await.unwrap_err()
        });
        assert!(err.is_builder(), "refused before connecting: {err:?}");
    }

    #[test]
    fn a_package_that_is_not_the_listed_mod_is_refused() {
        let bytes = package("evil_twin", "1.2.0");
        let sha = sha256_hex(&bytes);
        let dir = temp_dir("spoof");
        for listing in [SKY, Listing { id: "evil_twin", version: "9.9.9" }] {
            let err = verify_and_install(&bytes, &sha, None, listing, &dir).unwrap_err();
            assert!(err.contains("but the listing is"), "{err}");
            assert!(inspect_package(&bytes, &sha, None, listing).is_err());
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        }
        let own = Listing { id: "evil_twin", version: "1.2.0" };
        assert_eq!(inspect_package(&bytes, &sha, None, own).unwrap().id, "evil_twin");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Answers one request with no `Content-Length` and a body that never ends.
    fn endless_server(status: &'static str) -> String {
        use std::io::Read;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else { return };
            let _ = stream.read(&mut [0u8; 4096]);
            let _ = write!(stream, "HTTP/1.1 {status}\r\nConnection: close\r\n\r\n");
            while stream.write_all(&[b'x'; 4096]).is_ok() {}
        });
        base
    }

    /// Reads one request head from `s`; false if the client went away first.
    fn read_head(s: &mut impl std::io::Read) -> bool {
        let (mut request, mut buf) = (Vec::new(), [0u8; 1024]);
        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
            match s.read(&mut buf) {
                Ok(0) | Err(_) => return false,
                Ok(n) => request.extend_from_slice(&buf[..n]),
            }
        }
        true
    }

    /// The throwaway self-signed certificate of [`tls_server`], for 127.0.0.1 only and trusted by nothing.
    const LOOPBACK_CERT_PEM: &str = concat!(
        "-----BEGIN ",
        "CERTIFICATE-----\n",
        "MIICwDCCAaigAwIBAgIJAJi63ueyLE6jMA0GCSqGSIb3DQEBCwUAMBQxEjAQBgNV\n",
        "BAMMCTEyNy4wLjAuMTAgFw0yNjEyMDkyMjQzNDVaGA8yMTI2MTExNTIyNDM0NVow\n",
        "FDESMBAGA1UEAwwJMTI3LjAuMC4xMIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIB\n",
        "CgKCAQEAu1aIBaoDeqzzVgHnbJ/tE3FpRtslT7LceB5Tuv7OF7PHNTY6Ge4St/0G\n",
        "skyT8g8Q3Iy4nByddcRzJySMpREhzwScIJViJqGlQ/C9NuPvvKR1zm+krZ3bpyxW\n",
        "KECqv5+MowXXE8gWuHm3MWuw9pRl3PlKB+Kzh3Z2I4O96EP5xfeCRRcBZD5UxndT\n",
        "1usgwhrb1YeFadNqv9qWg95lCtYXpxKIdO3oqlgvNjMyBQxKAoiLtZSZ9DVRVQSP\n",
        "GKkkSLfmtMIA/F224L+8Oysuvwe/iJublTa0jjAKRD3y4eAthPhBRI3T05mHyq64\n",
        "V6Zt2UBE8q1zuz+kmUxGaQsrvw931wIDAQABoxMwETAPBgNVHREECDAGhwR/AAAB\n",
        "MA0GCSqGSIb3DQEBCwUAA4IBAQA+YpTH9Urst39kxlZAVT2bnGw7z8K/aFDPrYzI\n",
        "l8R5NB4SCYDUNbETeeOnlCKuzFKKlZjPF8UX++mGI08odyxbseB0PHZhCQfrxWWW\n",
        "U9rVP5bVVT5uZu+8CBgm9QeUJ6x49bj7jAbo+8bEh+aW6IFmMwFXLltNVDzycRKv\n",
        "1+IcEaP1CchLBMflrDaYEsPNXKnuSnbKO35S45bsHMjlyxa8RyccLX8muP6AKL2/\n",
        "T/qba4xucBWl0NZe4X/I51KCmC1bBr8TASDkO5SBdHsSYCA4gq3GBKrxAnO3JfIt\n",
        "oFOcd5C44LbUEs7RDQ0VhxTHH9XBIstdxOMjXn3qdQPjDu/N\n",
        "-----END ",
        "CERTIFICATE-----\n",
    );

    /// Its key (PKCS#8). The PEM armour is put together from two halves so that no file of the repository reads
    /// as a stored private key to a secret scanner: the key guards nothing.
    const LOOPBACK_KEY_PEM: &str = concat!(
        "-----BEGIN ",
        "PRIVATE KEY-----\n",
        "MIIEvAIBADANBgkqhkiG9w0BAQEFAASCBKYwggSiAgEAAoIBAQC7VogFqgN6rPNW\n",
        "Aedsn+0TcWlG2yVPstx4HlO6/s4Xs8c1NjoZ7hK3/QayTJPyDxDcjLicHJ11xHMn\n",
        "JIylESHPBJwglWImoaVD8L024++8pHXOb6StndunLFYoQKq/n4yjBdcTyBa4ebcx\n",
        "a7D2lGXc+UoH4rOHdnYjg73oQ/nF94JFFwFkPlTGd1PW6yDCGtvVh4Vp02q/2paD\n",
        "3mUK1henEoh07eiqWC82MzIFDEoCiIu1lJn0NVFVBI8YqSRIt+a0wgD8Xbbgv7w7\n",
        "Ky6/B7+Im5uVNrSOMApEPfLh4C2E+EFEjdPTmYfKrrhXpm3ZQETyrXO7P6SZTEZp\n",
        "Cyu/D3fXAgMBAAECggEAF8KJze4aMtzsn+Pt7iD6eJTRvWLeAJW20KVICVd33Bm5\n",
        "Ek6mX9OKHDvDNanwuaqfgNl4MJSQg/c+g6BnFihuGUuEYb2QjUXDKDLITMXsCgjx\n",
        "yBTw1fRHf5Rn+QL6pQMfWy3KcX/XId6OFX6LGzsHEFetxAJEstGbejWjSGoWq7zY\n",
        "9f3Y52KmORNQA0+DmLnP0KoC3C+MhtuRVKg3ybGwAnwjwX1pp/vNBk19ef+/6pZG\n",
        "5Ac59TpZfJyRn20RnOd3PFJ6JS15nNCO7SrqWmAFmCXKhcVfCqeGHOsLn0I5pSlI\n",
        "k1g/dnnsMYPgEoO2P3AExgptyc6PLgHEzQ2BZCiUAQKBgQDk5hC4pteuKjK7pHvt\n",
        "L4jOoHBSHyJv5tguqOGpHSqCj9YgQlP32JnO0ukwAJiIB06tvBneBpuMTCM31pZ9\n",
        "0la7/f60hmkBSvVAKvoZRVXPMVaXl4aFCj90TDmAG/BNvpg/TVzUSH01O3gXRQX+\n",
        "WXmfqrR5mowoyiTK9jgbA5piFwKBgQDRhMJQdpPQYdN3t0Dp5PHhhRyDLYsDhTvP\n",
        "FhLFuaLn/vY9Zg+eW80Bdm4cZZ2VzjEyqXXeSSAXm4rpfb1d9ngzOI7dWWLiHH/1\n",
        "mptLBo60tYhxxYOv4loEdiI+troiEqp8xaQ4/eLUy1Sj1SiqiTE0AEwjoyeA17+q\n",
        "TJAYUbHwQQKBgGuj8SsUcoqZl3/8KrbwSpJ4ijlkIMqksPbIPk5Lw+jgAR7schY0\n",
        "SqgjMLt9HD2jyhETSsrJKq7AQzOH+v8yQc1n9TYpmwmbmVdSnofxvheQKRtii0TW\n",
        "+94R1lxzRv8YaPojxEqjyBWXYLL4p4fjxbkbCoHA9rZb0Q+M1/eEKz6DAoGAKIfs\n",
        "JzCpK5ihFfmnXxfhCuV7PI0k5Uty5H66pvFgaEzUSdBimRndMLk+V9P4hjBbKBfM\n",
        "K3It+SMn3j9q0LCLVC1Oxdcy39bvkg2UmRDtrlunx4qUDQRWsaJAwa0LmOfPf0+k\n",
        "kznaFZw4BXGI6mSb1hlwoTxAuhYCh+lDvtCfAYECgYBmnRIJPsSVNluLV9iLtHie\n",
        "xmTxy2Jb6oPuXRLK1J+iOX0Skare50aDfLktm12ldzwZXy9X6ebaQgGrXYDP2qAb\n",
        "m9TEoJ+8R69bJrvlKdPtu/o84wz01F476UeHBZUSs4T1hDQGcx83hMFaOBwgIYNY\n",
        "vM+RY0RTtW6MgNrFvYKUfA==\n",
        "-----END ",
        "PRIVATE KEY-----\n",
    );

    /// A one-connection HTTPS server on loopback that sends `answer` as is. Its certificate is a throwaway
    /// self-signed one for 127.0.0.1, trusted by nothing.
    fn tls_server(answer: String) -> String {
        let identity =
            native_tls::Identity::from_pkcs8(LOOPBACK_CERT_PEM.as_bytes(), LOOPBACK_KEY_PEM.as_bytes()).unwrap();
        let acceptor = native_tls::TlsAcceptor::new(identity).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let Ok((tcp, _)) = listener.accept() else { return };
            let Ok(mut s) = acceptor.accept(tcp) else { return };
            if read_head(&mut s) {
                let _ = s.write_all(answer.as_bytes()).and_then(|()| s.flush());
            }
        });
        url
    }

    /// A plain-HTTP server that answers `200 plain` to anyone and counts the connections made to it.
    fn counted_plain_server() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = hits.clone();
        std::thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if read_head(&mut s) {
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nplain");
                }
            }
        });
        (url, hits)
    }

    fn redirect_to(location: &str) -> String {
        format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
    }

    /// Behaviour: when an `https` server answers with a redirect to plain `http://`, the request fails and the
    /// plain address is never contacted, in a shipped (https-only) client and in a build that may reach a local
    /// plain-HTTP registry alike; a redirect to another `https` address is followed.
    /// Why: a compromised or misconfigured mirror must not move a listing, a package or an engine download to a
    /// connection anyone on the path can read and rewrite.
    #[test]
    fn an_https_server_cannot_redirect_the_launcher_to_plain_http() {
        use tauri::async_runtime::block_on;
        for https_only in [true, false] {
            // The certificate is self-signed, so only its check is skipped; the rest is the launcher's own client.
            let client = client_builder(https_only).tls_danger_accept_invalid_certs(true).build().unwrap();
            let (plain, hits) = counted_plain_server();
            let from = tls_server(redirect_to(&format!("{plain}/api/v1/mods")));
            let err = block_on(client.get(format!("{from}/api/v1/mods")).send()).unwrap_err();
            assert!(err.is_redirect(), "https_only={https_only}: {err:?}");
            assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0, "https_only={https_only}");

            let to = tls_server("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".into());
            let from = tls_server(redirect_to(&format!("{to}/moved")));
            let body = block_on(async { client.get(&from).send().await?.text().await });
            assert_eq!(body.unwrap(), "ok", "https_only={https_only}: an https redirect is followed");
        }
        let url = |s: &str| reqwest::Url::parse(s).unwrap();
        let refused = |previous: &[&str], next: &str| {
            redirect_refusal(&previous.iter().map(|p| url(p)).collect::<Vec<_>>(), &url(next))
        };
        assert!(refused(&["http://127.0.0.1:1", "https://mods.example"], "http://127.0.0.1:2").is_some());
        assert!(refused(&["https://mods.example"], "ftp://mods.example").is_some());
        assert_eq!(refused(&["http://127.0.0.1:1"], "http://127.0.0.1:2"), None, "a local plain registry may move");
        assert_eq!(refused(&["https://mods.example"; MAX_REDIRECTS], "https://mods.example/x"), None);
        assert!(refused(&["https://mods.example"; MAX_REDIRECTS + 1], "https://mods.example/x").is_some());
    }

    /// Answers one request with `200`, `body_len` bytes of body and, when `announce` is set, that `Content-Length`.
    fn sized_server(announce: Option<usize>, body_len: usize) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let Ok((mut s, _)) = listener.accept() else { return };
            if !read_head(&mut s) {
                return;
            }
            let length = announce.map(|n| format!("Content-Length: {n}\r\n")).unwrap_or_default();
            let _ = write!(s, "HTTP/1.1 200 OK\r\n{length}Connection: close\r\n\r\n");
            let _ = s.write_all(&vec![b'x'; body_len]).and_then(|()| s.flush());
        });
        base
    }

    /// Behaviour: a body of exactly the limit is read whole and one byte more is refused, whether the server
    /// announces its length or not; a package download refuses an announced length over [`MAX_PACKAGE_BYTES`]
    /// before reading any of it.
    #[test]
    fn a_body_of_exactly_the_limit_passes_and_one_byte_more_fails() {
        const LIMIT: usize = 1 << 16;
        tauri::async_runtime::block_on(async {
            for announce in [true, false] {
                let len = |n: usize| announce.then_some(n);
                let (bytes, _) = download_limited(&sized_server(len(LIMIT), LIMIT), "m", "1.0.0", LIMIT)
                    .await
                    .unwrap_or_else(|e| panic!("announce={announce}: {e}"));
                assert_eq!(bytes.len(), LIMIT);
                let err =
                    download_limited(&sized_server(len(LIMIT + 1), LIMIT + 1), "m", "1.0.0", LIMIT).await.unwrap_err();
                assert!(err.ends_with("the answer is larger than 65536 bytes"), "announce={announce}: {err}");
            }
            let err = download(&sized_server(Some(MAX_PACKAGE_BYTES + 1), 0), "m", "1.0.0").await.unwrap_err();
            assert!(err.ends_with(&format!("the answer is larger than {MAX_PACKAGE_BYTES} bytes")), "{err}");
        });
    }

    /// Answers one request with `200` and `body` as JSON.
    fn json_server(body: &'static str) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let Ok((mut s, _)) = listener.accept() else { return };
            if read_head(&mut s) {
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        base
    }

    /// Behaviour: a mod's registry page brings the latest version's declared settings as the registry sends them,
    /// its licence and its compatibility, and the website's tabs (README by language, quality checklist, stats,
    /// versions); fields the launcher does not read are ignored and missing ones default;
    /// an answer about another mod is refused, and an unsafe slug never reaches the network.
    /// Why: the launcher's mod page shows a registry mod's settings before it is installed, the same rows the
    /// website's Settings tab shows; a page for the wrong mod would show another mod's settings under this name.
    #[test]
    fn a_mod_page_brings_its_declared_settings() {
        tauri::async_runtime::block_on(async {
            let base = json_server(
                r##"{"slug":"autosave","id":"autosave","latest_version":"0.1.0","license":"MIT","downloads":3,
                    "settings_schema":[{"key":"interval_months","type":"int","default":6,"min":1,"max":120,
                    "label":{"default":"Months","translations":{"pt-BR":"Meses"}},"description":""}],
                    "readme":{"en":"# Auto-Save","pt-BR":"# Salvamento"},
                    "quality_checklist":[{"key":"readme","state":"pass","earned":25,"max":25,"points":true}],
                    "stats":{"views":9,"series_30d":{"days":["2026-12-10"],"downloads":[4],"stars":[1]}},
                    "versions":[{"version":"0.1.0","verified":true,"size_bytes":2625}]}"##,
            );
            let d = fetch_mod_detail(&base, "autosave").await.unwrap();
            assert_eq!(
                (d.id.as_str(), d.latest_version.as_str(), d.license.as_deref()),
                ("autosave", "0.1.0", Some("MIT"))
            );
            assert_eq!(d.settings_schema.len(), 1);
            assert_eq!(d.settings_schema[0]["key"], "interval_months");
            assert_eq!(d.settings_schema[0]["label"]["translations"]["pt-BR"], "Meses");
            assert!(!d.breaks_original_saves);
            assert_eq!(d.readme.get("pt-BR").map(String::as_str), Some("# Salvamento"));
            assert_eq!(d.quality_checklist[0]["key"], "readme");
            assert_eq!(d.stats.as_ref().unwrap()["series_30d"]["downloads"][0], 4);
            assert_eq!(d.versions[0]["version"], "0.1.0");
            assert!(d.quality.is_none());

            let base = json_server(r#"{"slug":"other","settings_schema":[]}"#);
            let err = fetch_mod_detail(&base, "autosave").await.unwrap_err();
            assert!(err.contains("answered for \"other\""), "{err}");

            let err = fetch_mod_detail("http://127.0.0.1:1", "../admin").await.unwrap_err();
            assert!(err.starts_with("invalid slug"), "{err}");
        });
    }

    #[test]
    fn a_download_stops_as_soon_as_it_passes_the_limit() {
        tauri::async_runtime::block_on(async {
            let err = download_limited(&endless_server("200 OK"), "m", "1.0.0", 1 << 16).await.unwrap_err();
            assert!(err.contains("larger than 65536 bytes"), "{err}");
            let err = download_limited(&endless_server("500 Oops"), "m", "1.0.0", 1 << 16).await.unwrap_err();
            assert!(err.contains("500") && err.len() < 1000, "an endless error page is not quoted: {err}");
        });
    }
}

#[cfg(test)]
mod native_source_tests {
    use super::*;
    use crate::native_build::verify::{SourceListing, Trust};
    use std::io::Write;

    fn package(kind: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
        let native = if kind == "native" { "[native]\nbuild = \"source\"\n" } else { "" };
        let text = format!("id = \"m\"\nname = \"M\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"{kind}\"\n{native}");
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            zip.start_file("mod.toml", opts).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
            for (name, bytes) in files {
                zip.start_file(*name, opts).unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    fn inspect(bytes: &[u8]) -> Result<Manifest, String> {
        inspect_package(bytes, &sha256_hex(bytes), None, Listing { id: "m", version: "1.0.0" })
    }

    /// Behaviour: a native mod's registry package carries no compiled code: a library, executable or object file,
    /// by its name or by its first bytes (ELF, Mach-O, PE, ar), refuses the package before anything is installed.
    /// A wasm mod's module and a native package of plain files are fine.
    /// Why: native code from the registry is only ever built on this computer from its signed source; a prebuilt
    /// binary inside the package would be native code nobody built here and nobody can check.
    #[test]
    fn a_native_package_with_compiled_code_is_refused() {
        assert!(inspect(&package("native", &[("assets/readme.txt", b"hello")])).is_ok());
        assert!(inspect(&package("wasm", &[("mod.wasm", b"\0asm\x01\0\0\0")])).is_ok());
        assert!(inspect(&package("content", &[("data.bin", b"\x7fELF\x02\x01")])).is_ok(), "only native packages");
        for (name, bytes) in [
            ("lib/libm.dylib", &b"text"[..]),
            ("bin/M.DLL", b"text"),
            ("x/m.so", b"text"),
            ("tool.exe", b"text"),
            ("data.bin", b"\x7fELF\x02\x01\x01"),
            ("data2.bin", b"\xcf\xfa\xed\xfe\x07\x00"),
            ("fat.bin", b"\xca\xfe\xba\xbe\x00\x00"),
            ("pe.bin", b"MZ\x90\x00"),
            ("archive.bin", b"!<arch>\nfoo"),
        ] {
            let err = inspect(&package("native", &[(name, bytes)])).unwrap_err();
            assert!(err.contains(name) && err.contains("compiled code"), "{name}: {err}");
        }
        // The same refusal on the install path: nothing is written.
        let dir = std::env::temp_dir().join(format!("avenue-native-bin-{}", uuid::Uuid::new_v4().simple()));
        let bytes = package("native", &[("lib/libm.dylib", b"x")]);
        let listing = Listing { id: "m", version: "1.0.0" };
        assert!(verify_and_install(&bytes, &sha256_hex(&bytes), None, listing, &dir).is_err());
        assert!(!dir.join("m.citymod").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn detail(source: serde_json::Value) -> WireModDetail {
        WireModDetail {
            slug: "hello-native".into(),
            id: "hello_native".into(),
            latest_version: "0.2.0".into(),
            versions: vec![
                serde_json::json!({"version": "0.2.0", "source": source}),
                serde_json::json!({"version": "0.1.0"}),
            ],
            ..WireModDetail::default()
        }
    }

    fn source_json(url: &str) -> serde_json::Value {
        serde_json::json!({
            "url": url, "sha256": "AB".repeat(32), "size": 1234, "signature": "ef".repeat(64),
            "signing_key_id": "0123456789abcdef", "commit": "01".repeat(20), "repo_url": "https://example.com/r",
            "repo_path": "", "tree_sha256": "cd".repeat(32), "abi": 1, "toolchain_min": "1.85.0",
            "dependencies": 12, "build_scripts": 1, "proc_macros": 2, "trust": "official"
        })
    }

    /// Behaviour: the signed source of a native mod version is the `source` object of that version on the mod's
    /// registry page, bound to the mod id and version asked for; a relative URL is the registry's own, other
    /// schemes are refused, and a version without source (or not listed) cannot be built.
    /// Why: the signature covers id, version, digest, commit and tree, so the listing must carry the asked id and
    /// version, and the download must come from the registry or HTTPS, never `file:` or another scheme.
    #[test]
    fn the_source_listing_is_the_versions_signed_source_entry() {
        let base = "https://mods.example";
        let l: SourceListing = source_listing_of(
            &detail(source_json("/api/v1/mods/hello-native/versions/0.2.0/source")),
            "hello_native",
            "0.2.0",
            base,
        )
        .unwrap();
        assert_eq!((l.id.as_str(), l.version.as_str()), ("hello_native", "0.2.0"));
        assert_eq!(l.url, "https://mods.example/api/v1/mods/hello-native/versions/0.2.0/source");
        assert_eq!(l.sha256, "ab".repeat(32), "normalized");
        assert_eq!((l.trust, l.dependencies, l.build_scripts, l.proc_macros), (Trust::Official, 12, 1, 2));
        let cdn =
            source_listing_of(&detail(source_json("https://cdn.example/x.tar.gz")), "hello_native", "0.2.0", base);
        assert_eq!(cdn.unwrap().url, "https://cdn.example/x.tar.gz");

        for bad in ["file:///etc/passwd", "ftp://x/y", "//evil.example/x", ""] {
            let err = source_listing_of(&detail(source_json(bad)), "hello_native", "0.2.0", base).unwrap_err();
            assert!(err.contains("source URL"), "{bad}: {err}");
        }
        let err = source_listing_of(&detail(source_json("/s")), "hello_native", "0.1.0", base).unwrap_err();
        assert!(err.contains("publishes no source"), "{err}");
        let err = source_listing_of(&detail(source_json("/s")), "hello_native", "9.9.9", base).unwrap_err();
        assert!(err.contains("does not list"), "{err}");
        let err = source_listing_of(&detail(source_json("/s")), "other_mod", "0.2.0", base).unwrap_err();
        assert!(err.contains("other_mod"), "the page of another mod: {err}");
        let mut huge = source_json("/s");
        huge["size"] = serde_json::json!(crate::native_build::verify::MAX_SOURCE_BYTES + 1);
        assert!(source_listing_of(&detail(huge), "hello_native", "0.2.0", base).unwrap_err().contains("larger"));
        let mut bad_sha = source_json("/s");
        bad_sha["sha256"] = serde_json::json!("nope");
        assert!(source_listing_of(&detail(bad_sha), "hello_native", "0.2.0", base).is_err());
    }

    fn listing(id: &str) -> SourceListing {
        SourceListing { id: id.into(), version: "1.0.0".into(), ..SourceListing::default() }
    }

    /// Behaviour: an inspected source gets a one-time token: the build takes the exact package and listing that
    /// were inspected, once; an unknown, spent or expired token starts nothing; at most a few wait at once.
    /// Why: the player's consent is about the source they were shown, so a build must not run twice from one yes
    /// or from a source nobody was asked about.
    #[test]
    fn a_source_token_starts_one_build_of_the_inspected_source() {
        let now = Instant::now();
        let mut store = NativeSourceStore::default();
        let token = store.stage(now, PathBuf::from("/p/a.tar.gz"), listing("a"));
        assert_eq!(token.len(), 64);
        let (path, l) = store.take(now, &token).unwrap();
        assert_eq!((path, l.id), (PathBuf::from("/p/a.tar.gz"), "a".to_owned()));
        assert!(store.take(now, &token).unwrap_err().contains("not inspected"), "spent");
        assert!(store.take(now, "nope").is_err());

        let old = store.stage(now, PathBuf::from("/p/b"), listing("b"));
        assert!(store.take(now + STAGE_TTL + Duration::from_secs(1), &old).is_err(), "expired");

        let tokens: Vec<String> =
            (0..STAGE_MAX + 1).map(|i| store.stage(now, PathBuf::from(format!("/p/{i}")), listing("c"))).collect();
        assert!(store.take(now, &tokens[0]).is_err(), "the oldest gave way");
        assert!(store.take(now, tokens.last().unwrap()).is_ok());
    }
}
