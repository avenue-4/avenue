//! The withdrawn-release kill-switch: matching by release or digest, quarantine on disk, the offline cache,
//! refused installs and hostile lists.

use std::io::Write;
use std::path::PathBuf;

use crate::mods::{self, load_choices, parse_manifest, save_choices};
use crate::registry;
use crate::revocation::{self, MAX_REVOKED_BYTES, Revoked, enforce_revocations, parse_list, refuse_if_revoked};

fn manifest(id: &str, version: &str) -> String {
    format!("id = \"{id}\"\nname = \"N\"\nversion = \"{version}\"\napi = \"1.0\"\nkind = \"content\"\n")
}

fn package(text: &str) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mod.toml", opts).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
        zip.finish().unwrap();
    }
    buf.into_inner()
}

struct Dirs(PathBuf);

impl Dirs {
    fn new(name: &str) -> Dirs {
        let d = std::env::temp_dir().join(format!("avenue-revoked-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("mods")).unwrap();
        std::fs::create_dir_all(d.join("settings")).unwrap();
        Dirs(d)
    }
    fn mods(&self) -> PathBuf {
        self.0.join("mods")
    }
    fn settings(&self) -> PathBuf {
        self.0.join("settings")
    }
    /// Installs `<id>.citymod`, enabled and confirmed; returns the package digest.
    fn install(&self, id: &str, version: &str) -> String {
        let bytes = package(&manifest(id, version));
        std::fs::write(self.mods().join(format!("{id}.citymod")), &bytes).unwrap();
        let mut c = load_choices(&self.settings()).unwrap();
        c.enabled.insert(id.to_owned());
        save_choices(&self.settings(), &c).unwrap();
        mods::grant_consent(&self.settings(), &parse_manifest(&manifest(id, version)).unwrap().consent_key).unwrap();
        registry::sha256_hex(&bytes)
    }
}

impl Drop for Dirs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn entry(id: &str, version: &str, sha: &str) -> Revoked {
    Revoked {
        mod_id: id.into(),
        version: version.into(),
        sha256: sha.into(),
        reason: "bad release".into(),
        withdrawn_at: "2026-12-01T00:00:00Z".into(),
    }
}

fn is_off(d: &Dirs, id: &str, version: &str) {
    assert!(!load_choices(&d.settings()).unwrap().enabled.contains(id), "still enabled");
    let key = parse_manifest(&manifest(id, version)).unwrap().consent_key;
    assert!(!mods::load_consent(&d.settings()).unwrap().contains(&key), "consent kept");
    assert!(!d.mods().join(format!("{id}.citymod")).exists(), "package still in place");
    assert!(d.mods().join(format!(".{id}.revoked.citymod")).is_file(), "package not quarantined");
}

#[test]
fn a_revoked_release_is_disabled_unconfirmed_and_dot_renamed() {
    let d = Dirs::new("release");
    d.install("m", "1.0.0");
    let q = enforce_revocations(&d.mods(), &d.settings(), &[entry("m", "1.0.0", "")]);
    assert_eq!(q.len(), 1);
    assert_eq!((q[0].mod_id.as_str(), q[0].version.as_str(), q[0].reason.as_str()), ("m", "1.0.0", "bad release"));
    is_off(&d, "m", "1.0.0");
}

#[test]
fn a_revoked_digest_matches_whatever_the_manifest_says() {
    let d = Dirs::new("digest");
    let sha = d.install("m", "2.0.0");
    let q = enforce_revocations(&d.mods(), &d.settings(), &[entry("", "", &sha.to_uppercase())]);
    assert_eq!(q.len(), 1);
    is_off(&d, "m", "2.0.0");
}

#[test]
fn another_version_of_the_same_mod_is_left_alone() {
    let d = Dirs::new("other");
    d.install("m", "1.1.0");
    let q = enforce_revocations(&d.mods(), &d.settings(), &[entry("m", "1.0.0", &"0".repeat(64))]);
    assert!(q.is_empty());
    assert!(d.mods().join("m.citymod").is_file());
    assert!(load_choices(&d.settings()).unwrap().enabled.contains("m"));
    let key = parse_manifest(&manifest("m", "1.1.0")).unwrap().consent_key;
    assert!(mods::load_consent(&d.settings()).unwrap().contains(&key));
}

#[test]
fn only_the_revoked_mod_is_turned_off() {
    let d = Dirs::new("only");
    d.install("bad", "1.0.0");
    d.install("good", "1.0.0");
    enforce_revocations(&d.mods(), &d.settings(), &[entry("bad", "1.0.0", "")]);
    is_off(&d, "bad", "1.0.0");
    assert!(d.mods().join("good.citymod").is_file());
    assert!(load_choices(&d.settings()).unwrap().enabled.contains("good"));
}

#[test]
fn the_cached_list_quarantines_without_a_network() {
    let d = Dirs::new("offline");
    d.install("m", "1.0.0");
    revocation::save_cached(&d.settings(), &[entry("m", "1.0.0", "")]).unwrap();
    // A new boot: only the file on disk.
    let list = revocation::load_cached(&d.settings());
    assert_eq!(list.len(), 1);
    assert_eq!(enforce_revocations(&d.mods(), &d.settings(), &list).len(), 1);
    is_off(&d, "m", "1.0.0");
}

#[test]
fn a_revoked_release_cannot_be_installed() {
    let list = [entry("m", "1.0.0", ""), entry("", "", &"ab".repeat(32))];
    let err = refuse_if_revoked(&list, "m", "1.0.0", None).unwrap_err();
    assert!(err.contains("withdrawn") && err.contains("bad release"), "{err}");
    assert!(refuse_if_revoked(&list, "x", "9.9.9", Some(&"AB".repeat(32))).is_err());
    assert!(refuse_if_revoked(&list, "m", "1.0.1", Some(&"cd".repeat(32))).is_ok());
}

#[test]
fn malformed_oversized_or_missing_lists_do_nothing() {
    assert!(parse_list(b"not json").is_err());
    assert!(parse_list(b"{\"revoked\": 5}").is_err());
    assert!(parse_list(&vec![b' '; MAX_REVOKED_BYTES + 1]).is_err());
    assert!(parse_list(b"{}").is_err(), "an object without the list is not an empty list");
    assert_eq!(parse_list(br#"{"revoked": []}"#), Ok(Vec::new()));

    let d = Dirs::new("hostile");
    d.install("m", "1.0.0");
    std::fs::write(d.settings().join(revocation::REVOKED_FILE), b"{ broken").unwrap();
    assert!(revocation::load_cached(&d.settings()).is_empty());
    std::fs::write(d.settings().join(revocation::REVOKED_FILE), vec![b' '; MAX_REVOKED_BYTES + 1]).unwrap();
    assert!(revocation::load_cached(&d.settings()).is_empty());
    assert!(enforce_revocations(&d.mods(), &d.settings(), &revocation::load_cached(&d.settings())).is_empty());
    assert!(d.mods().join("m.citymod").is_file());
    assert!(load_choices(&d.settings()).unwrap().enabled.contains("m"));
    // Entries with no usable key never match anything.
    assert!(enforce_revocations(&d.mods(), &d.settings(), &[entry("", "", "zz"), Revoked::default()]).is_empty());
}

#[test]
fn an_unreachable_registry_keeps_the_cached_list() {
    let d = Dirs::new("down");
    revocation::save_cached(&d.settings(), &[entry("m", "1.0.0", "")]).unwrap();
    let list = tauri::async_runtime::block_on(revocation::refresh("http://127.0.0.1:1", &d.settings()));
    assert_eq!(list.len(), 1);
    assert_eq!(revocation::load_cached(&d.settings()).len(), 1);
}

/// A loopback registry that answers every `GET /api/v1/revoked` with `status` and `body`; counts the requests.
fn registry(status: u16, body: &'static str) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{BufRead, BufReader};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = hits.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim_end(), "GET /api/v1/revoked HTTP/1.1");
            while reader.read_line(&mut line).is_ok_and(|n| n > 2) {}
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let _ = write!(
                stream,
                "HTTP/1.1 {status} Answer\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (base, hits)
}

fn refresh(base: &str, d: &Dirs) -> Vec<Revoked> {
    tauri::async_runtime::block_on(revocation::refresh(base, &d.settings()))
}

fn cache_bytes(d: &Dirs) -> Vec<u8> {
    std::fs::read(d.settings().join(revocation::REVOKED_FILE)).unwrap()
}

/// Behaviour: a fresh list from the registry is the list in force and replaces the cached copy on disk.
/// Why: the cache is what an offline start enforces; a release withdrawn today must stay withdrawn offline.
#[test]
fn a_fresh_list_from_the_registry_overwrites_the_cache() {
    let d = Dirs::new("fresh");
    revocation::save_cached(&d.settings(), &[entry("old", "1.0.0", "")]).unwrap();
    let (base, hits) = registry(
        200,
        r#"{"count": 1, "revoked": [{"mod_id": "m", "slug": "m", "version": "2.0.0", "sha256": "", "reason": "malware", "withdrawn_at": "2026-12-02T00:00:00Z"}]}"#,
    );
    let want = vec![Revoked {
        reason: "malware".into(),
        withdrawn_at: "2026-12-02T00:00:00Z".into(),
        ..entry("m", "2.0.0", "")
    }];
    assert_eq!(refresh(&base, &d), want);
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(revocation::load_cached(&d.settings()), want, "the cache on disk is the new list");
}

/// Behaviour: a registry error (500) or an answer that is not the list keeps the cached copy byte for byte and
/// enforces it.
/// Why: a broken or hostile registry must never lift a withdrawal.
#[test]
fn an_error_or_garbage_answer_keeps_the_cache_byte_identical() {
    for (status, body) in [(500, "{\"revoked\": []}"), (200, "<html>not json</html>"), (200, "{\"revoked\": 7}")] {
        let d = Dirs::new("garbage");
        revocation::save_cached(&d.settings(), &[entry("m", "1.0.0", "")]).unwrap();
        let before = cache_bytes(&d);
        let (base, hits) = registry(status, body);
        assert_eq!(refresh(&base, &d), [entry("m", "1.0.0", "")], "{status} {body}");
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1, "{status} {body}");
        assert_eq!(cache_bytes(&d), before, "{status} {body}");
    }
}

/// Behaviour: a successful answer that is JSON but not the list (no `revoked` field: an error object, a proxy's
/// or a maintenance page's JSON, a `null` list) is refused like garbage: the cached list stays byte for byte and
/// stays in force.
/// Why: such an answer read as an empty list, so one `200 {"detail": "maintenance"}` lifted every withdrawal and
/// emptied the copy an offline start enforces. Only `{"revoked": []}` says that nothing is withdrawn.
#[test]
fn a_json_answer_without_the_list_keeps_the_cache_byte_identical() {
    for body in ["{}", r#"{"detail": "Service in maintenance"}"#, r#"{"count": 0}"#, r#"{"revoked": null}"#] {
        assert!(parse_list(body.as_bytes()).is_err(), "{body} is not a revocation list");
        let d = Dirs::new("not-the-list");
        revocation::save_cached(&d.settings(), &[entry("m", "1.0.0", "")]).unwrap();
        let before = cache_bytes(&d);
        let (base, hits) = registry(200, body);
        assert_eq!(refresh(&base, &d), [entry("m", "1.0.0", "")], "{body}");
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1, "{body}");
        assert_eq!(cache_bytes(&d), before, "{body}");
    }
}

/// Behaviour: an empty list from the registry (every withdrawal lifted) is in force and clears the cache.
#[test]
fn an_empty_list_from_the_registry_clears_the_cache() {
    let d = Dirs::new("cleared");
    revocation::save_cached(&d.settings(), &[entry("m", "1.0.0", "")]).unwrap();
    let (base, _) = registry(200, r#"{"count": 0, "revoked": []}"#);
    assert_eq!(refresh(&base, &d), []);
    assert_eq!(revocation::load_cached(&d.settings()), []);
    assert_eq!(cache_bytes(&d), br#"{"revoked":[]}"#);
}

/// Behaviour: a package whose bytes are withdrawn by digest is moved aside even when its manifest cannot be
/// read, and is reported under its file name.
/// Why: a package the launcher cannot read may still be one the engine loads; the digest is the registry's word.
#[test]
fn a_revoked_package_that_cannot_be_read_is_still_moved_aside() {
    let d = Dirs::new("corrupt");
    let bytes = b"PK\x03\x04 not really a zip".to_vec();
    std::fs::write(d.mods().join("broken.citymod"), &bytes).unwrap();
    let mut c = load_choices(&d.settings()).unwrap();
    c.enabled.insert("broken".into());
    save_choices(&d.settings(), &c).unwrap();
    let q = enforce_revocations(&d.mods(), &d.settings(), &[entry("", "", &registry::sha256_hex(&bytes))]);
    assert_eq!(
        q,
        [revocation::Quarantined { mod_id: "broken".into(), version: String::new(), reason: "bad release".into() }]
    );
    assert!(!d.mods().join("broken.citymod").exists());
    assert_eq!(std::fs::read(d.mods().join(".broken.revoked.citymod")).unwrap(), bytes);
    assert!(!load_choices(&d.settings()).unwrap().enabled.contains("broken"));
    // Not withdrawn: an unreadable package is left where it is.
    std::fs::write(d.mods().join("other.citymod"), b"junk").unwrap();
    assert!(enforce_revocations(&d.mods(), &d.settings(), &[entry("", "", &"0".repeat(64))]).is_empty());
    assert!(d.mods().join("other.citymod").is_file());
}

/// Behaviour: when the package cannot be moved aside (the hidden name is taken by a folder), the mod is still off
/// and unconfirmed, the package stays where it is, and it is not reported as moved.
/// Why: choices and consent go first so a failed rename can never leave a withdrawn mod running.
#[test]
fn a_failed_rename_still_turns_the_mod_off() {
    let d = Dirs::new("rename");
    d.install("m", "1.0.0");
    let aside = d.mods().join(".m.revoked.citymod");
    std::fs::create_dir_all(aside.join("blocker")).unwrap();
    let q = enforce_revocations(&d.mods(), &d.settings(), &[entry("m", "1.0.0", "")]);
    assert_eq!(q, []);
    assert!(d.mods().join("m.citymod").is_file(), "not moved");
    assert!(aside.join("blocker").is_dir(), "the folder in the way is left alone");
    assert!(!load_choices(&d.settings()).unwrap().enabled.contains("m"), "still enabled");
    let key = parse_manifest(&manifest("m", "1.0.0")).unwrap().consent_key;
    assert!(!mods::load_consent(&d.settings()).unwrap().contains(&key), "consent kept");
}

/// Behaviour: a launch enforces the list cached in the engine's settings folder (shared by every profile) on the
/// choices and consent of the launched profile's own folder.
/// Why: the cache is written to the engine's folder; reading it from the profile's folder would enforce nothing.
#[test]
fn a_launch_reads_the_cache_from_the_engine_folder_and_turns_off_the_profiles_mod() {
    let d = Dirs::new("profile");
    let paths = crate::config::Paths {
        mods_dir: d.mods(),
        engine_settings_dir: d.0.join("engine"),
        profiles_dir: d.0.join("profiles"),
    };
    let profile = crate::config::Profile {
        id: "night".into(),
        name: "Night".into(),
        description: String::new(),
        mods_enabled: true,
        accent: "amber".into(),
        ui_theme: "classic".into(),
        ui_theme_dir: None,
        win32_parity: false,
        mods_profile: Default::default(),
    };
    let profile_dir = paths.settings_dir(&profile);
    assert_ne!(profile_dir, paths.engine_settings_dir);
    std::fs::write(d.mods().join("m.citymod"), package(&manifest("m", "1.0.0"))).unwrap();
    let mut c = load_choices(&profile_dir).unwrap();
    c.enabled.insert("m".into());
    save_choices(&profile_dir, &c).unwrap();
    let key = parse_manifest(&manifest("m", "1.0.0")).unwrap().consent_key;
    mods::grant_consent(&profile_dir, &key).unwrap();

    // The list cached in the profile's folder is not the one in force.
    revocation::save_cached(&profile_dir, &[entry("m", "1.0.0", "")]).unwrap();
    assert_eq!(revocation::enforce_for_profile(&paths, &profile), []);
    assert!(d.mods().join("m.citymod").is_file());

    revocation::save_cached(&paths.engine_settings_dir, &[entry("m", "1.0.0", "")]).unwrap();
    let q = revocation::enforce_for_profile(&paths, &profile);
    assert_eq!(q.iter().map(|q| q.mod_id.as_str()).collect::<Vec<_>>(), ["m"]);
    assert!(!load_choices(&profile_dir).unwrap().enabled.contains("m"));
    assert!(!mods::load_consent(&profile_dir).unwrap().contains(&key));
    assert!(d.mods().join(".m.revoked.citymod").is_file());
}

/// Behaviour: a list of exactly [`MAX_REVOKED_BYTES`] bytes is read; one byte more is refused before parsing.
#[test]
fn a_list_of_exactly_the_size_limit_is_read_and_one_byte_more_is_refused() {
    let mut body = br#"{"revoked":[{"mod_id":"city_lens","version":"0.1.0","reason":"malware"}]}"#.to_vec();
    body.resize(MAX_REVOKED_BYTES, b' ');
    let list = parse_list(&body).expect("exactly the limit is read");
    assert_eq!(
        list.iter().map(|r| (r.mod_id.as_str(), r.version.as_str())).collect::<Vec<_>>(),
        [("city_lens", "0.1.0")]
    );
    body.push(b' ');
    assert_eq!(parse_list(&body), Err(format!("the revocation list is larger than {MAX_REVOKED_BYTES} bytes")));
}
