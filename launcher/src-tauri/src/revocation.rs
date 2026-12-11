//! The withdrawn-release kill-switch: the registry's `GET /api/v1/revoked` list, a copy of it kept on disk so
//! it still applies on an offline start, and the enforcement that turns an installed revoked package off and
//! moves it out of the game's way.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::write_atomic;
use crate::mods::{self, PACKAGE_EXTENSION};
use crate::registry;

/// The cached copy of the list, in the engine's settings folder (shared by every profile).
pub const REVOKED_FILE: &str = ".avenue-revoked.json";
/// Largest revocation list the launcher reads, from the network or from disk.
pub const MAX_REVOKED_BYTES: usize = 1 << 20;

/// One withdrawn release.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Revoked {
    #[serde(default)]
    pub mod_id: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub withdrawn_at: String,
}

/// The registry's answer and the cached copy. `revoked` is required: an object without it (an error, a proxy's
/// answer) is not a list, and only `{"revoked": []}` says that nothing is withdrawn.
#[derive(Serialize, Deserialize)]
struct RevokedFile {
    revoked: Vec<Revoked>,
}

/// An installed package that was turned off and moved aside.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Quarantined {
    pub mod_id: String,
    pub version: String,
    pub reason: String,
}

impl Revoked {
    /// Whether this entry withdraws the release `(id, version)` or the package with this digest. Ids and versions
    /// are compared without the spaces around them, and two versions that read as the same semver version match
    /// however they were written, so a withdrawn release is never let through because of how it was typed.
    pub fn matches(&self, id: &str, version: &str, sha256: Option<&str>) -> bool {
        let (want_id, want_version) = (self.mod_id.trim(), self.version.trim());
        let same_version = |have: &str| match (semver::Version::parse(want_version), semver::Version::parse(have)) {
            (Ok(a), Ok(b)) => a == b,
            _ => want_version == have,
        };
        let by_release =
            !want_id.is_empty() && !want_version.is_empty() && want_id == id.trim() && same_version(version.trim());
        let by_digest = match (sha256, registry::normalize_sha256(&self.sha256)) {
            (Some(have), Ok(want)) => have.eq_ignore_ascii_case(&want),
            _ => false,
        };
        by_release || by_digest
    }

    fn why(&self) -> String {
        if self.reason.trim().is_empty() {
            "withdrawn by the registry".to_owned()
        } else {
            self.reason.trim().to_owned()
        }
    }
}

/// Parses an answer of the registry. Anything over the size limit or not the expected JSON (an object without the
/// `revoked` list included) is an error, and callers then keep what they had.
pub fn parse_list(bytes: &[u8]) -> Result<Vec<Revoked>, String> {
    if bytes.len() > MAX_REVOKED_BYTES {
        return Err(format!("the revocation list is larger than {MAX_REVOKED_BYTES} bytes"));
    }
    serde_json::from_slice::<RevokedFile>(bytes).map(|f| f.revoked).map_err(|e| format!("bad revocation list ({e})"))
}

/// The cached list; no file, or one that does not parse, is an empty list.
pub fn load_cached(dir: &Path) -> Vec<Revoked> {
    let path = dir.join(REVOKED_FILE);
    match std::fs::metadata(&path) {
        Ok(m) if m.len() <= MAX_REVOKED_BYTES as u64 => {}
        _ => return Vec::new(),
    }
    std::fs::read(&path).ok().and_then(|b| parse_list(&b).ok()).unwrap_or_default()
}

/// Keeps `list` as the cached copy.
pub fn save_cached(dir: &Path, list: &[Revoked]) -> Result<(), String> {
    let text = serde_json::to_string(&RevokedFile { revoked: list.to_vec() }).map_err(|e| e.to_string())?;
    write_atomic(&dir.join(REVOKED_FILE), &text)
}

/// `GET {base}/api/v1/revoked`.
async fn fetch(base: &str) -> Result<Vec<Revoked>, String> {
    let url = format!("{base}/api/v1/revoked");
    let resp = registry::client()?
        .get(&url)
        .timeout(registry::METADATA_TIMEOUT)
        .send()
        .await
        .map_err(|e| registry::http_error(&url, e))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("{url}: the registry answered {status}"));
    }
    let body = registry::read_bounded(resp, &url, MAX_REVOKED_BYTES).await?;
    parse_list(&body)
}

/// The list in force: a fresh one from the registry (then cached), else the cached one. A registry that is
/// down, has no such endpoint or sends garbage never breaks offline play and never empties the cache.
pub async fn refresh(base: &str, dir: &Path) -> Vec<Revoked> {
    if let Ok(list) = fetch(base).await {
        let _ = save_cached(dir, &list);
        return list;
    }
    load_cached(dir)
}

/// `Err` if the release is withdrawn.
pub fn refuse_if_revoked(list: &[Revoked], id: &str, version: &str, sha256: Option<&str>) -> Result<(), String> {
    match list.iter().find(|r| r.matches(id, version, sha256)) {
        Some(r) => Err(format!("{id} {version} was withdrawn by the registry ({}); nothing was installed", r.why())),
        None => Ok(()),
    }
}

/// Turns off, un-confirms and dot-renames (`<id>.citymod` -> `.<id>.revoked.citymod`, which the game's scanner
/// skips) every installed package of `mods_dir` that the list withdraws. A package whose manifest cannot be read
/// is matched by its digest alone and goes by its file name; the rest of the folder is untouched. Returns the
/// packages moved aside.
pub fn enforce_revocations(mods_dir: &Path, settings_dir: &Path, list: &[Revoked]) -> Vec<Quarantined> {
    if list.is_empty() {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(mods_dir) else { return Vec::new() };
    // Each hit: the package, its consent key (none when the manifest cannot be read), and the report.
    let mut hit: Vec<(PathBuf, Option<String>, Quarantined)> = Vec::new();
    for path in entries.filter_map(Result::ok).map(|e| e.path()) {
        let name = path.file_name().and_then(|n| n.to_str());
        if name.is_none_or(|n| n.starts_with('.'))
            || !path.is_file()
            || path.extension().is_none_or(|e| e != PACKAGE_EXTENSION)
        {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else { continue };
        let digest = mods::package_digest(&path);
        let (id, version, key) = match mods::read_package_manifest(&path) {
            Ok(m) => (m.id, m.version, Some(m.consent_key)),
            // Unreadable: only its digest can match (`""` never matches a release).
            Err(_) => (stem, String::new(), None),
        };
        if let Some(r) = list.iter().find(|r| r.matches(&id, &version, digest.as_deref())) {
            hit.push((path, key, Quarantined { mod_id: id, version, reason: r.why() }));
        }
    }
    if hit.is_empty() {
        return Vec::new();
    }
    // Choices and consent first: even if a rename fails, the mod is off and must be confirmed again.
    let _ = mods::update_choices(settings_dir, |choices| {
        let before = choices.enabled.len();
        for (_, _, q) in &hit {
            choices.enabled.remove(&q.mod_id);
        }
        choices.enabled.len() != before
    });
    let keys: BTreeSet<String> = hit.iter().filter_map(|(_, key, _)| key.clone()).collect();
    let _ = mods::revoke_consent(settings_dir, &keys);
    let mut done = Vec::new();
    for (path, _, q) in hit {
        let aside = mods_dir.join(format!(".{}.revoked.{PACKAGE_EXTENSION}", q.mod_id));
        let _ = std::fs::remove_file(&aside);
        if std::fs::rename(&path, &aside).is_ok() {
            done.push(q);
        }
    }
    done
}

/// [`enforce_revocations`] for one launch of `profile`: the list cached in the engine's settings folder (shared by
/// every profile, where [`refresh`] keeps it), on the choices and consent of the profile's own settings folder.
pub fn enforce_for_profile(paths: &crate::config::Paths, profile: &crate::config::Profile) -> Vec<Quarantined> {
    enforce_revocations(&paths.mods_dir, &paths.settings_dir(profile), &load_cached(&paths.engine_settings_dir))
}
